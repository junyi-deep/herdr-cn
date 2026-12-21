//! Drive the worker, private loopback bridge and spool using only synthetic
//! CLI sessions. No installed agent, terminal or external service is used.
use crate::{DeliveryError, Probe, Receipt, Runtime, Target, Transport, interact};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tempfile::TempDir;

const SESSION: &str = "33333333-3333-4333-8333-333333333333";
const MEMBER: &str = "前端";
const LIMIT: Duration = Duration::from_secs(10);

struct Agent {
    stopped: Option<String>,
}
fn receipt(status: &str) -> Receipt {
    Receipt {
        terminal: "t1b".into(),
        session: SESSION.into(),
        status: status.into(),
    }
}
impl Transport for Agent {
    fn initialize(&mut self, _: &Target, _: &str, _: &Path) -> Result<Receipt, DeliveryError> {
        Ok(receipt("idle"))
    }
    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        if self.stopped.as_ref() == Some(&t.ownership) {
            Ok(Probe::Resumable(receipt("exited")))
        } else {
            Ok(Probe::Live(receipt("idle")))
        }
    }
    fn deliver(&mut self, _: &Target, _: &str) -> Result<Receipt, DeliveryError> {
        Ok(receipt("idle"))
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("a role must not resume automatically")
    }
}

struct Fixture {
    home: TempDir,
    rt: Runtime,
    scope: Value,
    owner: String,
    other: String,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.rt.shutdown();
    }
}

