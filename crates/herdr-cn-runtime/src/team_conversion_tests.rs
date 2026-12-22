use super::*;

fn conversion(f: &Fixture) -> Value {
    let mut req = release_request(f);
    let team = workspace_review(&f.rt, "s")
        .into_iter()
        .find(|v| v["id"] == f.scope["id"])
        .unwrap();
    req["release"]["roles"] = team["roles"].clone();
    let list =
        f.rt.request(json!({"op":"teams","space":"s","roles":true,"delete_review":f.scope["id"]}))
            .unwrap();
    let selected = list["teams"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == f.scope["id"])
        .unwrap();
    req["release"]["tool_owners"] = selected["tool_owners"].clone();
    req["release"]["convert"] = json!(true);
    req["release"]["tools_only"] = json!(true);
    req
}

fn add(f: &Fixture, permission: &str) {
    let s = f.rt.request(f.scope.clone()).unwrap();
    f.rt.request(
        json!({"op":"team_add","space":"s","project":f.home.path(),"id":f.scope["id"],
        "expected_crew":s["team"]["crew"],"permission":permission,
        "member":{"id":"other","agent":"claude","role":"Dev"}}),
    )
    .unwrap();
    f.wait(|s| s["conversations"][1]["status"] == "idle");
}

fn never(_: &Target, _: &str) -> Result<(), String> {
    panic!("no stop authorized")
}
fn never_resume(_: (), _: &[Target]) -> Result<Vec<String>, String> {
    panic!("no resume authorized")
}

#[test]
fn preflight_includes_last_member_before_any_stop_and_cannot_fall_back_to_delete() {
    let f = Fixture::new();
    add(&f, "collaboration");
    let req = conversion(&f);
    assert!(f.rt.request(req.clone()).is_err());
    assert!(f.rt.delete_releasing_roles(req.clone(), never).is_err());
    let mut forged = req.clone();
    forged["release"]["roles"][1]["owner"] = json!("changed");
    assert!(
        f.rt.delete_converting_roles(forged, |_, _| panic!("stale review"), never, never_resume)
            .is_err()
    );
    let before = f.rt.request(f.scope.clone()).unwrap();
    let err =
        f.rt.delete_converting_roles(
            req.clone(),
            |tools, inherited| {
                assert_eq!(tools.len(), 2);
                assert!(inherited.is_empty());
                assert_eq!(tools[1].0.member.id, "other");
                Err("[CN_HISTORY] native history missing".to_string())
            },
            never,
            never_resume,
        )
        .unwrap_err();
    assert!(err.starts_with("[CN_HISTORY]"));
    assert_eq!(before, f.rt.request(f.scope.clone()).unwrap());
    let err =
        f.rt.delete_converting_roles(
            req,
            |_, _| Err("cancelled".to_string()),
            never,
            never_resume,
        )
        .unwrap_err();
    assert!(err.starts_with("[CN_PREFLIGHT]"));
    assert_eq!(before, f.rt.request(f.scope.clone()).unwrap());
}

#[test]
fn preserves_inherited_and_blocks_concurrent_delete_until_original_session_is_verified() {
    let f = Fixture::new();
    add(&f, "inherit");
    let req = conversion(&f);
    let mut direct = req.clone();
    direct.as_object_mut().unwrap().remove("release");
    let result =
        f.rt.delete_converting_roles(
            req.clone(),
            |tools, inherited| {
                assert_eq!(inherited.len(), 1);
                assert_eq!(inherited[0].terminal, "t2");
                assert_eq!(tools.len(), 1);
                assert_eq!(tools[0].0.session, SESSION);
                Ok(tools[0].0.session.clone())
            },
            |t, status| {
                assert_eq!(status, "idle");
                assert_eq!(t.terminal, "t1b");
                assert_eq!(t.ownership, f.owner);
                Ok(())
            },
            |session, inherited| {
                assert_eq!(session, SESSION);
                assert_eq!(inherited[0].terminal, "t2");
                assert!(f.rt.reserved_sessions("codex").unwrap().contains(SESSION));
                assert!(f.rt.request(direct.clone()).is_err());
                let snapshot = f.rt.request(f.scope.clone()).unwrap();
                assert_eq!(snapshot["conversations"][0]["status"], "closing");
                assert_eq!(snapshot["conversations"][1]["status"], "idle");
                Ok(vec!["t3".into()])
            },
        )
        .unwrap();
    assert_eq!(
        result,
        json!({"id":f.scope["id"],"converted":[{"member":MEMBER,"terminal":"t3"}]})
    );
    assert_eq!(f.rt.request(direct).unwrap(), json!({"id":f.scope["id"]}));
    assert!(
        f.rt.delete_converting_roles(req, |_, _| panic!("no replay"), never, never_resume)
            .is_err()
    );
    assert_eq!(workspace_review(&f.rt, "s")[0]["id"], f.other);
}

#[test]
fn lost_resume_or_reused_address_retains_team_history_and_never_replays() {
    for result in [
        Err("unknown".to_owned()),
        Ok(vec!["t1b".into()]),
        Ok(vec![]),
    ] {
        let f = Fixture::new();
        let req = conversion(&f);
        let err =
            f.rt.delete_converting_roles(req.clone(), |_, _| Ok(()), |_, _| Ok(()), |_, _| result)
                .unwrap_err();
        assert!(err.starts_with("[CN_PARTIAL]"));
        let snapshot = f.rt.request(f.scope.clone()).unwrap();
        let role = &snapshot["conversations"][0];
        assert_eq!(role["session"], SESSION);
        assert_eq!(role["closed"], true);
        assert!(
            f.rt.deleted_team(req["id"].as_str().unwrap())
                .unwrap()
                .is_none()
        );
        assert!(
            f.rt.delete_converting_roles(req, |_, _| panic!("stale plan"), never, never_resume)
                .is_err()
        );
    }
}

#[test]
fn uncertain_last_stop_prevents_any_resume_and_preserves_saved_ids() {
    let f = Fixture::new();
    add(&f, "collaboration");
    let req = conversion(&f);
    let mut stops = 0;
    assert!(
        f.rt.delete_converting_roles(
            req.clone(),
            |_, _| Ok(()),
            |_, _| {
                stops += 1;
                if stops == 2 {
                    return Err("stop receipt lost".into());
                }
                Ok(())
            },
            never_resume
        )
        .is_err()
    );
    assert_eq!(stops, 2);
    let snapshot = f.rt.request(f.scope.clone()).unwrap();
    assert_eq!(snapshot["conversations"][0]["closed"], true);
    assert_eq!(snapshot["conversations"][0]["session"], SESSION);
    assert!(
        f.rt.delete_converting_roles(req, |_, _| panic!("no replay"), never, never_resume)
            .is_err()
    );
}
