use crate::{
    DeliveryError, Probe, Receipt, Target, Transport,
    scheduler::{Action, prepare, recover},
    store::{Store, load, target},
};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::TempDir;

#[derive(Default)]
struct Roles {
    launched: Vec<String>,
    sent: Vec<(String, String)>,
    fail: bool,
    offline: bool,
    exited: bool,
    lose_receipt: bool,
}

fn receipt(t: &Target) -> Receipt {
    Receipt {
        terminal: if t.member.id == "前端" { "t1" } else { "t2" }.into(),
        session: t.session.clone(),
        status: "idle".into(),
    }
}
impl Transport for Roles {
    fn initialize(
        &mut self,
        t: &Target,
        key: &str,
        spool: &Path,
    ) -> Result<Receipt, DeliveryError> {
        assert!(uuid::Uuid::parse_str(key).is_ok());
        assert!(spool.ends_with("spool"));
        assert!(!t.bound && t.session.is_empty() && t.terminal.is_empty());
        self.launched.push(t.member.id.clone());
        if self.fail && t.member.id == "前端" {
            return Err(DeliveryError::Failed("Bad path".into()));
        }
        Ok(receipt(t))
    }

    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        if self.offline {
            return Err("Core unavailable".into());
        }
        if self.exited {
            return Ok(Probe::Resumable(Receipt {
                terminal: String::new(),
                status: "exited".into(),
                ..receipt(t)
            }));
        }
        Ok(Probe::Live(receipt(t)))
    }

    fn deliver(&mut self, t: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        assert_eq!(t.terminal, receipt(t).terminal);
        self.sent.push((t.member.id.clone(), prompt.into()));
        if self.lose_receipt {
            return Err(DeliveryError::Uncertain("Timed out".into()));
        }
        Ok(receipt(t))
    }

    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("Do not auto-resume a role")
    }
}

fn open(home: &Path) -> Store {
    let mut s = Store::open(home).unwrap();
    s.teams_only = true;
    recover(&mut s).unwrap();
    s
}

fn create(s: &mut Store) -> Value {
    s.request(
        &json!({"op":"save_crew","crew":{"id":"pair","name":"前后端","members":[
            {"id":"前端","agent":"codex","role":"开发者","duty":"开发"},
            {"id":"后端","agent":"claude","role":"审阅者"}
        ]}}),
    )
    .unwrap();
    let tpl = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let cmd = json!({"op":"team_create","space":"s1","project":s.root,"template":tpl,"name":"联调","operation_id":"test-create"});
    let t = s.request(&cmd).unwrap();
    assert_eq!(s.request(&cmd).unwrap(), t);
    json!({"op":"team_snapshot","space":"s1","project":s.root,"id":t["id"]})
}

fn run(s: &mut Store, f: &mut Roles) {
    prepare(s, true)
        .unwrap()
        .unwrap()
        .run(f)
        .commit(&mut s.db)
        .unwrap();
}

