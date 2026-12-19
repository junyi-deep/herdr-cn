use super::*;
use crate::{
    inbox::import,
    model::id,
    scheduler::{Action, prepare, recover},
    store::{Store, load, save},
};
use rusqlite::{Connection, params};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

struct Fake {
    prompts: Vec<String>,
    reconnects: usize,
    failing: bool,
    resumable: bool,
}
impl Fake {
    fn new() -> Self {
        Self {
            prompts: Vec::new(),
            reconnects: 0,
            failing: false,
            resumable: false,
        }
    }
    fn receipt(&self) -> Receipt {
        Receipt {
            terminal: "t1".into(),
            session: "".into(),
            status: "idle".into(),
        }
    }
}
impl Transport for Fake {
    fn probe(&mut self, _: &Target) -> Result<Probe, String> {
        if self.failing {
            return Err("Core disconnected".into());
        }
        if self.resumable {
            Ok(Probe::Resumable(Receipt {
                session: "291e9464-c0fc-4136-8d97-e771e6a7b64b".into(),
                ..self.receipt()
            }))
        } else {
            Ok(Probe::Live(self.receipt()))
        }
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        self.reconnects += 1;
        Ok(self.receipt())
    }
    fn deliver(&mut self, _: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        if self.failing {
            return Err(DeliveryError::Retry("No route to Core".into()));
        }
        self.prompts.push(prompt.to_owned());
        Ok(self.receipt())
    }
}

fn open(home: &Path) -> Store {
    let mut s = Store::open(home).unwrap();
    recover(&mut s).unwrap();
    s
}
#[test]
fn empty_session_survives_restart_and_dispatches_once_with_its_own_snapshot() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let req = json!({"op":"new_session","operation_id":"draft","goal":"空会话"});
    let id = s.request(&req).unwrap()["id"].clone();
    assert_eq!(s.request(&req).unwrap()["id"], id);
    assert!(prepare(&mut s, true).unwrap().is_none());
    drop(s);
    let mut s = open(home.path());
    let data = snap(&mut s);
    assert_eq!(data["missions"][0]["state"], "draft");
    assert_eq!(data["mission"]["state"], "draft");
    assert_eq!(data["mission"]["crew"]["members"], json!([]));
    assert!(s.request(&json!({"op":"resume","mission":id})).is_err());
    s.request(&json!({"op":"save_crew","crew":{"id":"pair","name":"Pair",
        "members":[{"id":"dev","agent":"codex","args":["--test"]}]}}))
        .unwrap();
    let attach = json!({"op":"attach_crew","mission":id,"crew":"pair","expected_crew":data["mission"]["crew"]});
    s.request(&attach).unwrap();
    assert!(s.request(&attach).is_err());
    s.request(&json!({"op":"delete_crew","crew":"pair"}))
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
    let crew = snap(&mut s)["mission"]["crew"].clone();
    assert_eq!(crew["members"][0]["args"][0], "--test");
    let mut dispatch = json!({"op":"dispatch","operation_id":"run","mission":id,"expected_crew":crew,
        "goal":"Fix","criteria":"Tests","project":s.root,"tasks":[{"id":"T1","member":"nobody","title":"Fix"}]});
    assert!(s.request(&dispatch).is_err());
    assert_eq!(snap(&mut s)["mission"]["state"], "draft");
    dispatch["tasks"][0]["member"] = json!("dev");
    assert_eq!(s.request(&dispatch).unwrap()["id"], id);
    assert_eq!(s.request(&dispatch).unwrap()["id"], id);
    dispatch["operation_id"] = json!("other");
    assert!(s.request(&dispatch).is_err());
    assert!(s.request(&attach).is_err());
    let mut f = Fake::new();
    send(&mut s, &mut f);
    assert_eq!(f.prompts.len(), 1);
    assert_eq!(snap(&mut s)["missions"].as_array().unwrap().len(), 1);
}

