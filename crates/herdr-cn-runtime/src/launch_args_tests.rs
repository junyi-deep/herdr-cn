use super::*;
use std::time::{Duration, Instant};

struct Agents;
impl Transport for Agents {
    fn initialize(&mut self, t: &Target, _: &str, _: &Path) -> Result<Receipt, DeliveryError> {
        assert!(t.terminal.is_empty() && t.session.is_empty());
        let mut r = receipt(t);
        r.session = t
            .source
            .as_ref()
            .filter(|s| s.mode == crate::SourceMode::Resume)
            .map_or_else(|| uuid::Uuid::new_v4().to_string(), |s| s.id.clone());
        Ok(r)
    }
    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        Ok(Probe::Live(receipt(t)))
    }
    fn deliver(&mut self, _: &Target, _: &str) -> Result<Receipt, DeliveryError> {
        panic!("unexpected prompt")
    }
    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("unexpected reconnect")
    }
}

fn edit(data: &Value, which: usize, args: Value, op: &str) -> Value {
    let t = &data["team"];
    let r = &data["conversations"][which];
    json!({"op":"team_launch_args","operation_id":op,
        "space":t["space"],"project":t["project"],"id":t["id"],"expected_crew":t["crew"],
        "changes":[{"member":r["member"],"owner":r["owner"],"permission":r["permission"],
            "expected_status":r["status"],"args":args}],
        "confirm_replace":true,"confirm_resume":true})
}