#[test]
fn team_scope_and_snapshot_are_required_and_old_pending_commands_stay_frozen() {
    let dir = TempDir::new().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    let old = s
        .request(
            &json!({"op":"create","agent":"codex","goal":"Old","project":s.root,"criteria":"Test",
        "tasks":[{"id":"T1","member":"codex","title":"No dispatch"}]}),
        )
        .unwrap();
    drop(s);
    let mut s = open(dir.path());
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert!(
        s.request(&json!({"op":"resume","mission":old["id"]}))
            .is_err()
    );
    assert!(
        s.request(&json!({"op":"new_session","goal":"Old"}))
            .is_err()
    );
    assert_eq!(
        load(&s.db, old["id"].as_str().unwrap()).unwrap().tasks[0].attempt,
        0
    );
    let team = s
        .request(&json!({"op":"team_create","space":"s1","project":s.root,"name":"空白小队"}))
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
    let mut scope = json!({"op":"team_snapshot","space":"other","id":team["id"],"project":s.root});
    assert!(s.request(&scope).is_err());
    scope["space"] = json!("s1");
    scope["project"] = json!(dir.path());
    assert!(s.request(&scope).is_err());
    scope["project"] = json!(s.root);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"], json!([]));
    let list = s.request(&json!({"op":"teams","space":"s1"})).unwrap();
    assert_eq!(list["teams"].as_array().unwrap().len(), 1);
    assert_eq!(list["teams"][0]["project"], json!(s.root));
    assert_eq!(
        s.request(&json!({"op":"teams","space":"s1","project":dir.path()}))
            .unwrap()["teams"],
        json!([])
    );
    let mut add = scope.clone();
    add["op"] = json!("team_add");
    add["member"] = json!({"id":"dev","role":"工程师","agent":"codex"});
    add["expected_crew"] = data["team"]["crew"].clone();
    s.request(&add).unwrap();
    add["member"]["id"] = json!("dev2");
    assert!(s.request(&add).is_err());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["status"],
        "initializing"
    );
}

#[test]
fn mixed_initialization_is_prompt_free_and_only_the_failed_role_can_be_retried() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    assert!(f.sent.is_empty());
    let data = s.request(&scope).unwrap();
    let roles = &data["conversations"];
    assert_eq!(roles[0]["status"], "failed");
    assert_eq!(roles[0]["error"], "Bad path");
    assert_eq!(roles[0]["retryable"], true);
    assert_eq!(roles[1]["status"], "idle");
    assert_eq!(roles[1]["terminal"], "t2");
    assert_eq!(roles[1]["retryable"], false);
    assert!(
        data["feed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] != "initialize")
    );
    let mut retry = scope.clone();
    retry["op"] = json!("team_retry");
    retry["member"] = roles[1]["member"].clone();
    assert!(s.request(&retry).is_err());
    retry["member"] = roles[0]["member"].clone();
    retry["owner"] = json!("stale");
    assert!(s.request(&retry).is_err());
    retry["owner"] = roles[0]["owner"].clone();
    s.request(&retry).unwrap();
    assert!(s.request(&retry).is_err());
    f.fail = false;
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端", "前端"]);
    assert!(f.sent.is_empty());
    let now = s.request(&scope).unwrap();
    assert_eq!(now["conversations"].as_array().unwrap().len(), 2);
    let snapshot = now["conversations"].as_array().unwrap();
    assert!(snapshot.iter().any(|r| r == &roles[1]));
    assert!(snapshot.iter().any(|r| r["member"] == "前端"
        && r["status"] == "idle"
        && r["owner"] != roles[0]["owner"]));
    let stale = target(&s.db, roles[0]["owner"].as_str().unwrap()).unwrap();
    assert!(
        crate::teams::validate_route(&s.db, &load(&s.db, &stale.mission).unwrap(), &stale).is_err()
    );
}

#[test]
fn lost_initialize_receipt_is_reconciled_by_probe_only() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    let action = prepare(&mut s, true).unwrap().unwrap();
    assert!(matches!(action, Action::Initialize { .. }));
    drop(action.run(&mut f));
    drop(s);
    let mut s = open(dir.path());
    let first = s.request(&scope).unwrap();
    assert_eq!(first["conversations"][0]["status"], "uncertain");
    assert_eq!(first["conversations"][0]["retryable"], false);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    assert!(f.sent.is_empty());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["terminal"],
        "t1"
    );
    drop(s);
    let mut s = open(dir.path());
    let before = s.request(&scope).unwrap();
    assert!(
        before["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["terminal"] == "")
    );
    f.offline = true;
    run(&mut s, &mut f);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["status"], "disconnected");
    assert_eq!(after["conversations"][0]["retryable"], false);
    f.offline = false;
    f.exited = true;
    run(&mut s, &mut f);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][1]["status"], "exited");
    assert_eq!(after["conversations"][1]["retryable"], true);
    assert_eq!(f.launched, ["前端", "后端"]);
}

