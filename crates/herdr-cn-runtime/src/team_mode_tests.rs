use super::*;
use crate::Runtime;
use std::collections::HashMap;
use std::time::{Duration, Instant};

fn setup(root: &Path) -> Value {
    let mut s = open(root);
    let scope = create(&mut s);
    let mut transport = Roles::default();
    run(&mut s, &mut transport);
    run(&mut s, &mut transport);
    scope
}

fn checked(rt: &Runtime) -> (Value, HashMap<String, Probe>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (doc, roles) = rt.review_team_mode().unwrap();
        if !rt.0.shared.lock().unwrap().as_ref().unwrap().busy {
            return (
                doc,
                roles
                    .into_iter()
                    .map(|t| (t.ownership.clone(), Probe::Live(receipt(&t))))
                    .collect(),
            );
        }
        assert!(Instant::now() < deadline);
        std::thread::yield_now();
    }
}

fn never() -> Result<(), String> {
    panic!("unexpected terminal operation")
}

#[test]
fn pause_survives_reopen_and_partial_restore_never_relaunches_or_replays() {
    let dir = TempDir::new().unwrap();
    let scope = setup(dir.path());
    let id = scope["id"].as_str().unwrap().to_owned();
    {
        let mut s = open(dir.path());
        let snapshot = s.request(&scope).unwrap();
        s.request(
            &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":scope["project"],
            "body":"delayed note","expected_crew":snapshot["team"]["crew"],"recipients":["前端"]}),
        )
        .unwrap();
        s.db.execute(
            "UPDATE messages SET due=9999999999 WHERE state='pending'",
            [],
        )
        .unwrap();
    }
    let rt = Runtime::start_teams(dir.path().into(), Roles::default()).unwrap();
    let (initial, live) = checked(&rt);
    assert_eq!(initial["enabled"], true);
    assert_eq!(initial["teams"][0]["id"], id);
    let roles = &initial["teams"][0]["roles"];
    assert!(!initial.to_string().contains("args"));
    // Reading and cancelling is side-effect free. Mutating via JSON fails.
    assert_eq!(rt.review_team_mode().unwrap().0, initial);
    assert!(
        rt.request(json!({"op":"team_mode_apply","expected":initial,"action":"keep"}))
            .is_err()
    );
    let mut stale = initial.clone();
    stale["teams"][0]["roles"][0]["owner"] = json!("other");
    assert!(
        rt.switch_team_mode("keep", &stale, &[], &live, never)
            .is_err()
    );
    let paused = rt
        .switch_team_mode("keep", &initial, &[], &live, never)
        .unwrap();
    assert_eq!(paused["enabled"], false);
    assert_eq!(rt.team_mode_flags().unwrap(), paused);
    assert!(rt.suspended_workspace("s1").unwrap());
    assert_eq!(rt.workspace_teams("s1").unwrap()[0]["id"], id);
    assert_eq!(rt.workspace_teams("other").unwrap(), json!([]));
    assert!(rt.suspended_team(&id).unwrap());
    assert!(rt.request(scope.clone()).is_err());
    assert!(rt.team_overview(&scope).is_err());
    assert!(
        rt.request(json!({"op":"team_create","space":"s1"}))
            .is_err()
    );
    let teams = json!({"op":"teams","space":"s1","roles":true});
    assert_eq!(rt.request(teams.clone()).unwrap()["disabled"], true);
    assert!(
        rt.switch_team_mode("exit", &initial, &[], &live, never)
            .is_err()
    );
    rt.shutdown();
    let rt = Runtime::start_teams(dir.path().into(), Roles::default()).unwrap();
    assert_eq!(rt.team_mode_flags().unwrap(), paused);
    let (review, live) = checked(&rt);
    let enabled = rt
        .switch_team_mode("enable", &review, &[], &live, never)
        .unwrap();
    assert_eq!(enabled["enabled"], true);
    assert_eq!(enabled["suspended"], true);
    assert_eq!(rt.request(teams.clone()).unwrap()["teams"], json!([]));
    assert!(rt.request(scope.clone()).is_err());
    assert!(rt.team_overview(&scope).is_err());
    let (review, mut live) = checked(&rt);
    let selected = std::slice::from_ref(&id);
    assert!(
        rt.switch_team_mode("restore", &review, &["wrong-id".into()], &live, never)
            .is_err()
    );
    let owner = roles[0]["owner"].as_str().unwrap();
    let valid = live.remove(owner).unwrap();
    assert!(
        rt.switch_team_mode("restore", &review, selected, &live, never)
            .is_err()
    );
    live.insert(
        owner.into(),
        Probe::Live(Receipt {
            terminal: "t999".into(),
            session: String::new(),
            status: "idle".into(),
        }),
    );
    assert!(
        rt.switch_team_mode("restore", &review, selected, &live, never)
            .is_err()
    );
    live.insert(owner.into(), valid);
    let restored = rt
        .switch_team_mode("restore", &review, selected, &live, never)
        .unwrap();
    assert_eq!(restored["suspended"], false);
    assert_eq!(rt.team_overview(&scope).unwrap()["team"]["id"], id);
    let snapshot = rt.request(scope).unwrap();
    assert!(
        snapshot["feed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["body"] == "delayed note" && m["state"] == "failed")
    );
    for i in 0..2 {
        for key in ["member", "owner", "terminal", "session"] {
            assert_eq!(snapshot["conversations"][i][key], roles[i][key]);
        }
    }
    assert_eq!(rt.request(teams).unwrap()["teams"][0]["id"], id);
    assert!(
        rt.switch_team_mode("restore", &review, selected, &live, never)
            .is_err()
    );
    rt.shutdown();
}

