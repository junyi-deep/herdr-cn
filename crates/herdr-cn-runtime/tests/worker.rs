//! Exercise the actual worker and out-of-process helper without a paid Agent.
use herdr_cn_runtime::{DeliveryError, Probe, Receipt, Runtime, Target, Transport};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const LIMIT: Duration = Duration::from_secs(10);
const CLAUDE_SESSION: &str = "82d4a77f-3dc4-400f-9171-c457c53505e3";
const SESSION: &str = "12dc11c9-049c-4389-9a65-f199356ebbb8";

struct Mock {
    sent: Sender<(Target, String)>,
    role_status: &'static str,
}
impl Mock {
    fn receipt() -> Receipt {
        Receipt {
            terminal: "t92".into(),
            session: String::new(),
            status: "working".into(),
        }
    }
    fn role_receipt(target: &Target, status: &str) -> Receipt {
        Receipt {
            terminal: format!("t{}", target.member.id),
            status: status.into(),
            session: if target.member.agent == "claude" {
                CLAUDE_SESSION.into()
            } else {
                String::new()
            },
        }
    }
}
impl Transport for Mock {
    fn initialize(
        &mut self,
        target: &Target,
        key: &str,
        spool: &Path,
    ) -> Result<Receipt, DeliveryError> {
        assert!(spool.is_dir());
        self.sent.send((target.clone(), key.to_owned())).unwrap();
        Ok(Self::role_receipt(target, self.role_status))
    }
    fn probe(&mut self, target: &Target) -> Result<Probe, String> {
        if target.task == "@team" {
            return Ok(Probe::Live(Self::role_receipt(target, self.role_status)));
        }
        assert!(target.terminal.is_empty() || target.terminal == "t92");
        Ok(Probe::Live(Self::receipt()))
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("unexpected resume")
    }
    fn deliver(&mut self, target: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        let (_, message) = prompt.rsplit_once(" --message ").unwrap();
        let id = message.split_whitespace().next().unwrap();
        assert_eq!(id.len(), 32);
        self.sent.send((target.clone(), id.into())).unwrap();
        if target.task == "@team" {
            return Ok(Self::role_receipt(target, self.role_status));
        }
        Ok(Self::receipt())
    }
}