#[test]
fn scoped_chat_validates_all_recipients_and_team_ack_does_not_resend() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let mut send = scope.clone();
    send["op"] = json!("team_chat");
    send["body"] = json!("测试");
    send["expected_crew"] = s.request(&scope).unwrap()["team"]["crew"].clone();
    for targets in [
        json!([]),
        json!(["前端", "前端"]),
        json!(["*", "后端"]),
        json!(["前端", "陌生人"]),
    ] {
        send["recipients"] = targets;
        assert!(s.request(&send).is_err());
    }
    send["recipients"] = json!(["*"]);
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(f.sent[0].0, "前端");
    assert_eq!(f.sent[1].0, "后端");
    assert!(f.sent[0].1.contains("--member 前端"));
    assert!(f.sent[0].1.contains("@后端"));
    let data = s.request(&scope).unwrap();
    assert_eq!(data["feed"].as_array().unwrap().len(), 3);
    assert_eq!(data["feed"][0]["state"], "processed");
    send["recipients"] = json!(["后端"]);
    f.lose_receipt = true;
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent[2].0, "后端");
    let lost = s.request(&scope).unwrap();
    assert_eq!(lost["feed"][0]["state"], "uncertain");
    assert!(s.request(&send).is_err());
    let mut ack = scope.clone();
    ack["op"] = json!("team_ack");
    ack["message"] = lost["feed"][0]["id"].clone();
    s.request(&ack).unwrap();
    assert!(s.request(&ack).is_err());
    assert_eq!(s.request(&scope).unwrap()["feed"][0]["state"], "cancelled");
    assert_eq!(f.sent.len(), 3);
    f.lose_receipt = false;
    send["body"] = json!("下条消息");
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    assert!(f.sent[3].1.contains("下条消息"));
}
#[test]
fn polling_unchanged_roles_never_writes_or_spins_and_recovery_clears_errors() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let writes = s.db.total_changes();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert_eq!(s.db.total_changes(), writes);
    f.offline = true;
    s.role_poll = Default::default();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"][0]["status"], "disconnected");
    assert_eq!(data["conversations"][0]["error"], "Core unavailable");
    f.offline = false;
    s.request(
        &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":data["team"]["crew"],"body":"hello","recipients":["前端"]}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"][0]["status"], "idle");
    assert_eq!(data["conversations"][0]["error"], "");
}

#[test]
fn broadcasts_group_only_for_display_and_failed_recipients_do_not_stall_others() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let mut cmd = json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":data["team"]["crew"],"body":"hello","recipients":["*"],"operation_id":"broadcast"});
    s.request(&cmd).unwrap();
    s.request(&cmd).unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 1);
    assert_eq!(f.sent[0].0, "后端");
    let data = s.request(&scope).unwrap();
    let rows = data["feed"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|m| m["kind"] == "message").count(), 2);
    let key = rows[0]["group"].as_str().unwrap();
    assert_eq!(key.len(), 32);
    assert_eq!(rows[1]["group"], key);
    assert_eq!(rows[1]["broadcast"], true);
    assert_eq!(rows[0]["state"], "processed");
    assert_eq!(rows[1]["state"], "failed");
    cmd["recipients"] = json!(["前端", "后端"]);
    cmd["operation_id"] = json!("multi");
    s.request(&cmd).unwrap();
    let data = s.request(&scope).unwrap();
    assert_eq!(data["feed"][0]["broadcast"], false);
    assert_ne!(data["feed"][0]["group"], key);
    assert_eq!(data["feed"][0]["group"], data["feed"][1]["group"]);
    cmd["recipients"] = json!(["后端"]);
    cmd["operation_id"] = json!("single");
    s.request(&cmd).unwrap();
    let data = s.request(&scope).unwrap();
    assert!(data["feed"][0].get("group").is_none());
    assert!(data["feed"][0].get("broadcast").is_none());
}