#[test]
fn exit_requires_entire_roster_and_durable_intent_rejects_stale_replay() {
    let dir = TempDir::new().unwrap();
    let scope = setup(dir.path());
    let rt = Runtime::start_teams(dir.path().into(), Roles::default()).unwrap();
    let (review, live) = checked(&rt);
    let id = scope["id"].as_str().unwrap();
    assert!(
        rt.switch_team_mode("exit", &review, &[], &HashMap::new(), never)
            .is_err()
    );
    let failed = rt.switch_team_mode("exit", &review, &[], &live, || {
        assert!(rt.request(scope.clone()).is_err());
        assert!(
            rt.switch_team_mode("keep", &review, &[], &live, never)
                .is_err()
        );
        Err("unconfirmed".into())
    });
    assert!(failed.is_err());
    assert!(
        rt.switch_team_mode("exit", &review, &[], &live, never)
            .is_err()
    );
    assert_eq!(rt.team_mode_flags().unwrap()["enabled"], true);
    rt.shutdown();
    let rt = Runtime::start_teams(dir.path().into(), Roles::default()).unwrap();
    let (active, live) = checked(&rt);
    let mut count = 0;
    rt.switch_team_mode("exit", &active, &[], &live, || {
        count += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 1);
    let (paused, live) = checked(&rt);
    assert!(live.is_empty());
    assert_eq!(paused["enabled"], false);
    assert_eq!(paused["teams"][0]["roles"][0]["closed"], true);
    rt.switch_team_mode("restore", &paused, &[id.into()], &live, never)
        .unwrap();
    let data = rt.request(scope).unwrap();
    for i in 0..2 {
        assert_eq!(
            data["conversations"][i]["owner"],
            review["teams"][0]["roles"][i]["owner"]
        );
        assert_eq!(
            data["conversations"][i]["session"],
            review["teams"][0]["roles"][i]["session"]
        );
        assert_eq!(data["conversations"][i]["status"], "offline");
    }
    rt.shutdown();
}

#[test]
fn migration_v2_keeps_preferences_and_has_a_recoverable_old_backup() {
    let dir = TempDir::new().unwrap();
    let root = dir.path().join("mission");
    std::fs::create_dir_all(&root).unwrap();
    let db = rusqlite::Connection::open(root.join("missions.sqlite3")).unwrap();
    db.execute_batch(include_str!("schema-v1.sql")).unwrap();
    db.execute_batch(include_str!("schema-v2.sql")).unwrap();
    db.execute(
        "INSERT INTO workspace_permissions VALUES ('a','p',X'01','inherit','r')",
        [],
    )
    .unwrap();
    drop(db);
    let s = Store::open(dir.path()).unwrap();
    let path = std::fs::read_dir(root.join("backups"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let old = rusqlite::Connection::open(path).unwrap();
    for (db, version) in [(&old, 2), (&s.db, 3)] {
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            version
        );
        assert_eq!(
            db.query_row(
                "SELECT revision FROM workspace_permissions WHERE space='a'",
                [],
                |r| r.get::<_, String>(0)
            )
            .unwrap(),
            "r"
        );
    }
    assert!(crate::team_mode::enabled(&s.db).unwrap());
    assert!(crate::team_mode::enabled(&old).is_err());
}

#[test]
fn switch_does_not_race_an_inflight_delivery() {
    use std::sync::mpsc::{self, Receiver, Sender};
    struct Block(Sender<()>, Receiver<()>);
    impl Transport for Block {
        fn probe(&mut self, t: &Target) -> Result<Probe, String> {
            Ok(Probe::Live(receipt(t)))
        }
        fn deliver(&mut self, t: &Target, _: &str) -> Result<Receipt, crate::DeliveryError> {
            self.0.send(()).unwrap();
            self.1.recv_timeout(Duration::from_secs(5)).unwrap();
            Ok(receipt(t))
        }
        fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
            panic!("must not reconnect")
        }
    }
    let dir = TempDir::new().unwrap();
    let scope = setup(dir.path());
    let (started, ready) = mpsc::channel();
    let (resume, hold) = mpsc::channel();
    let rt = Runtime::start_teams(dir.path().into(), Block(started, hold)).unwrap();
    let snapshot = rt.request(scope.clone()).unwrap();
    rt.request(
        json!({"op":"team_chat","id":scope["id"],"space":"s1","project":scope["project"],
        "body":"in progress","expected_crew":snapshot["team"]["crew"],"recipients":["前端"]}),
    )
    .unwrap();
    ready.recv_timeout(Duration::from_secs(5)).unwrap();
    let review = rt.review_team_mode().unwrap().0;
    let result = rt.switch_team_mode("keep", &review, &[], &HashMap::new(), never);
    resume.send(()).unwrap();
    assert!(
        result
            .unwrap_err()
            .contains("Session operation in progress")
    );
    assert_eq!(rt.team_mode_flags().unwrap()["enabled"], true);
    rt.shutdown();
}