#[test]
fn role_stop_is_reserved_once_and_replacement_requires_a_confirmed_exit() {
    let home = TempDir::new().unwrap();
    let (sent, rx) = mpsc::channel();
    let rt = Runtime::start_teams(
        home.path().to_owned(),
        Mock {
            sent,
            role_status: "idle",
        },
    )
    .unwrap();
    let team = rt
        .request(json!({"op":"team_create","space":"s","project":home.path(),"name":"小队"}))
        .unwrap();
    let scope = json!({"op":"team_snapshot","space":"s","id":team["id"],"project":home.path()});
    let snapshot = || rt.request(scope.clone()).unwrap();
    let idle = || {
        let start = Instant::now();
        loop {
            let data = snapshot();
            if data["conversations"][0]["status"] == "idle" {
                return data;
            }
            assert!(start.elapsed() < LIMIT);
            thread::sleep(Duration::from_millis(10));
        }
    };
    let mut add = scope.clone();
    add["op"] = json!("team_add");
    add["member"] = json!({"id":"1","role":"开发","agent":"codex"});
    add["expected_crew"] = snapshot()["team"]["crew"].clone();
    rt.request(add).unwrap();
    let (first, _) = rx.recv_timeout(LIMIT).unwrap();
    let data = idle();
    let mut offline = json!({"op":"team_offline","operation_id":"stop","id":team["id"],"space":"s",
        "project":home.path(),"owner":first.ownership,"member":"1","expected_status":"idle"});
    let chat = json!({"op":"team_chat","space":"s","project":home.path(),"id":team["id"],
        "expected_crew":data["team"]["crew"],"body":"hi","recipients":["1"]});
    let unexpected = |_: &Target, _: &str| panic!("must not stop");
    assert!(rt.request(offline.clone()).is_err());
    for (key, value) in [
        ("owner", "wrong"),
        ("project", "wrong"),
        ("expected_status", "done"),
        ("member", "2"),
        ("operation_id", ""),
    ] {
        let mut invalid = offline.clone();
        invalid[key] = json!(value);
        assert!(rt.request_stop(invalid, unexpected).is_err());
    }
    let result = rt
        .request_stop(offline.clone(), |target, status| {
            assert_eq!(target.ownership, first.ownership);
            assert_eq!(target.terminal, "t1");
            assert_eq!(status, "idle");
            assert_eq!(snapshot()["conversations"][0]["status"], "stopping");
            assert!(rt.request_stop(offline.clone(), unexpected).is_err());
            assert!(rt.request(chat.clone()).is_err());
            Ok(())
        })
        .unwrap();
    assert!(result.get("replayed").is_none());
    assert_eq!(
        rt.request_stop(offline.clone(), unexpected).unwrap()["replayed"],
        true
    );
    let data = snapshot();
    assert_eq!(data["conversations"][0]["status"], "offline");
    assert_eq!(data["conversations"][0]["closed"], false);
    assert_eq!(data["conversations"][0]["terminal"], "");
    assert!(rt.request(chat).is_err());
    let mut close = offline.clone();
    close["expected_status"] = json!("offline");
    close["op"] = json!("team_close");
    close["operation_id"] = json!("hide");
    rt.request_stop(close.clone(), unexpected).unwrap();
    assert_eq!(snapshot()["conversations"][0]["closed"], true);
    assert_eq!(
        rt.request_stop(close.clone(), unexpected).unwrap()["replayed"],
        true
    );
    assert_eq!(snapshot()["conversations"][0]["needs_new"], true);
    let mut online = close;
    online["op"] = json!("team_online");
    online["operation_id"] = json!("start");
    assert!(rt.request(online.clone()).is_err());
    online["confirm_new"] = json!(true);
    let started = rt.request(online.clone()).unwrap();
    assert!(started.get("replayed").is_none());
    assert_eq!(rt.request(online).unwrap()["replayed"], true);
    let (second, _) = rx.recv_timeout(LIMIT).unwrap();
    assert_ne!(second.ownership, first.ownership);
    assert_eq!(idle()["conversations"][0]["closed"], false);
    offline["op"] = json!("team_close");
    offline["operation_id"] = json!("close");
    assert!(rt.request_stop(offline.clone(), unexpected).is_err());
    offline["owner"] = json!(second.ownership);
    rt.request_stop(offline.clone(), |_, _| {
        assert_eq!(snapshot()["conversations"][0]["status"], "closing");
        Ok(())
    })
    .unwrap();
    assert_eq!(snapshot()["conversations"][0]["closed"], true);
    let mut again = offline.clone();
    again["op"] = json!("team_online");
    again["expected_status"] = json!("offline");
    again["operation_id"] = json!("again");
    again["confirm_new"] = json!(true);
    rt.request(again).unwrap();
    let (third, _) = rx.recv_timeout(LIMIT).unwrap();
    idle();
    offline["owner"] = json!(third.ownership);
    offline["operation_id"] = json!("lost");
    assert!(
        rt.request_stop(offline.clone(), |_, _| Err("Lost stop receipt".into()))
            .is_err()
    );
    assert!(rt.request_stop(offline, unexpected).is_err());
    assert_ne!(snapshot()["conversations"][0]["status"], "offline");
    assert!(rx.try_recv().is_err());
    rt.shutdown();
}

#[test]
fn changing_permission_rechecks_the_native_terminal_outside_the_store_lock() {
    verify_replacement("idle", "done");
    verify_replacement("done", "idle");
}

