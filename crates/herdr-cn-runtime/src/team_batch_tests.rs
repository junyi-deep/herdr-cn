//! The host owns the selection, confirmation and per-role result list. Each
//! role uses a separate durable intent to survive a partial batch or restart.
use super::*;
use crate::{Runtime, permission_restart::Phase};
use std::time::{Duration, Instant};

fn preset(root: &Path) -> (Store, Value) {
    let mut s = open(root);
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    (s, scope)
}

fn start(root: &Path) -> Runtime {
    Runtime::start_teams(
        root.into(),
        Roles {
            observed: Some("working"),
            ..Roles::default()
        },
    )
    .unwrap()
}

fn role(snapshot: &Value, id: &str) -> Value {
    snapshot["conversations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["member"] == id)
        .unwrap()
        .clone()
}

fn wait_checked(rt: &Runtime, scope: &Value) -> Value {
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        let snap = rt.request(scope.clone()).unwrap();
        if snap["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "working" || r["status"] == "idle" || r["closed"] == true)
        {
            return snap;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn stop(scope: &Value, role: &Value) -> Value {
    json!({"op":"team_close","confirmed":true,"id":scope["id"],"project":scope["project"],
        "space":scope["space"],"operation_id":crate::model::id(),
        "owner":role["owner"],"member":role["member"],"expected_status":role["status"],
        "expected_session":role["session"],"expected_terminal":role["terminal"]})
}

fn online(scope: &Value, role: &Value) -> Value {
    json!({"op":"team_online","id":scope["id"],"project":scope["project"],"space":scope["space"],
        "member":role["member"],"owner":role["owner"],"expected_status":role["status"],
        "permission":role["permission"],"expected_session":role["session"],"operation_id":crate::model::id()})
}

fn never(_: &Target, _: &str) -> Result<(), String> {
    panic!("a stale or unconfirmed request must never reach the terminal")
}

#[test]
fn force_close_requires_exact_review_and_is_not_a_json_privilege() {
    let dir = TempDir::new().unwrap();
    let (_, scope) = preset(dir.path());
    let rt = start(dir.path());
    let snapshot = wait_checked(&rt, &scope);
    let req = stop(&scope, &role(&snapshot, "后端"));
    let mut forged = req.clone();
    forged["force"] = json!(true);
    assert!(rt.request(forged.clone()).is_err());
    assert!(rt.request_stop(forged, never).is_err());
    // This Codex fixture has not yet identified its saved thread.
    assert!(
        rt.request_force_close(stop(&scope, &role(&snapshot, "前端")), never)
            .is_err()
    );
    for (key, wrong) in [
        ("operation_id", json!("")),
        ("confirmed", json!(false)),
        ("op", json!("team_offline")),
        ("id", json!("wrong")),
        ("space", json!("other")),
        ("project", json!("wrong")),
        ("expected_terminal", json!("t1b")),
        ("expected_session", json!("")),
        ("expected_status", json!("idle")),
        ("member", json!("前端")),
        ("owner", role(&snapshot, "前端")["owner"].clone()),
    ] {
        let mut bad = req.clone();
        bad[key] = wrong;
        assert!(rt.request_force_close(bad, never).is_err(), "{key}");
    }
    assert_eq!(
        snapshot["conversations"],
        rt.request(scope).unwrap()["conversations"]
    );
    rt.shutdown();
}

#[test]
fn mixed_batch_stops_only_reviewed_roles_and_resumes_the_same_history_once() {
    let dir = TempDir::new().unwrap();
    let (mut s, scope) = preset(dir.path());
    let before = s.request(&scope).unwrap();
    s.request(
        &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":scope["project"],
        "body":"not sent","expected_crew":before["team"]["crew"],"recipients":["后端"]}),
    )
    .unwrap();
    s.db.execute(
        "UPDATE messages SET due=9999999999 WHERE state='pending'",
        [],
    )
    .unwrap();
    drop(s);
    let rt = start(dir.path());
    let snapshot = wait_checked(&rt, &scope);
    let original = role(&snapshot, "后端");
    let other = role(&snapshot, "前端");
    let req = stop(&scope, &original);
    let mut calls = 0;
    rt.request_force_close(req.clone(), |target, status| {
        calls += 1;
        assert_eq!(status, "working");
        assert_eq!(target.ownership, original["owner"]);
        assert_eq!(target.session, original["session"]);
        // The stop intent is already durable and the SQLite mutex is free.
        let current = rt.request(scope.clone())?;
        assert_eq!(role(&current, "后端")["status"], "closing");
        assert!(rt.request_force_close(req.clone(), never).is_err());
        assert!(rt.request(online(&scope, &role(&current, "后端"))).is_err());
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(
        rt.request_force_close(req.clone(), never).unwrap()["replayed"],
        true
    );
    rt.shutdown();

    let rt = start(dir.path());
    let snap = wait_checked(&rt, &scope);
    let off = role(&snap, "后端");
    assert_eq!(off["closed"], true);
    assert_eq!(off["session"], original["session"]);
    assert_eq!(role(&snap, "前端"), other);
    assert_eq!(snap["team"], before["team"]);
    assert!(
        snap["feed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["body"] == "not sent" && m["state"] == "cancelled")
    );
    assert!(rt.request(online(&scope, &other)).is_err());
    let resume = online(&scope, &off);
    let mut stale = resume.clone();
    stale["expected_session"] = json!("another thread");
    assert!(rt.request(stale).is_err());
    let mut unsafe_start = resume.clone();
    unsafe_start["confirm_new"] = json!(true);
    assert!(rt.request(unsafe_start).is_err());
    rt.request(resume.clone()).unwrap();
    assert_eq!(rt.request(resume).unwrap()["replayed"], true);
    assert!(rt.request(online(&scope, &off)).is_err());
    let restored = wait_checked(&rt, &scope);
    let new = role(&restored, "后端");
    assert_ne!(new["owner"], off["owner"]);
    assert_eq!(new["session"], original["session"]);
    assert_eq!(role(&restored, "前端"), other);
    assert_eq!(restored["team"], before["team"]);
    assert_eq!(
        rt.request_force_close(req, never).unwrap()["replayed"],
        true
    );
    rt.shutdown();
}

#[test]
fn force_close_failure_rechecks_the_original_route_and_never_repeats_the_kill() {
    let dir = TempDir::new().unwrap();
    let (_, scope) = preset(dir.path());
    let rt = start(dir.path());
    let before = wait_checked(&rt, &scope);
    let req = stop(&scope, &role(&before, "后端"));
    assert_eq!(
        rt.request_force_close(req.clone(), |_, _| Err("no receipt".into()))
            .unwrap_err(),
        "no receipt"
    );
    assert!(rt.request_force_close(req.clone(), never).is_err());
    rt.shutdown();
    let rt = start(dir.path());
    let after = wait_checked(&rt, &scope);
    assert_eq!(after["conversations"], before["conversations"]);
    assert!(rt.request_force_close(req, never).is_err());
    rt.request_force_close(stop(&scope, &role(&after, "后端")), |_, _| Ok(()))
        .unwrap();
    rt.shutdown();
}

#[test]
fn force_close_refuses_an_inflight_write_and_preserves_unknown_delivery_for_review() {
    let dir = TempDir::new().unwrap();
    let (mut s, scope) = preset(dir.path());
    let snap = s.request(&scope).unwrap();
    let old = role(&snap, "后端");
    let req = stop(&scope, &old);
    s.request(
        &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":scope["project"],
        "body":"uncertain delivery","expected_crew":snap["team"]["crew"],"recipients":["后端"]}),
    )
    .unwrap();
    let delivery = prepare(&mut s, true).unwrap().unwrap();
    assert!(s.request_phase(&req, Phase::ForceClose).is_err());
    let mut transport = Roles {
        lose_receipt: true,
        ..Roles::default()
    };
    delivery.run(&mut transport).commit(&mut s.db).unwrap();
    assert_eq!(transport.sent.len(), 1);
    assert_eq!(
        s.request_phase(&req, Phase::ForceClose).unwrap()["stopping"],
        "closing"
    );
    // Crash after recording an intent. Only a verified exit can make this role resumable.
    drop(s);
    let mut s = open(dir.path());
    assert!(s.request_phase(&req, Phase::ForceClose).is_err());
    transport.exited = true;
    run(&mut s, &mut transport);
    run(&mut s, &mut transport);
    let after = s.request(&scope).unwrap();
    let exited = role(&after, "后端");
    assert_eq!(exited["status"], "exited");
    let unknown = after["feed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["body"] == "uncertain delivery")
        .unwrap();
    assert_eq!(unknown["state"], "uncertain");
    assert!(s.request(&online(&scope, &exited)).is_err());
    let mut ack = scope.clone();
    ack["op"] = json!("team_ack");
    ack["message"] = unknown["id"].clone();
    s.request(&ack).unwrap();
    s.request(&online(&scope, &exited)).unwrap();
    run(&mut s, &mut transport);
    assert_eq!(transport.sent.len(), 1);
}

#[test]
fn force_close_never_replays_written_messages_or_reopens_old_questions() {
    let dir = TempDir::new().unwrap();
    let (mut s, scope) = preset(dir.path());
    let snap = s.request(&scope).unwrap();
    let owner = role(&snap, "后端");
    for state in ["written", "received", "uncertain", "pending", "open"] {
        let incoming = state == "open";
        crate::store::post(
            &s.db,
            crate::store::Post {
                mission: scope["id"].as_str().unwrap(),
                task: crate::store::TEAM_NOTE,
                owner: owner["owner"].as_str().unwrap(),
                kind: if incoming { "team_question" } else { "message" },
                sender: if incoming { "后端" } else { "user" },
                recipient: if incoming { "user" } else { "后端" },
                body: if incoming {
                    r#"[{"question":"Proceed?"}]"#
                } else {
                    state
                },
                reply: "",
                state,
            },
        )
        .unwrap();
    }
    s.request_phase(&stop(&scope, &owner), Phase::ForceClose)
        .unwrap();
    let after = s.request(&scope).unwrap();
    assert_eq!(after["interactions"], json!([]));
    for msg in after["feed"].as_array().unwrap() {
        match msg["body"].as_str().unwrap() {
            "written" | "received" | "uncertain" => assert_eq!(msg["state"], "uncertain"),
            "pending" | "Proceed?" => assert_eq!(msg["state"], "cancelled"),
            _ => {}
        }
    }
}
