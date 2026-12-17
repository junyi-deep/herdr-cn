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
const SESSION: &str = "12dc11c9-049c-4389-9a65-f199356ebbb8";

struct Mock {
    sent: Sender<(Target, String)>,
}
impl Mock {
    fn receipt() -> Receipt {
        Receipt {
            terminal: "t92".into(),
            session: String::new(),
            status: "working".into(),
        }
    }
}
impl Transport for Mock {
    fn probe(&mut self, target: &Target) -> Result<Probe, String> {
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
        Ok(Self::receipt())
    }
}
fn launch(home: &Path) -> (Runtime, Receiver<(Target, String)>) {
    let (sent, rx) = mpsc::channel();
    (Runtime::start(home.to_owned(), Mock { sent }).unwrap(), rx)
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