#[test]
fn direct_agent_does_not_require_or_create_a_template() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let id = s
        .request(&json!({"op":"new_session","goal":"draft"}))
        .unwrap()["id"]
        .clone();
    let empty = snap(&mut s)["mission"]["crew"].clone();
    let mut v = json!({"op":"dispatch","mission":id,"agent":"claude","expected_crew":empty,
        "goal":"Fix","criteria":"Tests","project":s.root,"tasks":[{"id":"T1","member":"claude","title":"Fix"}]});
    s.request(&v).unwrap();
    assert_eq!(
        snap(&mut s)["mission"]["crew"]["members"][0]["agent"],
        "claude"
    );
    v["op"] = json!("create");
    assert_ne!(s.request(&v).unwrap()["id"], id);
    assert_eq!(snap(&mut s)["crews"], json!([]));
    let new = s
        .request(&json!({"op":"new_session","goal":"solo","agent":"codex"}))
        .unwrap()["id"]
        .clone();
    s.request(&json!({"op":"cancel","mission":new})).unwrap();
    assert_eq!(snap(&mut s)["mission"]["state"], "cancelled");
    assert!(
        s.request(&json!({"op":"new_session","goal":"bad","agent":"unknown"}))
            .is_err()
    );
}

fn examples() -> Value {
    json!([{"id":"build","member":"alice","title":"Implement","reviewer":"ben"},
           {"id":"docs","member":"docs","title":"Write manual"},
           {"id":"publish","member":"ben","title":"Publish","depends":["build","docs"]}])
}
fn create(s: &mut Store, tasks: Value, limit: u8) -> String {
    s.request(&json!({"op":"save_crew","crew":{
        "id":"crew","name":"混合团队","members":[
            {"id":"alice","agent":"codex","role":"coder"},
            {"id":"ben","agent":"claude","role":"reviewer"},
            {"id":"docs","agent":"codex","role":"writer"}
        ]
    }}))
    .unwrap();
    let created=s.request(&json!({"op":"create","crew":"crew","project":s.root,"limit":limit,"goal":"Release","criteria":"All checks green","tasks":tasks})).unwrap();
    created["id"].as_str().unwrap().to_string()
}
fn simple(s: &mut Store) -> String {
    create(
        s,
        json!([{"id":"x","member":"alice","title":"Print a line"}]),
        1,
    )
}
fn send(s: &mut Store, f: &mut Fake) -> String {
    let action = prepare(s, true).unwrap().expect("pending action");
    let key = match &action {
        Action::Send { key, .. } => key.clone(),
        _ => panic!("expected delivery"),
    };
    action.run(f).commit(&mut s.db).unwrap();
    key
}
fn post(root: &Path, key: &str, kind: &str, body: &str) -> PathBuf {
    let path = root.join("spool").join(format!("{}.json", id()));
    let doc = json!({"id":id(),"message":key,"kind":kind,"body":body,"artifacts":"sha:abc","verification":"cargo test OK"});
    fs::write(&path, doc.to_string()).unwrap();
    path
}
fn ingest(s: &mut Store, key: &str, kind: &str, body: &str) {
    post(&s.root, key, kind, body);
    import(&mut s.db, &s.root).unwrap();
}
fn snap(s: &mut Store) -> Value {
    s.request(&json!({"op":"snapshot"})).unwrap()
}

#[test]
fn review_loop_parallelism_dependencies_and_template_snapshot() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    create(&mut s, examples(), 2);
    s.request(&json!({"op":"delete_crew","crew":"crew"}))
        .unwrap();
    let build = send(&mut s, &mut f);
    let docs = send(&mut s, &mut f);
    assert_eq!(
        snap(&mut s)["mission"]["crew"]["members"][1]["agent"],
        "claude"
    );
    assert_eq!(snap(&mut s)["tasks"][2]["state"], "queued");
    assert!(prepare(&mut s, true).unwrap().is_none());
    ingest(&mut s, &docs, "result", "manual");
    ingest(&mut s, &build, "approve", "Self-approve");
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "waiting_agent");
    ingest(&mut s, &build, "result", "draft implementation");
    let review = send(&mut s, &mut f);
    assert!(f.prompts.last().unwrap().contains("draft implementation"));
    ingest(&mut s, &review, "changes", "Fix boundary");
    let edit = send(&mut s, &mut f);
    assert!(f.prompts.last().unwrap().contains("Fix boundary"));
    ingest(&mut s, &build, "result", "stale result");
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "waiting_agent");
    ingest(&mut s, &edit, "result", "final code");
    let final_review = send(&mut s, &mut f);
    ingest(&mut s, &final_review, "approve", "review passed");
    let publish = send(&mut s, &mut f);
    assert!(f.prompts.last().unwrap().contains("final code"));
    assert!(f.prompts.last().unwrap().contains("manual"));
    ingest(&mut s, &publish, "result", "tag");
    assert_eq!(snap(&mut s)["mission"]["state"], "completed");
    assert_eq!(snap(&mut s)["tasks"][0]["attempt"], 4);
    s.prepare_update().unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
}