#[test]
fn only_reviewed_roles_restart_with_their_own_history_and_original_permissions() {
    let dir = TempDir::new().unwrap();
    let rt = crate::Runtime::start_teams(dir.path().into(), Agents).unwrap();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"pair","name":"演示","members":[
        {"id":"前端","agent":"codex","role":"开发","args":["-c","x=1"]},
        {"id":"后端","agent":"claude","role":"审阅","args":["--verbose"]}]}}),
    )
    .unwrap();
    let template = rt.request(json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let parent = uuid::Uuid::new_v4().to_string();
    let create = json!({"op":"team_create","space":"s","project":dir.path(),
    "name":"演示","template":template,"sources":{"后端":{"mode":"fork","id":parent}},
    "launch_args":[
        {"member":"前端","args":["-c","x=1","--profile","dev"]},
        {"member":"后端","args":["--verbose","--settings","~/.claude/settings_inter.json"]}
    ]});
    for bad in [
        json!(["--settings", "foo.json", "--settings=bar.json"]),
        json!(["--settings", "{\"env\":{\"secret\":\"dummy\"}}"]),
        json!(["--settings", "https://example.org/model.json"]),
        json!(["--settings", r"\\example.org\share\bad.json"]),
        json!(["--settings", "file.sh"]),
        json!(["--model", "secret\ninput"]),
        json!(["--resume", "fake"]),
        json!(["--dangerously-skip-permissions"]),
        json!(["--permission-mode=acceptEdits"]),
    ] {
        let mut invalid = create.clone();
        invalid["launch_args"][1]["args"] = bad;
        assert!(rt.request(invalid).is_err());
    }
    let args = create["launch_args"].clone();
    let preview = rt.preview_role_settings(&create).unwrap();
    assert_eq!(preview.len(), 1);
    assert_eq!(preview[0].member.id, "后端");
    assert_eq!(Path::new(&preview[0].member.cwd), dir.path());
    assert_eq!(json!(preview[0].member.args), args[1]["args"]);
    assert_eq!(
        rt.request(json!({"op":"teams","space":"s"})).unwrap()["teams"],
        json!([])
    );
    let team = rt.request(create).unwrap();
    let scope = json!({"op":"team_snapshot","space":"s","project":dir.path(),"id":team["id"]});
    let wait = || {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut data = rt.request(scope.clone()).unwrap();
            data["conversations"]
                .as_array_mut()
                .unwrap()
                .sort_by_key(|r| r["member"] != "前端");
            if data["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "idle")
            {
                return data;
            }
            assert!(Instant::now() < deadline, "timeout: {data}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut before = wait();
    assert_ne!(before["conversations"][1]["session"], parent);
    for i in 0..2 {
        assert_eq!(
            before["team"]["crew"]["members"][i]["args"],
            args[i]["args"]
        );
    }
    let probe = |t: &Target| Ok(Probe::Live(receipt(t)));
    for (which, new_args, op) in [
        (
            0,
            json!(["-c", "x=1", "--profile", "qa", "-m", "demo"]),
            "edit-codex",
        ),
        (
            1,
            json!(["--verbose", "--settings=~/新 配置.json", "--effort", "high"]),
            "edit-claude",
        ),
    ] {
        let selected = &before["conversations"][which];
        let other = &before["conversations"][1 - which];
        let req = edit(&before, which, new_args.clone(), op);
        let preview = rt.preview_role_settings(&req).unwrap();
        assert_eq!(preview.len(), which);
        if let Some(t) = preview.first() {
            assert_eq!(json!(t.member.args), new_args);
            assert_eq!(t.source.as_ref().unwrap().id, selected["session"]);
            assert_eq!(wait()["team"]["crew"], before["team"]["crew"]);
        }
        assert!(rt.request(req.clone()).is_err());
        for key in [
            "confirm_replace",
            "confirm_resume",
            "expected_crew",
            "operation_id",
        ] {
            let mut invalid = req.clone();
            invalid[key] = Value::Null;
            assert!(
                rt.request_with_restart(invalid, probe, |_, _| panic!("missing {key}"))
                    .is_err()
            );
        }
        for key in ["permission", "member", "expected_status", "owner", "args"] {
            let mut invalid = req.clone();
            invalid["changes"][0][key] = Value::Null;
            assert!(
                rt.request_with_restart(invalid, probe, |_, _| panic!("missing {key}"))
                    .is_err()
            );
        }
        let mut invalid = req.clone();
        invalid["changes"].as_array_mut().unwrap().push(
            edit(&before, 1 - which, json!(["--resume", "fake"]), "other")["changes"][0].clone(),
        );
        assert!(
            rt.request_with_restart(invalid, probe, |_, _| panic!("invalid second role"))
                .is_err()
        );
        assert!(
            rt.request_with_restart(
                req.clone(),
                |_| Err("no saved history".into()),
                |_, _| panic!("missing history")
            )
            .is_err()
        );
        assert!(
            rt.request_with_restart(
                req.clone(),
                |t| Ok(Probe::Live(Receipt {
                    session: parent.clone(),
                    ..receipt(t)
                })),
                |_, _| panic!("wrong session")
            )
            .is_err()
        );
        let mut stops = 0;
        let applied = rt
            .request_with_restart(req.clone(), probe, |t, status| {
                assert_eq!(t.ownership, selected["owner"]);
                assert_eq!(status, "idle");
                assert_eq!(t.session, selected["session"]);
                stops += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(stops, 1);
        assert_eq!(applied["replaced"], json!([selected["member"]]));
        assert_eq!(rt.request(req).unwrap(), applied);
        let after = wait();
        let next = &after["conversations"][which];
        assert_ne!(next["owner"], selected["owner"]);
        assert_eq!(next["session"], selected["session"]);
        assert_eq!(next["permission"], selected["permission"]);
        assert_eq!(after["conversations"][1 - which]["owner"], other["owner"]);
        assert_eq!(after["team"]["crew"]["members"][which]["args"], new_args);
        before = after;
    }
    assert_eq!(
        rt.request(json!({"op":"templates"})).unwrap()["crews"][0],
        template
    );
    let req = edit(
        &before,
        0,
        json!(["-c", "x=1", "-p", "broken"]),
        "failed-stop",
    );
    assert!(
        rt.request_with_restart(req.clone(), probe, |_, _| Err("unknown stop".into()))
            .is_err()
    );
    assert!(
        rt.request_with_restart(req, probe, |_, _| panic!("no replay"))
            .is_err()
    );
    assert_eq!(
        rt.request(scope).unwrap()["team"]["crew"],
        before["team"]["crew"]
    );
}

#[test]
fn missing_session_blocks_restart_and_stopped_role_stays_asleep() {
    let dir = TempDir::new().unwrap();
    let mut store = open(dir.path());
    let scope = create(&mut store);
    let mut transport = Roles::default();
    run(&mut store, &mut transport);
    run(&mut store, &mut transport);
    let before = store.request(&scope).unwrap();
    let args = json!(["--profile", "qa"]);
    let live = edit(&before, 0, args.clone(), "no-session");
    assert!(store.request(&live).is_err());
    let owner = before["conversations"][0]["owner"].as_str().unwrap();
    store
        .db
        .execute(
            "UPDATE sessions SET status='offline' WHERE owner=?",
            [owner],
        )
        .unwrap();
    let offline = store.request(&scope).unwrap();
    let applied = store
        .request(&edit(&offline, 0, args.clone(), "offline"))
        .unwrap();
    assert_eq!(applied["replaced"], json!([]));
    let after = store.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["status"], "offline");
    assert_eq!(after["conversations"][0]["owner"], owner);
    assert_eq!(after["team"]["crew"]["members"][0]["args"], args);
    assert_eq!(json!(target(&store.db, owner).unwrap().member.args), args);
}
