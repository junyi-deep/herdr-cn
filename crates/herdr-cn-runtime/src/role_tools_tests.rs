use super::*;
use crate::role_tool;

fn list(f: &Fixture, args: Value) -> anyhow::Result<Value> {
    role_tool(
        &f.spool(),
        f.scope["id"].as_str().unwrap(),
        &f.owner,
        MEMBER,
        "list_roles",
        args,
        LIMIT,
    )
}

fn second(f: &Fixture) -> Value {
    let data = f.rt.request(f.scope.clone()).unwrap();
    f.rt.request(
        json!({"op":"team_add","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":data["team"]["crew"],"member":{"id":"qa","display_name":"小文",
        "role":"审阅","agent":"claude","duty":"internal duty","prompt":"核对改动",
        "cwd":f.home.path(),"args":["--model","private-model"]}}),
    )
    .unwrap();
    f.wait(|s| s["conversations"][1]["status"] == "idle")
}

#[test]
fn list_roles_requires_the_live_origin_and_never_returns_launch_or_session_details() {
    let f = Fixture::new();
    let initial = second(&f);
    let team = f.scope["id"].as_str().unwrap();
    let data = list(&f, json!({})).unwrap();
    assert_eq!(data["roles"].as_array().unwrap().len(), 2);
    for s in [
        &f.owner,
        SESSION,
        team,
        &f.home.path().to_string_lossy(),
        "internal duty",
        "private-model",
        initial["conversations"][1]["owner"].as_str().unwrap(),
    ] {
        assert!(!data.to_string().contains(s));
    }
    let role = &data["roles"][1];
    assert_eq!(role["member"], "qa");
    assert_eq!(role["display_name"], "小文");
    assert_eq!(role["role"], "审阅");
    assert_eq!(role["prompt"], "核对改动");
    assert_eq!(role["status"], "idle");
    assert_eq!(role["agent"], "claude");
    assert!(role["revision"].is_string());
    assert_eq!(role.as_object().unwrap().len(), 7);
    assert_eq!(
        list(&f, json!({"member":"qa"})).unwrap(),
        json!({"roles":[role]})
    );
    for forged in [
        json!({"team":f.other}),
        json!({"owner":f.owner}),
        json!({"member":"missing"}),
        json!(null),
    ] {
        assert!(list(&f, forged).is_err());
    }
    for (team, owner, member) in [
        (f.other.as_str(), f.owner.as_str(), MEMBER),
        (team, "other", MEMBER),
        (team, &f.owner, "qa"),
    ] {
        assert!(
            role_tool(
                &f.spool(),
                team,
                owner,
                member,
                "list_roles",
                json!({}),
                LIMIT
            )
            .is_err()
        );
    }
}

#[test]
fn stale_or_unprivileged_callers_cannot_read_the_roster() {
    let mut f = Fixture::new();
    let initial = f.rt.request(f.scope.clone()).unwrap();
    f.rt.request_with_probe(
        json!({"op":"team_edit","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":initial["team"]["crew"],"member":MEMBER,"owner":f.owner,
        "permission":"inherit","expected_status":"idle","confirm_replace":true}),
        |_| Ok(Probe::Live(receipt("idle"))),
    )
    .unwrap();
    let changed = f.wait(|s| s["conversations"][0]["status"] == "idle");
    assert!(list(&f, json!({})).is_err());
    f.owner = changed["conversations"][0]["owner"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(list(&f, json!({})).is_err());
}

fn update(f: &Fixture, args: Value) -> anyhow::Result<Value> {
    role_tool(
        &f.spool(),
        f.scope["id"].as_str().unwrap(),
        &f.owner,
        MEMBER,
        "update_role",
        args,
        LIMIT,
    )
}

#[test]
fn edits_the_selected_role_immediately_and_keeps_all_session_bindings() {
    let mut f = Fixture::new();
    let initial = second(&f);
    let qa = list(&f, json!({"member":"qa"})).unwrap()["roles"][0].clone();
    let args = json!({"member":"qa","revision":qa["revision"],"display_name":"  小吴 ","prompt":"检查测试\n不要提交。"});
    let result = update(&f, args.clone()).unwrap();
    assert_eq!(result["updated"], true);
    assert_eq!(result["role"]["display_name"], "小吴");
    assert_eq!(result["role"]["prompt"], args["prompt"]);
    assert_eq!(result["role"]["role"], qa["role"]);
    assert_ne!(result["role"]["revision"], qa["revision"]);
    assert!(update(&f, args).is_err());
    let after = f.rt.request(f.scope.clone()).unwrap();
    assert_eq!(initial["conversations"], after["conversations"]);
    assert_eq!(after["interactions"], json!([]));
    assert_eq!(
        after["feed"].as_array().unwrap().len(),
        initial["feed"].as_array().unwrap().len() + 1
    );
    let mut expected = initial["team"].clone();
    expected["crew"]["members"][1]["display_name"] = json!("小吴");
    expected["crew"]["members"][1]["prompt"] = result["role"]["prompt"].clone();
    assert_eq!(expected, after["team"]);
    assert_eq!(after["feed"][0]["kind"], "event");
    let entry = after["feed"][0]["body"].as_str().unwrap();
    assert!(
        entry.contains(MEMBER)
            && entry.contains("@qa")
            && entry.contains("prompt")
            && !entry.contains("检查测试")
    );
    f.restart(false);
    assert_eq!(f.rt.request(f.scope.clone()).unwrap()["team"], expected);
}

#[test]
fn only_one_concurrent_writer_can_use_the_same_revision() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let args = json!({"member":MEMBER,"revision":profile["revision"],"role":"产品"});
    let spool = f.spool();
    let team = f.scope["id"].as_str().unwrap().to_owned();
    let owner = f.owner.clone();
    let first = args.clone();
    let caller = thread::spawn(move || {
        role_tool(&spool, &team, &owner, MEMBER, "update_role", first, LIMIT)
    });
    let mut second = args.clone();
    second["role"] = json!("设计");
    let a = update(&f, second);
    let b = caller.join().unwrap();
    assert_ne!(a.is_ok(), b.is_ok());
    let updated = a.or(b).unwrap();
    assert_eq!(list(&f, json!({})).unwrap()["roles"][0], updated["role"]);
    assert!(update(&f, args).is_err());
}