fn verify_replacement(role_status: &'static str, other_status: &str) {
    let home = TempDir::new().unwrap();
    let (sent, rx) = mpsc::channel();
    let rt = Runtime::start_teams(home.path().to_owned(), Mock { sent, role_status }).unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"one","name":"Solo","members":[
            {"id":"1","agent":"codex","role":"开发"}
        ]}}),
    )
    .unwrap();
    let crew = rt.request(json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let team = rt
        .request(json!({"op":"team_create","name":"Demo","space":"s",
        "project":home.path(),"template":crew}))
        .unwrap();
    let (first, _) = rx.recv_timeout(LIMIT).unwrap();
    let snapshot = || {
        rt.request(json!({"op":"team_snapshot","space":"s",
        "project":home.path(),"id":team["id"]}))
            .unwrap()
    };
    let start = Instant::now();
    while snapshot()["conversations"][0]["status"] != role_status {
        assert!(start.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(10));
    }
    let req = json!({"op":"team_edit","operation_id":"replace","id":team["id"],"space":"s",
        "project":home.path(),"owner":first.ownership,"expected_crew":crew,
        "member":"1","permission":"inherit","confirm_replace":true,"expected_status":role_status});
    assert!(rt.request(req.clone()).is_err());
    for (terminal, status) in [
        ("t1", "working"),
        ("t2", role_status),
        ("t1", other_status),
        ("t1", "waiting_permission"),
    ] {
        assert!(
            rt.request_with_probe(req.clone(), |_| {
                assert_eq!(snapshot()["conversations"][0]["owner"], first.ownership);
                Ok(Probe::Live(Receipt {
                    terminal: terminal.into(),
                    status: status.into(),
                    session: String::new(),
                }))
            })
            .is_err()
        );
    }
    let result = rt
        .request_with_probe(req.clone(), |t| {
            Ok(Probe::Live(Mock::role_receipt(t, role_status)))
        })
        .unwrap();
    assert_eq!(result["replaced"], true);
    assert_eq!(rt.request(req).unwrap(), result);
    assert_ne!(rx.recv_timeout(LIMIT).unwrap().0.ownership, first.ownership);
    rt.shutdown();
}