#[test]
fn receipt_levels_and_duplicate_spool_question_survive_restart() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let m = simple(&mut s);
    let job = send(&mut s, &mut f);
    let feed = s
        .request(&json!({"op":"snapshot","kind":"dispatch"}))
        .unwrap();
    assert_eq!(feed["feed"][0]["state"], "written");
    assert_eq!(feed["tasks"][0]["state"], "waiting_agent");
    assert!(s.prepare_update().is_err());
    ingest(&mut s, &job, "received", "");
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "running");
    let root = s.root.clone();
    drop(s);
    let first = post(&root, &job, "question", "Release?");
    fs::copy(first, root.join("spool/duplicate.json")).unwrap();
    let mut s = open(home.path());
    import(&mut s.db, &s.root).unwrap();
    let before = snap(&mut s);
    assert_eq!(before["questions"].as_array().unwrap().len(), 1);
    assert_eq!(before["missions"][0]["attention"], 1);
    assert_eq!(before["mission"]["state"], "waiting_user");
    let q = &before["questions"][0]["id"];
    let req = json!({"op":"answer","message":q,"body":"yes","operation_id":id()});
    let first = s.request(&req).unwrap();
    assert_eq!(first, s.request(&req).unwrap());
    assert!(
        s.request(&json!({"op":"answer","message":q,"body":"yes"}))
            .is_err()
    );
    let answer = send(&mut s, &mut f);
    assert_eq!(answer, first["id"]);
    assert!(f.prompts.last().unwrap().contains("Release?"));
    ingest(&mut s, &answer, "result", "published");
    assert_eq!(load(&s.db, &m).unwrap().state(), "completed");
    assert!(snap(&mut s)["questions"].as_array().unwrap().is_empty());
}

#[test]
fn crash_after_claim_never_blindly_replays_and_late_report_resolves() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    simple(&mut s);
    let action = prepare(&mut s, true).unwrap().unwrap();
    let Action::Send { key, .. } = &action else {
        panic!()
    };
    let key = key.clone();
    // External write but no receipt transaction.
    drop(action.run(&mut f));
    drop(s);
    let mut s = open(home.path());
    let x = snap(&mut s);
    assert_eq!(x["tasks"][0]["state"], "interrupted");
    assert_eq!(x["unresolved"][0]["state"], "uncertain");
    assert_eq!(s.request(&json!({"op":"attention"})).unwrap()["count"], 1);
    assert_eq!(x["missions"][0]["attention"], 1);
    if let Some(a) = prepare(&mut s, true).unwrap() {
        a.run(&mut f).commit(&mut s.db).unwrap();
    }
    assert_eq!(f.prompts.len(), 1);
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "interrupted");
    ingest(&mut s, &key, "result", "outcome");
    assert_eq!(snap(&mut s)["mission"]["state"], "completed");
    assert!(snap(&mut s)["unresolved"].as_array().unwrap().is_empty());
}

#[test]
fn pending_before_claim_restarts_safely_and_paused_stays_paused() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let mission = create(&mut s, examples(), 2);
    send(&mut s, &mut f);
    // Second independent job is durable but has never been claimed.
    s.request(&json!({"op":"pause","mission":mission})).unwrap();
    drop(s);
    let mut s = open(home.path());
    assert_eq!(snap(&mut s)["mission"]["state"], "paused");
    if let Some(a) = prepare(&mut s, true).unwrap() {
        a.run(&mut f).commit(&mut s.db).unwrap();
    }
    assert_eq!(f.prompts.len(), 1);
    s.request(&json!({"op":"resume","mission":mission}))
        .unwrap();
    send(&mut s, &mut f);
    assert!(f.prompts.last().unwrap().contains("Write manual"));
    assert_eq!(f.prompts.len(), 2);
}