#[test]
fn expired_requests_and_pending_native_permissions_do_not_write_or_decide_the_hook() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"role":"产品"});
    assert!(
        role_tool(
            &f.spool(),
            f.scope["id"].as_str().unwrap(),
            &f.owner,
            MEMBER,
            "update_role",
            patch.clone(),
            Duration::from_millis(100)
        )
        .is_err()
    );
    let hook = f.live(approval(), LIMIT);
    let mut deny = f.request(true);
    assert!(update(&f, patch.clone()).is_err());
    assert_eq!(list(&f, json!({})).unwrap()["roles"][0], profile);
    deny["decision"] = json!("deny");
    f.rt.request(deny).unwrap();
    assert_eq!(hook.join().unwrap().unwrap()["decision"], "deny");
    assert!(update(&f, patch).is_ok());
}

#[test]
fn forged_or_invalid_arguments_are_rejected_without_writes() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"role":"产品"});
    for (key, value) in [
        ("role", json!("  ")),
        ("role", json!(profile["role"])),
        ("prompt", json!("\u{202e}")),
        ("display_name", json!(true)),
        ("display_name", json!("   ")),
        ("display_name", json!("长".repeat(65))),
        ("prompt", json!("z".repeat(8193))),
        ("member", json!("not-here")),
        ("revision", Value::Null),
        ("agent", json!("claude")),
        ("team", json!(f.other)),
        ("owner", json!(f.owner)),
        ("permission", json!("full")),
        ("args", json!(["--model", "foo"])),
        ("decision", json!("allow")),
        ("cwd", json!("/tmp")),
    ] {
        let mut forged = patch.clone();
        forged[key] = value;
        let err = update(&f, forged).unwrap_err().to_string();
        assert!(err.contains("revision"), "{key}: {err}");
    }
    assert_eq!(list(&f, json!({})).unwrap()["roles"][0], profile);
    assert_eq!(
        f.rt.request(f.scope.clone()).unwrap()["interactions"],
        json!([])
    );
}

#[test]
fn a_manual_edit_invalidates_the_previous_revision_for_the_same_target() {
    let f = Fixture::new();
    let initial = second(&f);
    let profile = list(&f, json!({"member":"qa"})).unwrap()["roles"][0].clone();
    let patch = json!({"member":"qa","revision":profile["revision"],"role":"产品"});
    f.rt.request(json!({"op":"team_edit","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":initial["team"]["crew"],"member":"qa","owner":initial["conversations"][1]["owner"],
        "prompt":"人工修改"})).unwrap();
    assert!(update(&f, patch).is_err());
    let after = list(&f, json!({"member":"qa"})).unwrap();
    assert_eq!(after["roles"][0]["role"], "审阅");
    assert_eq!(after["roles"][0]["prompt"], "人工修改");
}

#[test]
fn paused_and_unrestored_teams_revoke_reads_and_modifications() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"prompt":"new"});
    for action in ["keep", "enable"] {
        let (expected, _) = f.rt.review_team_mode().unwrap();
        f.rt.switch_team_mode(action, &expected, &[], &Default::default(), || {
            panic!("preserve sessions")
        })
        .unwrap();
        assert!(list(&f, json!({})).is_err());
        assert!(update(&f, patch.clone()).is_err());
    }
}

#[test]
fn clearing_a_prompt_preserves_untouched_names_and_supports_large_team_profiles() {
    let f = Fixture::new();
    let data = f.rt.request(f.scope.clone()).unwrap();
    let large = "审".repeat(25000);
    f.rt.request(
        json!({"op":"team_add","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":data["team"]["crew"],"member":{"id":"qa","display_name":" 小文 ",
        "role":"审阅","agent":"claude","prompt":large}}),
    )
    .unwrap();
    f.wait(|s| s["conversations"][1]["status"] == "idle");
    let qa = list(&f, json!({})).unwrap()["roles"][1].clone();
    assert_eq!(qa["prompt"], large);
    let changed = update(
        &f,
        json!({"member":"qa","revision":qa["revision"],"prompt":""}),
    )
    .unwrap();
    assert_eq!(changed["role"]["prompt"], "");
    assert_eq!(changed["role"]["display_name"], " 小文 ");
}

#[test]
fn deleted_teams_cannot_be_reached_by_an_old_sidecar() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    f.rt.delete_releasing_roles(release_request(&f), |_, _| Ok(()))
        .unwrap();
    assert!(list(&f, json!({})).is_err());
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"prompt":"new"});
    assert!(update(&f, patch).is_err());
}