#[test]
fn team_permission_probes_every_changed_role_before_committing_the_batch() {
    let home = TempDir::new().unwrap();
    let (sent, rx) = mpsc::channel();
    let rt = Runtime::start_teams(
        home.path().to_owned(),
        Mock {
            sent,
            role_status: "idle",
        },
    )
    .unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"pair","name":"Pair","members":[
            {"id":"1","agent":"codex","role":"开发"},
            {"id":"2","agent":"claude","role":"测试"}
        ]}}),
    )
    .unwrap();
    let crew = rt.request(json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let team = rt
        .request(json!({"op":"team_create","space":"s","project":home.path(),
        "name":"Demo","template":crew}))
        .unwrap();
    for _ in 0..2 {
        rx.recv_timeout(LIMIT).unwrap();
    }
    let snapshot = || {
        rt.request(
            json!({"op":"team_snapshot","space":"s","project":home.path(),
        "id":team["id"]}),
        )
        .unwrap()
    };
    let start = Instant::now();
    let roles = loop {
        let data = snapshot();
        let roles = data["conversations"].as_array().unwrap();
        if roles.len() == 2 && roles.iter().all(|r| r["status"] == "idle") {
            break roles.clone();
        }
        assert!(start.elapsed() < LIMIT);
        thread::sleep(Duration::from_millis(10));
    };
    let review = roles
        .iter()
        .map(|r| {
            json!({"member":r["member"],"owner":r["owner"],
        "permission":r["permission"],"expected_status":r["status"]})
        })
        .collect::<Vec<_>>();
    let req = json!({"op":"team_permission","operation_id":"batch","id":team["id"],
        "space":"s","project":home.path(),"roles":review,"expected_crew":crew,
        "expected_permission":"collaboration","permission":"inherit","confirm_replace":true,"confirm_resume":true});
    assert!(rt.request(req.clone()).is_err());
    let mut invalid = req.clone();
    invalid["op"] = json!(" team_permission ");
    assert!(rt.request(invalid).is_err());
    for (terminal, status) in [("t1", "idle"), ("t2", "waiting_input"), ("t2", "done")] {
        let mut seen = Vec::new();
        let rejected = rt.request_with_restart(
            req.clone(),
            |t| {
                assert_eq!(snapshot()["conversations"], json!(roles));
                seen.push(t.member.id.clone());
                let mut r = Mock::role_receipt(t, "idle");
                if t.member.id == "2" {
                    r.terminal = terminal.into();
                    r.status = status.into();
                }
                Ok(Probe::Live(r))
            },
            |_, _| panic!("never stop without checking the full roster"),
        );
        assert!(rejected.is_err());
        assert_eq!(seen, ["1", "2"]);
        assert_eq!(snapshot()["conversations"], json!(roles));
        assert!(rx.try_recv().is_err());
    }
    let mut stopped = Vec::new();
    let result = rt
        .request_with_restart(
            req.clone(),
            |t| Ok(Probe::Live(Mock::role_receipt(t, "idle"))),
            |t, status| {
                assert_eq!(status, "idle");
                assert_eq!(t.ownership, roles[1]["owner"]);
                assert_eq!(t.session, CLAUDE_SESSION);
                assert!(rx.try_recv().is_err());
                stopped.push(t.member.id.clone());
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(stopped, ["2"]);
    assert_eq!(result["replaced"], json!(["1", "2"]));
    assert_eq!(rt.request(req).unwrap(), result);
    let mut launched = Vec::new();
    for _ in 0..2 {
        let (new, _) = rx.recv_timeout(LIMIT).unwrap();
        assert!(roles.iter().all(|r| r["owner"] != new.ownership));
        assert_eq!(new.permission, herdr_cn_runtime::Permission::Inherit);
        if new.member.agent == "claude" {
            let source = new.source.unwrap();
            assert_eq!(source.mode, herdr_cn_runtime::SourceMode::Resume);
            assert_eq!(source.id, CLAUDE_SESSION);
        } else {
            assert!(new.source.is_none());
        }
        launched.push(new.member.id);
    }
    launched.sort();
    assert_eq!(launched, ["1", "2"]);
    assert_eq!(snapshot()["team"]["permission"], "inherit");
    assert!(rx.try_recv().is_err());
    rt.shutdown();
}

#[test]
fn standalone_role_can_ask_the_user_and_message_its_team_without_a_task() {
    let home = TempDir::new().unwrap();
    let (sent, rx) = mpsc::channel();
    let rt = Runtime::start_teams(
        home.path().to_owned(),
        Mock {
            sent,
            role_status: "idle",
        },
    )
    .unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"duo","name":"Pair","members":[
            {"id":"1","agent":"codex","role":"开发"},
            {"id":"2","agent":"claude","role":"设计"}
        ]}}),
    )
    .unwrap();
    let templates = rt.request(json!({"op":"templates"})).unwrap();
    let created = rt
        .request(
            json!({"op":"team_create","name":"Demo","space":"s","permission":"inherit",
        "project":home.path(),"template":templates["crews"][0]}),
        )
        .unwrap();
    let mut roles = [
        rx.recv_timeout(LIMIT).unwrap(),
        rx.recv_timeout(LIMIT).unwrap(),
    ];
    roles.sort_by(|a, b| a.0.member.id.cmp(&b.0.member.id));
    let [(first, key), (second, _)] = roles;
    let emit = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"))
            .env("HERDR_CN_SPOOL", home.path().join("mission/spool"))
            .env("HERDR_CN_MESSAGE", &key)
            .env("HERDR_CN_MEMBER", &first.member.id)
            .env("HERDR_CN_ROUTE", &first.ownership)
            .env("CODEX_THREAD_ID", SESSION)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    emit(&[
        "--route",
        &second.ownership,
        "message",
        "wrong route",
        "--to",
        "2",
    ]);
    emit(&["--member", "2", "message", "wrong member", "--to", "*"]);
    emit(&["question", "如何继续？"]);
    emit(&["message", "正在讨论", "--to", "user"]);
    for _ in 0..2 {
        emit(&["--id", "stable-note", "message", "定向消息", "--to", "@2"]);
    }
    emit(&["message", "全员消息", "--to", "*"]);
    for _ in 0..2 {
        let (recipient, _) = rx.recv_timeout(LIMIT).unwrap();
        assert_eq!(recipient.ownership, second.ownership);
        assert_eq!(recipient.terminal, "t2");
    }
    let snap = rt
        .request(json!({"op":"team_snapshot","project":home.path(),"space":"s","id":created["id"]}))
        .unwrap();
    let feed = snap["feed"].as_array().unwrap();
    for (body, to) in [
        ("如何继续？", "user"),
        ("正在讨论", "user"),
        ("定向消息", "2"),
        ("全员消息", "2"),
    ] {
        assert_eq!(
            feed.iter()
                .filter(|m| m["body"] == body && m["sender"] == "1" && m["recipient"] == to)
                .count(),
            1
        );
    }
    assert!(
        !feed
            .iter()
            .any(|m| m["body"] == "wrong route" || m["body"] == "wrong member")
    );
    rt.shutdown();
    assert!(rx.try_recv().is_err());
}
fn launch(home: &Path) -> (Runtime, Receiver<(Target, String)>) {
    let (sent, rx) = mpsc::channel();
    (
        Runtime::start(
            home.to_owned(),
            Mock {
                sent,
                role_status: "idle",
            },
        )
        .unwrap(),
        rx,
    )
}