#[test]
fn disconnected_reconnect_and_session_resume_do_not_inject_original_prompt() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let mission = simple(&mut s);
    let key = send(&mut s, &mut f);
    let ack = json!({"id":id(),"message":key,"kind":"received","codex_session":"291e9464-c0fc-4136-8d97-e771e6a7b64b"});
    fs::write(s.root.join("spool/ack.json"), ack.to_string()).unwrap();
    import(&mut s.db, &s.root).unwrap();
    drop(s);
    let mut s = open(home.path());
    f.resumable = true;
    prepare(&mut s, true)
        .unwrap()
        .unwrap()
        .run(&mut f)
        .commit(&mut s.db)
        .unwrap();
    assert_eq!(f.reconnects, 1);
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "running");
    f.failing = true;
    s.db.execute("UPDATE sessions SET checked=0", []).unwrap();
    prepare(&mut s, true)
        .unwrap()
        .unwrap()
        .run(&mut f)
        .commit(&mut s.db)
        .unwrap();
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "interrupted");
    f.resumable = false;
    f.failing = false;
    s.request(&json!({"op":"reconnect","mission":mission,"task":"x"}))
        .unwrap();
    prepare(&mut s, true)
        .unwrap()
        .unwrap()
        .run(&mut f)
        .commit(&mut s.db)
        .unwrap();
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "running");
    assert_eq!(f.prompts.len(), 1);
}

#[test]
fn bounded_safe_failures_timeout_and_operator_action() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    f.failing = true;
    let mission = simple(&mut s);
    for _ in 0..4 {
        s.db.execute("UPDATE messages SET due=0 WHERE state='pending'", [])
            .unwrap();
        send(&mut s, &mut f);
        assert!(prepare(&mut s, true).unwrap().is_none());
    }
    let x = snap(&mut s);
    assert_eq!(x["tasks"][0]["state"], "failed");
    assert_eq!(x["unresolved"][0]["attempt"], 4);
    s.request(&json!({"op":"reassign","mission":mission,"task":"x","member":"ben"}))
        .unwrap();
    f.failing = false;
    send(&mut s, &mut f);
    assert!(f.prompts.last().unwrap().contains("You are ben"));
    s.db.execute("UPDATE messages SET due=0 WHERE state='written'", [])
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert_eq!(snap(&mut s)["unresolved"][0]["state"], "uncertain");
    s.request(&json!({"op":"skip","mission":mission,"task":"x"}))
        .unwrap();
    assert_eq!(snap(&mut s)["mission"]["state"], "completed");
}

#[test]
fn stale_and_invalid_reports_cannot_skip_acceptance_checks() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let m = simple(&mut s);
    let key = send(&mut s, &mut f);
    let doc = json!({"id":id(),"message":key,"kind":"result","body":"done"});
    fs::write(s.root.join("spool/no-evidence.json"), doc.to_string()).unwrap();
    import(&mut s.db, &s.root).unwrap();
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "waiting_agent");
    s.request(&json!({"op":"cancel","mission":m})).unwrap();
    ingest(&mut s, &key, "result", "too late");
    assert_eq!(snap(&mut s)["mission"]["state"], "cancelled");
    assert_eq!(snap(&mut s)["feed"][0]["kind"], "error");
}

#[test]
fn database_ownership_backup_version_guard_and_corruption_diagnostics() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    assert!(Store::open(home.path()).is_err());
    simple(&mut s);
    let backup = Connection::open(s.backup().unwrap()).unwrap();
    assert_eq!(
        backup
            .query_row("SELECT count(*) FROM missions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        1
    );
    s.db.execute_batch("PRAGMA user_version=42;").unwrap();
    drop(s);
    assert!(
        Store::open(home.path())
            .err()
            .unwrap()
            .to_string()
            .contains("Downgrade")
    );
    let broken = TempDir::new().unwrap();
    fs::create_dir(broken.path().join("mission")).unwrap();
    fs::write(
        broken.path().join("mission/missions.sqlite3"),
        b"corrupted data",
    )
    .unwrap();
    assert!(Store::open(broken.path()).is_err());
}