impl Fixture {
    fn new() -> Self {
        let home = TempDir::new().unwrap();
        let rt = Runtime::start_teams(home.path().to_owned(), Agent { stopped: None }).unwrap();
        let create = json!({"op":"team_create","space":"s","project":home.path(),"name":"测试"});
        let first = rt.request(create.clone()).unwrap();
        let second = rt.request(create).unwrap();
        let scope =
            json!({"op":"team_snapshot","space":"s","project":home.path(),"id":first["id"]});
        let data = rt.request(scope.clone()).unwrap();
        rt.request(json!({"op":"team_add","space":"s","project":home.path(),"id":first["id"],
            "expected_crew":data["team"]["crew"],"member":{"id":MEMBER,"agent":"codex","role":"开发"}})).unwrap();
        let mut fixture = Self {
            home,
            rt,
            scope,
            owner: String::new(),
            other: second["id"].as_str().unwrap().to_owned(),
        };
        let ready = fixture.wait(|s| s["conversations"][0]["status"] == "idle");
        fixture.owner = ready["conversations"][0]["owner"]
            .as_str()
            .unwrap()
            .to_owned();
        fixture
    }
    fn spool(&self) -> PathBuf {
        self.home.path().join("mission/spool")
    }
    fn wait(&self, ready: impl Fn(&Value) -> bool) -> Value {
        let until = Instant::now() + LIMIT;
        loop {
            let data = self.rt.request(self.scope.clone()).unwrap();
            if ready(&data) {
                return data;
            }
            assert!(
                Instant::now() < until,
                "timed out waiting for synthetic runtime state"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn restart(&mut self, stopped: bool) {
        self.rt.shutdown();
        self.rt = Runtime::start_teams(
            self.home.path().to_owned(),
            Agent {
                stopped: stopped.then(|| self.owner.clone()),
            },
        )
        .unwrap();
        self.wait(|s| s["conversations"][0]["status"] == if stopped { "exited" } else { "idle" });
    }
    fn live(&self, card: Value, wait: Duration) -> JoinHandle<anyhow::Result<Value>> {
        let spool = self.spool();
        let team = self.scope["id"].as_str().unwrap().to_owned();
        let owner = self.owner.clone();
        thread::spawn(move || interact(&spool, &team, &owner, MEMBER, "codex", SESSION, card, wait))
    }
    fn request(&self, live: bool) -> Value {
        let data = self.wait(|s| {
            s["interactions"]
                .as_array()
                .is_some_and(|items| items.len() == 1)
        });
        let card = &data["interactions"][0];
        assert_eq!(card["live"] == true, live);
        assert!(card["member"] == MEMBER && card["owner"] == self.owner);
        let mut req = self.scope.clone();
        req["op"] = json!(if live { "team_respond" } else { "team_answer" });
        req["request"] = card["id"].clone();
        req["owner"] = card["owner"].clone();
        req["member"] = card["member"].clone();
        req
    }
    fn question(&self) -> Value {
        let data = self.rt.request(self.scope.clone()).unwrap();
        self.rt.request(json!({"op":"team_chat","space":"s","project":self.home.path(),"id":self.scope["id"],
            "expected_crew":data["team"]["crew"],"body":"讨论方案","recipients":[MEMBER]})).unwrap();
        let data = self.wait(|s| s["feed"][0]["state"] == "processed");
        let report = json!({"id":format!("ask:{}",self.owner),"message":data["feed"][0]["id"],
            "member":MEMBER,"route":self.owner,"mcp_team":self.scope["id"],
            "kind":"question","body":"选择范围","questions":[{"question":"选择范围",
                "options":["前端","后端"],"multi":true,"custom":true}]});
        // Repeat the same external event, never a second logical question.
        for name in ["a.json", "b.json"] {
            let tmp = self.spool().join("pending");
            fs::write(&tmp, report.to_string()).unwrap();
            fs::rename(tmp, self.spool().join(name)).unwrap();
        }
        self.request(false)
    }
}

fn approval() -> Value {
    json!({"kind":"approval","tool":"fixture","detail":"private fixture input","cwd":"fixture"})
}

#[test]
fn live_approvals_are_one_shot_and_scoped_to_the_verified_role() {
    let f = Fixture::new();
    let team = f.scope["id"].as_str().unwrap();
    for (id, session) in [
        (f.other.as_str(), SESSION),
        (team, "44444444-4444-4444-8444-444444444444"),
    ] {
        assert!(
            interact(
                &f.spool(),
                id,
                &f.owner,
                MEMBER,
                "codex",
                session,
                approval(),
                LIMIT
            )
            .is_err()
        );
    }
    for decision in ["allow", "deny"] {
        let caller = f.live(approval(), LIMIT);
        let mut req = f.request(true);
        req["decision"] = json!(decision);
        let mut other = f.scope.clone();
        other["id"] = json!(f.other);
        assert_eq!(f.rt.request(other).unwrap()["interactions"], json!([]));
        for (key, bad) in [
            ("id", json!(f.other)),
            ("space", json!("other")),
            ("member", json!("后端")),
            ("owner", json!("stale")),
            ("decision", json!("always")),
            ("answers", json!([])),
        ] {
            let mut wrong = req.clone();
            wrong[key] = bad;
            assert!(f.rt.request(wrong).is_err());
        }
        f.rt.request(req.clone()).unwrap();
        assert_eq!(
            caller.join().unwrap().unwrap(),
            json!({"decision":decision})
        );
        assert!(f.rt.request(req).is_err());
        let after = f.rt.request(f.scope.clone()).unwrap();
        assert_eq!(after["interactions"], json!([]));
        assert!(!after.to_string().contains("private fixture input"));
    }
}

#[test]
fn pending_hook_holds_ordinary_messages_until_the_decision() {
    let f = Fixture::new();
    let caller = f.live(approval(), LIMIT);
    let mut decision = f.request(true);
    let data = f.rt.request(f.scope.clone()).unwrap();
    assert_eq!(data["conversations"][0]["status"], "waiting_permission");
    f.rt.request(
        json!({"op":"team_chat","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":data["team"]["crew"],"body":"后续消息","recipients":[MEMBER]}),
    )
    .unwrap();
    thread::sleep(Duration::from_millis(650));
    let snapshot = f.rt.request(f.scope.clone()).unwrap();
    assert_eq!(snapshot["feed"][0]["state"], "pending");
    assert_eq!(snapshot["feed"][0]["tries"], 0);
    decision["decision"] = json!("deny");
    f.rt.request(decision).unwrap();
    assert_eq!(caller.join().unwrap().unwrap(), json!({"decision":"deny"}));
    f.wait(|s| s["feed"][0]["state"] == "processed");
}

#[test]
fn native_questions_only_answer_the_waiting_client_and_do_not_start_a_turn() {
    let f = Fixture::new();
    let original = f.rt.request(f.scope.clone()).unwrap();
    let caller = f.live(
        json!({"kind":"question","questions":[
        {"question":"哪一个？","options":["甲","乙"],"custom":false},
        {"question":"补充说明"}]}),
        LIMIT,
    );
    let mut req = f.request(true);
    req["decision"] = json!("allow");
    assert!(f.rt.request(req.clone()).is_err());
    req.as_object_mut().unwrap().remove("decision");
    for invalid in [json!([]), json!([0, 1]), json!([0])] {
        req["answers"] =
            json!([{"selected":invalid,"custom":"禁用自定义"},{"selected":[],"custom":"其他"}]);
        assert!(f.rt.request(req.clone()).is_err());
    }
    req["answers"] = json!([{"selected":[1],"custom":""},{"selected":[],"custom":"  其他  "}]);
    f.rt.request(req.clone()).unwrap();
    assert_eq!(
        caller.join().unwrap().unwrap(),
        json!({"answers":[["乙"],["其他"]]})
    );
    assert!(f.rt.request(req).is_err());
    assert_eq!(
        original["feed"],
        f.rt.request(f.scope.clone()).unwrap()["feed"]
    );
}

#[test]
fn expiration_and_runtime_disconnect_cannot_be_answered_or_recovered() {
    let mut f = Fixture::new();
    let caller = f.live(approval(), Duration::from_secs(2));
    let mut expired = f.request(true);
    expired["decision"] = json!("allow");
    assert!(caller.join().unwrap().is_err());
    f.wait(|s| s["interactions"] == json!([]));
    assert!(f.rt.request(expired).is_err());
    let caller = f.live(approval(), LIMIT);
    let mut stale = f.request(true);
    stale["decision"] = json!("allow");
    f.restart(false);
    assert!(caller.join().unwrap().is_err());
    assert!(f.rt.request(stale).is_err());
    assert_eq!(
        f.rt.request(f.scope.clone()).unwrap()["interactions"],
        json!([])
    );
}

#[test]
fn stale_endpoint_and_dropped_client_cannot_grant_approval() {
    use std::{
        io::{Read, Write},
        net::{Ipv4Addr, TcpStream},
    };
    fn frame(socket: &mut TcpStream, value: &Value) {
        let bytes = serde_json::to_vec(value).unwrap();
        socket
            .write_all(&(bytes.len() as u32).to_be_bytes())
            .unwrap();
        socket.write_all(&bytes).unwrap();
    }

    let mut f = Fixture::new();
    let path = f.home.path().join("mission/interaction.local");
    let mut stale: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    f.restart(false);
    let current: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    // Simulate port reuse by pointing the old fixture at our new listener.
    // Neither side ever contacts a port outside this isolated test.
    let private = f.home.path().join("retired");
    let spool = private.join("spool");
    fs::create_dir_all(&spool).unwrap();
    stale["port"] = current["port"].clone();
    fs::write(private.join("interaction.local"), stale.to_string()).unwrap();
    assert!(
        interact(
            &spool,
            f.scope["id"].as_str().unwrap(),
            &f.owner,
            MEMBER,
            "codex",
            SESSION,
            approval(),
            LIMIT
        )
        .is_err()
    );
    assert_eq!(
        f.rt.request(f.scope.clone()).unwrap()["interactions"],
        json!([])
    );

    // Close a real client stream as soon as the card becomes visible.
    let port = u16::try_from(current["port"].as_u64().unwrap()).unwrap();
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    client.set_read_timeout(Some(LIMIT)).unwrap();
    frame(&mut client, &current["client"]);
    let mut len = [0; 4];
    client.read_exact(&mut len).unwrap();
    let size = u32::from_be_bytes(len) as usize;
    assert!(size <= 512);
    let mut bytes = vec![0; size];
    client.read_exact(&mut bytes).unwrap();
    assert!(serde_json::from_slice::<Value>(&bytes).unwrap() == current["host"]);
    frame(
        &mut client,
        &json!({"team":f.scope["id"],"member":MEMBER,"owner":f.owner,
        "session":SESSION,"agent":"codex","card":approval(),"wait":30_000}),
    );
    let mut req = f.request(true);
    let data = f.rt.request(f.scope.clone()).unwrap();
    for op in ["team_offline", "team_close"] {
        assert!(
            f.rt.request_stop(
                json!({"op":op,"operation_id":"do-not-stop",
            "owner":f.owner,"member":MEMBER,"id":f.scope["id"],"expected_status":"idle",
            "space":"s","project":f.home.path()}),
                |_, _| panic!("open interaction")
            )
            .unwrap_err()
            .contains("Resolve the open request first")
        );
    }
    let batch = json!({"op":"team_permission","confirm_replace":true,
        "permission":"inherit","expected_permission":"collaboration","id":f.scope["id"],
        "space":"s","project":f.home.path(),"expected_crew":data["team"]["crew"],
        "roles":[{"member":MEMBER,"owner":f.owner,"expected_status":"idle","permission":"collaboration"}]});
    assert!(
        f.rt.request_with_probe(batch, |_| Ok(Probe::Live(receipt("idle"))))
            .unwrap_err()
            .contains("Resolve the open request first")
    );
    assert!(
        f.rt.request(json!({"op":"team_edit","confirm_replace":true,
        "permission":"inherit","owner":f.owner,"member":MEMBER,"id":f.scope["id"],
        "space":"s","project":f.home.path(),"expected_crew":data["team"]["crew"]}))
            .is_err()
    );
    drop(client);
    f.wait(|s| s["interactions"] == json!([]));
    req["decision"] = json!("allow");
    assert!(f.rt.request(req).is_err());
}

#[test]
fn durable_question_survives_restart_and_queues_only_one_verified_answer() {
    let mut f = Fixture::new();
    let mut req = f.question();
    f.restart(false);
    assert_eq!(f.request(false)["request"], req["request"]);
    for indices in [json!([]), json!([1, 1]), json!([2])] {
        req["answers"] = json!([{"selected":indices,"custom":""}]);
        assert!(f.rt.request(req.clone()).is_err());
    }
    req["answers"] = json!([{"selected":[0,1],"custom":"文档"}]);
    for (field, value) in [
        ("id", json!(f.other)),
        ("owner", json!("stale")),
        ("member", json!("后端")),
    ] {
        let mut bad = req.clone();
        bad[field] = value;
        assert!(f.rt.request(bad).is_err());
    }
    req["operation_id"] = json!("answer");
    let result = f.rt.request(req.clone()).unwrap();
    assert_eq!(f.rt.request(req.clone()).unwrap(), result);
    req["operation_id"] = json!("different");
    assert!(f.rt.request(req.clone()).is_err());
    let data = f.wait(|s| {
        s["feed"][0]["reply_to"] == req["request"] && s["feed"][0]["state"] == "processed"
    });
    assert_eq!(data["interactions"], json!([]));
    let feed = data["feed"].as_array().unwrap();
    assert_eq!(
        feed.iter()
            .filter(|m| m["reply_to"] == req["request"])
            .count(),
        1
    );
    assert_eq!(feed[0]["body"], "选择范围 → 前端、后端、文档");
    assert_eq!(feed[0]["recipient"], MEMBER);
    assert_eq!(feed[1]["state"], "answered");
}

#[test]
fn retrying_an_exited_role_preserves_the_question_but_revokes_its_answer() {
    let mut f = Fixture::new();
    let mut old = f.question();
    f.restart(true);
    let mut retry = f.scope.clone();
    retry["op"] = json!("team_retry");
    retry["member"] = json!(MEMBER);
    retry["owner"] = json!(f.owner);
    f.rt.request(retry).unwrap();
    let data = f.wait(|s| s["conversations"][0]["status"] == "idle");
    assert_ne!(data["conversations"][0]["owner"], f.owner);
    assert_eq!(data["interactions"], json!([]));
    let q = data["feed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == old["request"])
        .unwrap();
    assert_eq!(q["state"], "cancelled");
    assert_eq!(q["body"], "选择范围");
    old["answers"] = json!([{"selected":[1],"custom":""}]);
    assert!(f.rt.request(old).is_err());
}

fn release_request(f: &Fixture) -> Value {
    let id = f.scope["id"].as_str().unwrap();
    json!({"op":"team_delete","id":id,"space":"s","project":f.home.path(),
        "operation_id":format!("team-delete-{id}"), "release":{"name":"测试","roles":[
            {"member":MEMBER,"owner":f.owner,"status":"idle","terminal":"t1b"}
        ],"confirm_idle":false}})
}

#[test]
fn release_checks_the_review_then_frees_only_the_confirmed_session() {
    let f = Fixture::new();
    let req = release_request(&f);
    let reject = |_: &Target, _: &str| panic!("stale or replayed stop");
    for field in ["owner", "member", "terminal", "status"] {
        let mut stale = req.clone();
        stale["release"]["roles"][0][field] = json!("changed");
        assert!(f.rt.delete_releasing_roles(stale, reject).is_err());
    }
    for field in ["id", "space", "project", "operation_id", "unexpected"] {
        let mut stale = req.clone();
        stale[field] = json!("changed");
        assert!(f.rt.delete_releasing_roles(stale, reject).is_err());
    }
    let mut wrong = req.clone();
    wrong["release"]["name"] = json!("renamed");
    assert!(f.rt.delete_releasing_roles(wrong, reject).is_err());
    assert!(f.rt.reserved_sessions("codex").unwrap().contains(SESSION));
    let mut count = 0;
    let reply =
        f.rt.delete_releasing_roles(req.clone(), |t, status| {
            assert_eq!(status, "idle");
            assert_eq!(t.terminal, "t1b");
            assert_eq!(t.ownership, f.owner);
            assert_eq!(t.session, SESSION);
            assert_eq!(
                f.rt.request(f.scope.clone())?["conversations"][0]["status"],
                "closing"
            );
            count += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(reply["id"], f.scope["id"]);
    assert_eq!(count, 1);
    assert!(!f.rt.reserved_sessions("codex").unwrap().contains(SESSION));
    assert!(f.rt.delete_releasing_roles(req, reject).is_err());
    let remaining = f.rt.request(json!({"op":"teams","space":"s"})).unwrap();
    assert_eq!(remaining["teams"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["teams"][0]["id"], f.other);
}

#[test]
fn release_does_not_delete_or_repeat_an_unconfirmed_stop_after_restart() {
    let mut f = Fixture::new();
    let req = release_request(&f);
    assert!(
        f.rt.delete_releasing_roles(req.clone(), |_, _| Err("lost response".into()))
            .is_err()
    );
    f.restart(true);
    assert!(
        f.rt.delete_releasing_roles(req, |_, _| panic!("stop replayed"))
            .is_err()
    );
    let role = &f.rt.request(f.scope.clone()).unwrap()["conversations"][0];
    assert_eq!(role["owner"], f.owner);
    assert_eq!(role["session"], SESSION);
    assert_eq!(role["status"], "exited");
}