fn submit(home: &Path, message: &str, args: &[&str]) {
    let report = Command::new(env!("CARGO_BIN_EXE_herdr-cn-report"))
        .arg("--spool")
        .arg(home.join("mission").join("spool"))
        .args(["--message", message])
        .args(args)
        .env("CODEX_THREAD_ID", SESSION)
        .output()
        .unwrap();
    assert!(
        report.status.success(),
        "{}",
        String::from_utf8_lossy(&report.stderr)
    );
    assert!(serde_json::from_slice::<Value>(&report.stdout).unwrap()["queued"].is_string());
}

fn wait_for(rt: &Runtime, condition: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let snap = rt.request(json!({"op":"snapshot"})).unwrap();
        if condition(&snap) {
            return snap;
        }
        assert!(start.elapsed() < LIMIT, "timed out: {snap}");
        thread::sleep(Duration::from_millis(25));
    }
}

fn create(rt: &Runtime, home: &Path) {
    rt.request(
        json!({"op":"save_crew","crew":{"id":"mix","name":"团队","members":[
            {"id":"张三","agent":"codex","role":"开发"},
            {"id":"李四","agent":"claude","role":"审阅"}
        ]}}),
    )
    .unwrap();
    rt.request(
        json!({"op":"create","crew":"mix","goal":"验收","project":home,"criteria":"命令通过",
        "tasks":[{"id":"T1","member":"张三","title":"实现"}]}),
    )
    .unwrap();
}

#[test]
fn application_shutdown_offline_report_recovery_and_response() {
    let home = TempDir::new().unwrap();
    let (rt, inbox) = launch(home.path());
    let panel = rt.clone();
    let revision = rt.revision();
    create(&panel, home.path());
    drop(panel);
    let (first, key) = inbox.recv_timeout(LIMIT).unwrap();
    assert!(rt.revision() > revision);
    assert_eq!(first.member.id, "张三");
    assert!(first.terminal.is_empty());
    wait_for(&rt, |s| s["tasks"][0]["terminal"] == "t92");
    rt.freeze();
    assert!(rt.prepare_update().is_err());
    rt.shutdown();
    for _ in 0..2 {
        submit(
            home.path(),
            &key,
            &["--id", "stable-question", "question", "要发布吗？"],
        );
    }
    let (again, inbox) = launch(home.path());
    let snapshot = wait_for(&again, |s| s["mission"]["state"] == "waiting_user");
    assert_eq!(snapshot["tasks"][0]["session"], SESSION);
    assert_eq!(snapshot["questions"].as_array().unwrap().len(), 1);
    let q = &snapshot["questions"][0]["id"];
    again
        .request(json!({"op":"answer","message":q,"body":"先验证"}))
        .unwrap();
    let (second, answer) = inbox.recv_timeout(LIMIT).unwrap();
    assert_eq!(second.ownership, first.ownership);
    assert_eq!(second.terminal, "t92");
    assert_eq!(second.session, SESSION);
    submit(
        home.path(),
        &answer,
        &[
            "result",
            "已验收",
            "--artifacts",
            "docs/test.md",
            "--verification",
            "cargo test passed",
        ],
    );
    wait_for(&again, |s| s["mission"]["state"] == "completed");
    assert!(inbox.try_recv().is_err());
    again.freeze();
    again.prepare_update().unwrap();
    again.shutdown();
    let (updated, inbox) = launch(home.path());
    let after = wait_for(&updated, |s| s["mission"]["state"] == "completed");
    assert_eq!(after["tasks"][0]["result"], "已验收");
    assert!(inbox.try_recv().is_err());
    updated.shutdown();
}

