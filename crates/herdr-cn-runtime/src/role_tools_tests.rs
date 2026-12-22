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

fn propose(f: &Fixture, args: Value, timeout: Duration) -> JoinHandle<anyhow::Result<Value>> {
    let spool = f.spool();
    let team = f.scope["id"].as_str().unwrap().to_owned();
    let owner = f.owner.clone();
    thread::spawn(move || role_tool(&spool, &team, &owner, MEMBER, "update_role", args, timeout))
}

fn decision(f: &Fixture, allow: bool) -> Value {
    let mut req = f.request(true);
    req["kind"] = json!("role_update");
    req["decision"] = json!(if allow { "allow" } else { "deny" });
    req["operation_id"] = json!(crate::model::id());
    req
}

#[test]
fn only_the_reviewed_patch_can_change_the_role_and_no_session_is_replaced() {
    let mut f = Fixture::new();
    let initial = second(&f);
    let qa = list(&f, json!({"member":"qa"})).unwrap()["roles"][0].clone();
    let args = json!({"member":"qa","revision":qa["revision"],"display_name":"  小吴 ","prompt":"检查测试\n不要提交。"});
    let task = propose(&f, args.clone(), LIMIT);
    let approval = decision(&f, true);
    let waiting = f.rt.request(f.scope.clone()).unwrap();
    let card = &waiting["interactions"][0];
    assert_eq!(card["kind"], "role_update");
    assert_eq!(card["member"], MEMBER);
    assert_eq!(card["target"], "qa");
    assert_eq!(
        card["before"],
        json!({"display_name":"小文","prompt":"核对改动"})
    );
    assert_eq!(
        card["after"],
        json!({"display_name":"小吴","prompt":args["prompt"]})
    );
    assert_eq!(waiting["conversations"][0]["status"], "waiting_permission");
    assert_eq!(waiting["team"], initial["team"]);
    for (key, value) in [
        ("kind", json!("approval")),
        ("decision", json!("always")),
        ("owner", initial["conversations"][1]["owner"].clone()),
        ("member", json!("qa")),
        ("id", json!(f.other)),
        ("after", json!({"permission":"full"})),
        ("target", json!(MEMBER)),
    ] {
        let mut fake = approval.clone();
        fake[key] = value;
        assert!(f.rt.request(fake).is_err());
    }
    let mut no_kind = approval.clone();
    no_kind.as_object_mut().unwrap().remove("kind");
    assert!(f.rt.request(no_kind).is_err());
    assert!(propose(&f, args.clone(), LIMIT).join().unwrap().is_err());
    f.rt.request(approval.clone()).unwrap();
    let result = task.join().unwrap().unwrap();
    assert_eq!(result["updated"], true);
    assert_eq!(result["role"]["display_name"], "小吴");
    assert_eq!(result["role"]["prompt"], args["prompt"]);
    assert_eq!(result["role"]["role"], qa["role"]);
    assert_ne!(result["role"]["revision"], qa["revision"]);
    assert!(f.rt.request(approval).is_err());
    assert!(propose(&f, args, LIMIT).join().unwrap().is_err());
    let after = f.rt.request(f.scope.clone()).unwrap();
    assert_eq!(initial["conversations"], after["conversations"]);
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
fn denial_and_timeout_discard_changes_and_never_replay_a_decision() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"role":"产品"});
    let task = propose(&f, patch.clone(), LIMIT);
    let mut old = decision(&f, false);
    f.rt.request(old.clone()).unwrap();
    assert!(
        task.join()
            .unwrap()
            .unwrap_err()
            .to_string()
            .contains("declined")
    );
    old["decision"] = json!("allow");
    let expired = propose(&f, patch.clone(), Duration::from_millis(1100));
    let late = decision(&f, true);
    assert!(expired.join().unwrap().is_err());
    assert_eq!(list(&f, json!({})).unwrap()["roles"][0], profile);
    let task = propose(&f, patch, LIMIT);
    let current = decision(&f, true);
    assert!(f.rt.request(old).is_err());
    assert!(f.rt.request(late).is_err());
    f.rt.request(current).unwrap();
    assert_eq!(task.join().unwrap().unwrap()["role"]["role"], "产品");
}

#[test]
fn forged_or_invalid_arguments_never_reach_the_approval_panel() {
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
        let err = propose(&f, forged, LIMIT)
            .join()
            .unwrap()
            .unwrap_err()
            .to_string();
        assert!(err.contains("revision"), "{key}: {err}");
    }
    assert_eq!(list(&f, json!({})).unwrap()["roles"][0], profile);
    assert_eq!(
        f.rt.request(f.scope.clone()).unwrap()["interactions"],
        json!([])
    );
}

#[test]
fn a_manual_edit_invalidates_a_pending_proposal_for_the_same_target() {
    let f = Fixture::new();
    let initial = second(&f);
    let profile = list(&f, json!({"member":"qa"})).unwrap()["roles"][0].clone();
    let task = propose(
        &f,
        json!({"member":"qa","revision":profile["revision"],"role":"产品"}),
        LIMIT,
    );
    let approve = decision(&f, true);
    f.rt.request(json!({"op":"team_edit","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":initial["team"]["crew"],"member":"qa","owner":initial["conversations"][1]["owner"],
        "prompt":"人工修改"})).unwrap();
    assert!(f.rt.request(approve).is_err());
    assert!(task.join().unwrap().is_err());
    let after = list(&f, json!({"member":"qa"})).unwrap();
    assert_eq!(after["roles"][0]["role"], "审阅");
    assert_eq!(after["roles"][0]["prompt"], "人工修改");
}

#[test]
fn paused_and_unrestored_teams_revoke_reads_and_pending_modifications() {
    let f = Fixture::new();
    let profile = list(&f, json!({})).unwrap()["roles"][0].clone();
    let patch = json!({"member":MEMBER,"revision":profile["revision"],"prompt":"new"});
    let task = propose(&f, patch.clone(), LIMIT);
    let approve = decision(&f, true);
    for action in ["keep", "enable"] {
        let (expected, _) = f.rt.review_team_mode().unwrap();
        f.rt.switch_team_mode(action, &expected, &[], &Default::default(), || {
            panic!("preserve sessions")
        })
        .unwrap();
        assert!(list(&f, json!({})).is_err());
        assert!(f.rt.request(approve.clone()).is_err());
        assert!(propose(&f, patch.clone(), LIMIT).join().unwrap().is_err());
    }
    assert!(task.join().unwrap().is_err());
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
    let task = propose(
        &f,
        json!({"member":"qa","revision":qa["revision"],"prompt":""}),
        LIMIT,
    );
    f.rt.request(decision(&f, true)).unwrap();
    let changed = task.join().unwrap().unwrap();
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
    assert!(propose(&f, patch, LIMIT).join().unwrap().is_err());
}
