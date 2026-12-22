use super::*;

fn review(s: &mut Store, scope: &Value, native: bool) -> Value {
    let snap = s.request(scope).unwrap();
    let mut req = scope.clone();
    req["op"] = json!("team_chat");
    req["operation_id"] = json!(crate::model::id());
    req["expected_crew"] = snap["team"]["crew"].clone();
    req["recipients"] = json!(["前端", "后端"]);
    req["reviewed_routes"] = Value::Array(
        ["前端", "后端"]
            .iter()
            .map(|member| {
                let r = snap["conversations"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["member"] == *member)
                    .unwrap();
                json!({"member":member,"owner":r["owner"],"terminal":r["terminal"]})
            })
            .collect(),
    );
    req["confirmed"] = json!(true);
    if native {
        req["native_command"] = json!("/compact");
    }
    req
}

#[test]
fn native_commands_require_a_confirmed_exact_roster_and_are_never_wrapped_or_replayed() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let req = review(&mut s, &scope, true);
    for patch in [
        json!({"native_command":"/compact\n/exit"}),
        json!({"native_command":"/quit"}),
        json!({"body":"ordinary"}),
        json!({"attachments":["/tmp"]}),
        json!({"confirmed":false}),
        json!({"recipients":["*","后端"]}),
        json!({"recipients":["前端","前端"]}),
        json!({"operation_id":""}),
    ] {
        let mut invalid = req.clone();
        invalid
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(s.request(&invalid).is_err());
    }
    for key in ["owner", "member", "terminal"] {
        let mut invalid = req.clone();
        invalid["reviewed_routes"][1][key] = json!("obsolete");
        assert!(s.request(&invalid).is_err());
    }
    s.request(&req).unwrap();
    s.request(&req).unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(
        f.sent,
        vec![
            ("前端".into(), "/compact".into()),
            ("后端".into(), "/compact".into())
        ]
    );
    let mut next = review(&mut s, &scope, true);
    next["native_command"] = json!("/status");
    s.request(&next).unwrap();
    f.lose_receipt = true;
    run(&mut s, &mut f);
    drop(s);
    let mut s = open(dir.path());
    let snap = s.request(&scope).unwrap();
    for state in ["uncertain", "cancelled"] {
        assert!(
            snap["feed"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["kind"] == "native" && m["state"] == state)
        );
    }
    s.request(&next).unwrap();
    assert_eq!(f.sent.len(), 3);
}

#[test]
fn a_busy_live_probe_rejects_the_command_and_chat_content_is_never_a_command() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let req = review(&mut s, &scope, true);
    s.request(&req).unwrap();
    f.observed = Some("working");
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert!(f.sent.is_empty());
    let mut plain = review(&mut s, &scope, false);
    plain["body"] = json!("/compact");
    f.observed = None;
    s.request(&plain).unwrap();
    run(&mut s, &mut f);
    assert!(f.sent[0].1.contains("From @user:") || f.sent[0].1.contains("Team message (JSON)"));
}

#[test]
fn attachments_use_literal_selected_paths_and_explicit_recipients_only() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let p = dir.path().join("方案 @后端.txt");
    std::fs::write(&p, "never embed contents").unwrap();
    let mut req = review(&mut s, &scope, false);
    req["recipients"] = json!(["前端"]);
    req["reviewed_routes"].as_array_mut().unwrap().truncate(1);
    for paths in [
        json!([]),
        json!([dir.path()]),
        json!(["relative"]),
        json!([p, p]),
        json!(["/tmp/file\n/exit"]),
    ] {
        req["attachments"] = paths;
        assert!(s.request(&req).is_err());
    }
    req["attachments"] = json!([p]);
    let mut broadcast = req.clone();
    broadcast["recipients"] = json!(["*"]);
    assert!(s.request(&broadcast).is_err());
    s.request(&req).unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 1);
    assert_eq!(f.sent[0].0, "前端");
    assert!(f.sent[0].1.contains("方案 @后端.txt"));
    assert!(!f.sent[0].1.contains("never embed"));
}