#[test]
fn team_messages_are_individually_addressed_and_cannot_complete_tasks() {
    let home = TempDir::new().unwrap();
    let (rt, inbox) = launch(home.path());
    create(&rt, home.path());
    let (_, key) = inbox.recv_timeout(LIMIT).unwrap();
    submit(home.path(), &key, &["message", "请准备审阅", "--to", "*"]);
    let (reviewer, note) = inbox.recv_timeout(LIMIT).unwrap();
    assert_eq!(reviewer.member.id, "李四");
    assert_eq!(reviewer.member.agent, "claude");
    submit(
        home.path(),
        &note,
        &[
            "result",
            "冒用派发",
            "--artifacts",
            "test",
            "--verification",
            "check",
        ],
    );
    wait_for(&rt, |s| {
        s["feed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["kind"] == "error")
    });
    submit(home.path(), &note, &["processed"]);
    let snapshot = wait_for(&rt, |s| {
        s["feed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == note && m["state"] == "processed")
    });
    assert_ne!(snapshot["mission"]["state"], "completed");
    assert!(inbox.try_recv().is_err());
    rt.shutdown();
}

/// Persist an external effect, then stall before returning an acknowledgement.
struct StalledWriter(std::path::PathBuf);

impl Transport for StalledWriter {
    fn probe(&mut self, _: &Target) -> Result<Probe, String> {
        panic!("unexpected query")
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("unexpected reconnect")
    }
    fn deliver(&mut self, target: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        let (_, suffix) = prompt.rsplit_once(" --message ").unwrap();
        let key = suffix.split_whitespace().next().unwrap();
        let temp = self.0.join("writing");
        std::fs::write(
            &temp,
            json!({"id":key,"owner":target.ownership}).to_string(),
        )
        .unwrap();
        std::fs::rename(temp, self.0.join("external-effect.json")).unwrap();
        thread::sleep(Duration::from_secs(25));
        panic!("parent failed to terminate child")
    }
}

#[test]
fn process_death_after_side_effect_is_uncertain_until_offline_receipt() {
    let marker = "HERDR_CN_TEST_KILL_CHILD";
    if let Some(root) = std::env::var_os(marker) {
        let home = Path::new(&root);
        let rt = Runtime::start(home.to_owned(), StalledWriter(home.to_owned())).unwrap();
        create(&rt, home);
        thread::sleep(Duration::from_secs(20));
        panic!("expected abrupt process termination");
    }
    let home = TempDir::new().unwrap();
    let path = home.path().join("external-effect.json");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "process_death_after_side_effect_is_uncertain_until_offline_receipt",
        ])
        .env(marker, home.path())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while !path.exists() && start.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(20));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    let effect: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let (rt, inbox) = launch(home.path());
    let uncertain = wait_for(&rt, |s| s["unresolved"][0]["state"] == "uncertain");
    assert_eq!(uncertain["tasks"][0]["owner"], effect["owner"]);
    assert_eq!(uncertain["unresolved"][0]["id"], effect["id"]);
    assert!(inbox.try_recv().is_err());
    submit(
        home.path(),
        effect["id"].as_str().unwrap(),
        &[
            "result",
            "accepted",
            "--artifacts",
            "artifact.txt",
            "--verification",
            "fixture evidence",
        ],
    );
    wait_for(&rt, |s| s["mission"]["state"] == "completed");
    assert!(inbox.try_recv().is_err());
    rt.shutdown();
}