#[test]
fn large_feed_page_boundaries_and_filtered_history() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let m = simple(&mut s);
    s.db.execute("WITH RECURSIVE seq(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM seq WHERE x<10000)
       INSERT INTO messages(id,mission,task,sender,recipient,created,state,kind,body)
       SELECT printf('test%d',x),?,'x','alice','user',1,'recorded','progress',cast(x AS TEXT) FROM seq",params![m]).unwrap();
    let last = s
        .request(&json!({"op":"snapshot","task":"x","kind":"progress","page":199,"size":50}))
        .unwrap();
    assert_eq!(last["feed"][49]["body"], "1");
    assert_eq!(last["more"], false);
    assert_eq!(snap(&mut s)["more"], true);
}

#[test]
fn write_failure_keeps_original_report_until_import_can_commit() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let m = simple(&mut s);
    let key = send(&mut s, &mut f);
    let path = post(&s.root, &key, "result", "done");
    s.db.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(import(&mut s.db, &s.root).is_err());
    assert!(path.exists());
    s.db.execute_batch("PRAGMA query_only=OFF").unwrap();
    import(&mut s.db, &s.root).unwrap();
    assert!(!path.exists());
    assert_eq!(load(&s.db, &m).unwrap().state(), "completed");
}

#[test]
fn timeouts_and_cycles_have_explicit_failures() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let m = simple(&mut s);
    assert!(s.request(&json!({"op":"create","crew":"crew","project":s.root,"goal":"cycle","criteria":"no","tasks":[{"id":"x","title":"bad","member":"alice","depends":["x"]}]})).is_err());
    let key = send(&mut s, &mut f);
    ingest(&mut s, &key, "received", "");
    let mut stale = load(&s.db, &m).unwrap();
    stale.tasks[0].started -= 7200;
    save(&s.db, &stale).unwrap();
    prepare(&mut s, true).unwrap();
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "interrupted");
}

#[test]
fn paused_mission_can_bind_a_terminal_before_first_delivery_and_survives_update() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    s.request(&json!({"op":"save_crew","crew":{"id":"crew","name":"团队","members":[{"id":"alice","agent":"codex"}]}})).unwrap();
    let mission=s.request(&json!({"op":"create","crew":"crew","project":s.root,"goal":"existing","criteria":"verified","paused":true,
         "tasks":[{"id":"x","title":"continue","member":"alice"}]})).unwrap()["id"].clone();
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert!(
        s.request(&json!({"op":"bind","mission":mission,"task":"x","terminal":"remote/t4"}))
            .is_err()
    );
    s.request(&json!({"op":"bind","mission":mission,"task":"x","terminal":"t4","session":id()}))
        .unwrap();
    s.prepare_update().unwrap();
    drop(s);
    let mut s = open(home.path());
    assert_eq!(snap(&mut s)["mission"]["state"], "paused");
    assert!(prepare(&mut s, true).unwrap().is_none());
    s.request(&json!({"op":"resume","mission":mission}))
        .unwrap();
    let Some(Action::Send { target, .. }) = prepare(&mut s, true).unwrap() else {
        panic!("no dispatch")
    };
    assert_eq!(target.terminal, "t4");
    assert!(target.bound);
    assert!(
        !crate::store::target(&s.db, &target.ownership)
            .unwrap()
            .bound
    );
    drop(s);
    let mut s = open(home.path());
    let Some(Action::Probe {
        target: recovering, ..
    }) = prepare(&mut s, true).unwrap()
    else {
        panic!("missing ownership probe")
    };
    assert!(!recovering.bound);
}

#[test]
fn duplicate_ui_intent_and_result_commit_retry_do_not_repeat_external_writes() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    let mission = simple(&mut s);
    let delivered = prepare(&mut s, true).unwrap().unwrap().run(&mut f);
    s.db.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(delivered.commit(&mut s.db).is_err());
    s.db.execute_batch("PRAGMA query_only=OFF").unwrap();
    delivered.commit(&mut s.db).unwrap();
    assert_eq!(f.prompts.len(), 1);
    let note = json!({"op":"send","mission":mission,"task":"x","body":"continue","recipient":"alice","operation_id":"stable"});
    s.request(&note).unwrap();
    s.request(&note).unwrap();
    send(&mut s, &mut f);
    assert_eq!(f.prompts.len(), 2);
    assert!(prepare(&mut s, true).unwrap().is_none());
}

#[test]
fn no_trusted_session_prevents_resume_even_if_transport_offers_one() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let mut f = Fake::new();
    simple(&mut s);
    let key = send(&mut s, &mut f);
    ingest(&mut s, &key, "received", "");
    drop(s);
    let mut s = open(home.path());
    f.resumable = true;
    prepare(&mut s, true)
        .unwrap()
        .unwrap()
        .run(&mut f)
        .commit(&mut s.db)
        .unwrap();
    assert_eq!(f.reconnects, 0);
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "interrupted");
    assert_eq!(f.prompts.len(), 1);
}

#[test]
fn chat_without_tasks_has_stable_routes_and_never_completes_a_task() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let m = s
        .request(&json!({"op":"new_session","goal":"chat"}))
        .unwrap()["id"]
        .clone();
    for id in ["前端", "qa"] {
        let prior = snap(&mut s)["mission"]["crew"].clone();
        s.request(&json!({"op":"add_member","mission":m,"expected_crew":prior,
            "member":{"id":id,"role":"Developer","agent":"codex"}}))
            .unwrap();
    }
    let c = snap(&mut s)["mission"]["crew"].clone();
    let mut req = json!({"op":"team_send","mission":m,"expected_crew":c,"project":s.root,
        "recipients":["qa","missing"],"body":"Discuss"});
    assert!(s.request(&req).is_err());
    assert!(prepare(&mut s, true).unwrap().is_none());
    req["recipients"] = json!(["*"]);
    req["operation_id"] = json!("all");
    s.request(&req).unwrap();
    s.request(&req).unwrap();
    let mut f = Fake::new();
    let k = send(&mut s, &mut f);
    let k2 = send(&mut s, &mut f);
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert_eq!(f.prompts.len(), 2);
    ingest(&mut s, &k, "result", "invalid");
    assert_eq!(
        crate::store::message(&s.db, &k).unwrap()["state"],
        "written"
    );
    ingest(&mut s, &k, "processed", "ok");
    ingest(&mut s, &k2, "processed", "ok");
    assert_eq!(snap(&mut s)["mission"]["state"], "draft");
    assert!(
        s.request(&json!({"op":"attach_crew","mission":m,"expected_crew":c,"agent":"claude"}))
            .is_err()
    );
    req["operation_id"] = json!("one");
    req["recipients"] = json!(["qa"]);
    s.request(&req).unwrap();
    let k3 = send(&mut s, &mut f);
    assert_eq!(
        crate::store::message(&s.db, &k2).unwrap()["owner"],
        crate::store::message(&s.db, &k3).unwrap()["owner"]
    );
    let data = s.request(&json!({"op":"snapshot","member":"qa"})).unwrap();
    assert_eq!(data["conversations"].as_array().unwrap().len(), 2);
    assert!(
        data["feed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["sender"] == "qa" || item["recipient"] == "qa")
    );
    s.db.execute("UPDATE messages SET due=0 WHERE id=?", [&k3])
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert_eq!(
        crate::store::message(&s.db, &k3).unwrap()["state"],
        "uncertain"
    );
    req["operation_id"] = json!("again");
    assert!(s.request(&req).is_err());
    s.request(&json!({"op":"dismiss_message","message":k3}))
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
}

#[test]
fn adding_a_member_preserves_a_live_assignment_and_template() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let id = create(&mut s, examples(), 1);
    let mut f = Fake::new();
    let k = send(&mut s, &mut f);
    let before = snap(&mut s);
    let add = json!({"op":"add_member","mission":id,"expected_crew":before["mission"]["crew"],
        "member":{"id":"extra","role":"Designer","agent":"claude"}});
    s.request(&add).unwrap();
    assert!(s.request(&add).is_err());
    let after = snap(&mut s);
    assert_eq!(before["tasks"], after["tasks"]);
    assert_eq!(before["crews"], after["crews"]);
    assert_eq!(
        after["mission"]["crew"]["members"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    ingest(&mut s, &k, "progress", "ok");
    assert_eq!(snap(&mut s)["tasks"][0]["state"], "running");
}
