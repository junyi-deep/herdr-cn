use crate::{
    DeliveryError, Permission, Probe, Receipt, Target, Transport,
    scheduler::{Action, prepare, recover},
    store::{Store, load, target},
};
use serde_json::{Value, json};
use std::path::Path;
use tempfile::TempDir;

#[path = "launch_args_tests.rs"]
mod launch_args_tests;
#[path = "team_mode_tests.rs"]
mod team_mode_tests;
#[path = "team_batch_tests.rs"]
mod team_batch_tests;

#[derive(Default)]
struct Roles {
    launched: Vec<String>,
    sent: Vec<(String, String)>,
    fail: bool,
    offline: bool,
    exited: bool,
    tools_disconnected: bool,
    unconfirmed_start: bool,
    observed: Option<&'static str>,
    lose_receipt: bool,
    lose_launch_address: bool,
}

fn receipt(t: &Target) -> Receipt {
    Receipt {
        terminal: if t.member.id == "前端" { "t1b" } else { "t2" }.into(),
        session: t.session.clone(),
        status: "idle".into(),
    }
}
impl Transport for Roles {
    fn initialize(
        &mut self,
        t: &Target,
        key: &str,
        spool: &Path,
    ) -> Result<Receipt, DeliveryError> {
        assert!(uuid::Uuid::parse_str(key).is_ok());
        assert!(spool.ends_with("spool"));
        assert!(!t.bound && t.session.is_empty() && t.terminal.is_empty());
        self.launched.push(t.member.id.clone());
        if self.fail && t.member.id == "前端" {
            return Err(DeliveryError::Failed("Bad path".into()));
        }
        if self.lose_launch_address && t.member.id == "前端" {
            return Err(DeliveryError::Uncertain("No terminal address".into()));
        }
        let mut result = receipt(t);
        if t.member.agent == "claude" {
            result.session = t
                .source
                .as_ref()
                .filter(|s| s.mode == crate::SourceMode::Resume)
                .map_or_else(|| uuid::Uuid::new_v4().to_string(), |s| s.id.clone());
        }
        Ok(result)
    }

    fn probe(&mut self, t: &Target) -> Result<Probe, String> {
        if self.offline {
            return Err("Core unavailable".into());
        }
        if self.exited {
            return Ok(Probe::Resumable(Receipt {
                status: "exited".into(),
                ..receipt(t)
            }));
        }
        Ok(Probe::Live(Receipt {
            status: self.observed.unwrap_or("idle").into(),
            ..receipt(t)
        }))
    }

    fn deliver(&mut self, t: &Target, prompt: &str) -> Result<Receipt, DeliveryError> {
        assert_eq!(t.terminal, receipt(t).terminal);
        if self.tools_disconnected {
            return Err(DeliveryError::WaitingForTools);
        }
        self.sent.push((t.member.id.clone(), prompt.into()));
        if self.lose_receipt {
            return Err(DeliveryError::Uncertain("Timed out".into()));
        }
        if self.unconfirmed_start && t.member.agent == "codex" {
            return Err(DeliveryError::UnconfirmedStart("Check terminal".into()));
        }
        Ok(receipt(t))
    }

    fn reconnect(&mut self, _: &Target) -> Result<Receipt, String> {
        panic!("Do not auto-resume a role")
    }

    fn native_command(&mut self, t: &Target, command: &str) -> Result<Receipt, DeliveryError> {
        self.deliver(t, command)
    }
}

#[path = "team_composer_tests.rs"]
mod composer_tests;

fn open(home: &Path) -> Store {
    let mut s = Store::open(home).unwrap();
    s.teams_only = true;
    recover(&mut s).unwrap();
    s
}

fn create(s: &mut Store) -> Value {
    create_with(s, None)
}

fn create_with(s: &mut Store, permission: Option<Permission>) -> Value {
    s.request(
        &json!({"op":"save_crew","crew":{"id":"pair","name":"前后端","members":[
            {"id":"前端","agent":"codex","role":"开发者","duty":"开发"},
            {"id":"后端","agent":"claude","role":"审阅者"}
        ]}}),
    )
    .unwrap();
    let tpl = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let mut cmd = json!({"op":"team_create","space":"s1","project":s.root,"template":tpl,"name":"联调","operation_id":"test-create"});
    if let Some(mode) = permission {
        cmd["permission"] = json!(mode);
        cmd["confirm_full"] = json!(mode == Permission::Full);
    }
    let t = s.request(&cmd).unwrap();
    assert_eq!(s.request(&cmd).unwrap(), t);
    json!({"op":"team_snapshot","space":"s1","project":s.root,"id":t["id"]})
}

fn run(s: &mut Store, f: &mut Roles) {
    prepare(s, true)
        .unwrap()
        .unwrap()
        .run(f)
        .commit(&mut s.db)
        .unwrap();
}

#[test]
fn a_new_team_rejects_role_arguments_that_change_the_selected_directory() {
    let tmp = TempDir::new().unwrap();
    let mut s = open(tmp.path());
    for (agent, flag) in [
        ("codex", "--cd=elsewhere"),
        ("codex", "-Celsewhere"),
        ("claude", "--worktree=elsewhere"),
        ("claude", "-w"),
    ] {
        s.request(
            &json!({"op":"save_crew","crew":{"id":"dev","name":"Dev","members":[
                {"id":"a","agent":agent,"role":"Dev","args":[flag]}
            ]}}),
        )
        .unwrap();
        let template = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
        let req = json!({"op":"team_create","space":"s2","project":tmp.path(),
            "origin":"pane-1","name":"app","template":template});
        assert!(
            s.request(&req)
                .unwrap_err()
                .to_string()
                .contains("directory overrides")
        );
    }
    assert!(prepare(&mut s, true).unwrap().is_none());
}

#[test]
fn workspace_creation_rebinds_saved_role_directories_after_verifying_the_template() {
    let tmp = TempDir::new().unwrap();
    let old = tmp.path().join("original").join("app");
    let project = tmp.path().join("selected").join("app");
    for dir in [&old, &project] {
        std::fs::create_dir_all(dir).unwrap();
    }
    let mut s = open(tmp.path());
    s.request(
        &json!({"op":"save_crew","crew":{"id":"duo","name":"开发","members":[
            {"id":"a","agent":"codex","role":"Coder","cwd":old,"worktree":old.join("tree")},
            {"id":"b","agent":"claude","role":"Reviewer","cwd":old}
        ]}}),
    )
    .unwrap();
    let template = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let source = uuid::Uuid::new_v4().to_string();
    let mut req = json!({"op":"team_create","operation_id":"selected-project",
        "space":"s2","project":project,"name":"app","template":template,"origin":"pane-1",
        "sources":{"a":{"mode":"resume","id":source}}});
    req["template"]["members"][0]["cwd"] = json!(project);
    assert!(s.request(&req).is_err());
    req["template"] = template.clone();
    let team = s.request(&req).unwrap();
    drop(s);
    let mut s = open(tmp.path());
    let snap = s
        .request(&json!({"op":"team_snapshot","id":team["id"],
        "space":"s2","project":project}))
        .unwrap();
    assert_eq!(snap["team"]["project"], project.to_str().unwrap());
    for m in snap["team"]["crew"]["members"].as_array().unwrap() {
        assert!(m["cwd"].as_str().unwrap_or_default().is_empty());
        assert!(m["worktree"].as_str().unwrap_or_default().is_empty());
    }
    let mut roles = Roles::default();
    for role in ["a", "b"] {
        let action = prepare(&mut s, true).unwrap().unwrap();
        let Action::Initialize { target, .. } = &action else {
            panic!("missing initialization")
        };
        assert_eq!(target.member.id, role);
        assert_eq!(Path::new(&target.member.cwd), project);
        assert!(target.member.worktree.is_empty());
        assert_eq!(
            target.source.as_ref().map(|v| v.id.as_str()),
            (role == "a").then_some(source.as_str())
        );
        action.run(&mut roles).commit(&mut s.db).unwrap();
    }
    assert_eq!(
        s.request(&json!({"op":"templates"})).unwrap()["crews"][0],
        template
    );
    // API consumers without a workspace creation pane retain explicit paths.
    let independent = s
        .request(&json!({"op":"team_create","space":"s1",
        "project":project,"name":"legacy","template":template}))
        .unwrap();
    let snap = s
        .request(&json!({"op":"team_snapshot","id":independent["id"],
        "space":"s1","project":project}))
        .unwrap();
    assert_eq!(snap["team"]["crew"], template);
}

#[test]
fn sidebar_lists_only_current_scoped_roles_without_private_session_data() {
    let tmp = TempDir::new().unwrap();
    let mut s = open(tmp.path());
    let scope = create(&mut s);
    let mut req = json!({"op":"teams","roles":true,"space":"s1","project":s.root});
    let mut roles = Roles::default();
    let first = s.request(&req).unwrap();
    assert_eq!(first["teams"][0]["roles"][0]["terminal"], "");
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let list = s.request(&req).unwrap();
    let team = &list["teams"][0];
    assert_eq!(team["id"], scope["id"]);
    assert_eq!(team["roles"][0]["terminal"], "t1b");
    assert_eq!(team["roles"][1]["terminal"], "t2");
    assert_eq!(team["roles"][0]["member"], "前端");
    assert_eq!(team["roles"][0]["status"], "idle");
    for private in ["prompt", "duty", "session", "args", "cli", "cwd", "body"] {
        assert!(team["roles"][0].get(private).is_none());
    }
    assert!(list.get("crews").is_none());
    s.db.execute("UPDATE sessions SET checked=0 WHERE member='前端'", [])
        .unwrap();
    let hidden = s.request(&req).unwrap();
    assert_eq!(hidden["teams"][0]["roles"][0]["terminal"], "");
    assert_eq!(hidden["teams"][0]["roles"][0]["status"], "initializing");
    req["space"] = json!("other");
    assert_eq!(s.request(&req).unwrap()["teams"], json!([]));
    req["space"] = json!("s1");
    req["project"] = json!("other");
    assert_eq!(s.request(&req).unwrap()["teams"], json!([]));
    req["project"] = json!("");
    assert!(s.request(&deletion(&scope)).is_err());
    observe_exits(&mut s, &scope);
    s.request(&deletion(&scope)).unwrap();
    assert_eq!(s.request(&req).unwrap()["teams"], json!([]));
}

fn deletion(scope: &Value) -> Value {
    let id = scope["id"].as_str().unwrap();
    json!({"op":"team_delete","operation_id":format!("team-delete-{id}"),
        "id":id,"space":scope["space"],"project":scope["project"]})
}

fn observe_exits(s: &mut Store, scope: &Value) {
    let snapshot = s.request(scope).unwrap();
    for role in snapshot["conversations"].as_array().unwrap() {
        let t = target(&s.db, role["owner"].as_str().unwrap()).unwrap();
        let result = Roles {
            exited: true,
            ..Roles::default()
        }
        .probe(&t);
        crate::teams::probed(&s.db, &t, &result).unwrap();
    }
}

#[test]
fn deletion_requires_tool_exit_even_when_the_launch_receipt_is_missing() {
    for mode in [Permission::Collaboration, Permission::Full] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        let scope = create_with(&mut s, Some(mode));
        let review = json!({"op":"teams","space":"s1","roles":true,"delete_review":scope["id"]});
        let remove = deletion(&scope);
        assert_eq!(
            s.request(&review).unwrap()["teams"][0]["tool_owners"],
            json!([])
        );
        let pending = prepare(&mut s, true).unwrap().unwrap();
        assert!(s.request(&remove).is_err());
        let mut f = Roles {
            lose_launch_address: true,
            ..Roles::default()
        };
        pending.run(&mut f).commit(&mut s.db).unwrap();
        assert!(s.request(&remove).is_err());
        run(&mut s, &mut f);
        let data = s.request(&review).unwrap();
        let team = &data["teams"][0];
        let owners = team["tool_owners"].as_array().unwrap();
        assert_eq!(owners.len(), 2);
        for role in team["roles"].as_array().unwrap() {
            assert!(owners.contains(&role["owner"]));
        }
        assert!(s.request(&remove).is_err());
        observe_exits(&mut s, &scope);
        s.request(&remove).unwrap();
    }
}

#[test]
fn release_rejects_stale_last_member_and_keeps_the_team_on_partial_failure() {
    let dir = TempDir::new().unwrap();
    let mut store = open(dir.path());
    let scope = create(&mut store);
    let mut f = Roles::default();
    run(&mut store, &mut f);
    run(&mut store, &mut f);
    let before = store.request(&scope).unwrap();
    let mut req = deletion(&scope);
    let roster = before["conversations"].as_array().unwrap().iter().map(|r| {
        json!({"member":r["member"],"owner":r["owner"],"terminal":r["terminal"],"status":r["status"]})
    }).collect::<Vec<_>>();
    req["release"] = json!({"name":before["team"]["name"],"roles":roster,
        "tool_owners":crate::teams::tool_owners(&store.db,scope["id"].as_str().unwrap()).unwrap(),
        "tools_only":false});
    drop(store);
    let rt = crate::Runtime::start_teams(dir.path().into(), f).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.request(scope.clone()).unwrap()["conversations"] != before["conversations"] {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let mut stale = req.clone();
    stale["release"]["roles"][1]["owner"] = json!("stale");
    assert!(
        rt.delete_releasing_roles(stale, |_, _| panic!("must check all members first"))
            .is_err()
    );
    let mut stops = Vec::new();
    let error = rt
        .delete_releasing_roles(req.clone(), |t, _| {
            stops.push(t.terminal.clone());
            if stops.len() == 2 {
                return Err("exit unknown".into());
            }
            Ok(())
        })
        .unwrap_err();
    assert_eq!(stops, ["t1b", "t2"]);
    assert_eq!(error, "exit unknown");
    let after = rt.request(scope).unwrap();
    assert_eq!(after["team"], before["team"]);
    assert_eq!(after["conversations"][0]["closed"], true);
    assert!(
        rt.delete_releasing_roles(req, |_, _| panic!("no replay"))
            .is_err()
    );
    rt.shutdown();
}

#[test]
fn saved_template_layout_survives_reopen_and_only_applies_to_new_teams_by_id() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let old_scope = create(&mut s);
    let before = s.request(&old_scope).unwrap();
    let original = &before["crews"][0];

    // A second template has the same name and roles, but its own default layout.
    let mut other = original.clone();
    other["id"] = json!("another-pair");
    other["layout"] = json!(["后端", "前端"]);
    other["tab_names"] = json!(["审阅", "开发"]);
    s.request(&json!({"op":"save_crew","crew":other})).unwrap();

    let mut edited = original.clone();
    edited["layout"] = json!([{"axis":"column","a":"后端","b":"前端","ratio":37}]);
    edited["tab_names"] = json!(["联合验收"]);
    s.request(&json!({"op":"save_crew","crew":edited})).unwrap();
    drop(s);

    let mut s = open(dir.path());
    let templates = s.request(&json!({"op":"templates"})).unwrap();
    let crews = templates["crews"].as_array().unwrap();
    let by_id = |id: &Value| crews.iter().find(|c| c["id"] == *id).unwrap();
    assert_eq!(by_id(&other["id"]), &other);
    let saved = by_id(&original["id"]);
    assert_eq!(saved, &edited);

    let mut request = json!({"op":"team_create","name":"新联调","space":"s1","project":s.root,
        "origin":"create-pane","template":original});
    assert!(s.request(&request).is_err());
    request["template"] = saved.clone();
    let mut new_scope = old_scope.clone();
    new_scope["id"] = s.request(&request).unwrap()["id"].clone();
    let after = s.request(&new_scope).unwrap();
    assert_eq!(after["team"]["layout"], edited["layout"]);
    assert_eq!(after["team"]["tab_names"], edited["tab_names"]);
    assert_eq!(s.request(&old_scope).unwrap()["team"], before["team"]);
    assert_eq!(after["crews"], templates["crews"]);
}

#[test]
fn named_team_tabs_and_templates_validate_shell_slots_and_remove_only_the_target_role() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut scope = create(&mut s);
    let mut crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    s.request(&deletion(&scope)).unwrap();
    crew["layout"] = json!([{"axis":"row","a":"后端","b":"前端","ratio":10}]);
    crew["tab_names"] = json!(["联调"]);
    let shell = json!("@shell-1234567890abcdef1234567890abcdef");
    let second_shell = json!("@shell-1234567890abcdef1234567890abcdee");
    for (key, value) in [
        (
            "layout",
            json!([{"axis":"row","a":"后端","b":"前端","ratio":9}]),
        ),
        (
            "layout",
            json!([{"axis":"row","a":"后端","b":shell},"前端"]),
        ),
        ("tab_names", json!(["a", "b"])),
        ("tab_names", json!(["坏\n名"])),
        ("tab_names", json!(["字".repeat(65)])),
    ] {
        let mut bad = crew.clone();
        bad[key] = value;
        assert!(s.request(&json!({"op":"save_crew","crew":bad})).is_err());
    }
    s.request(&json!({"op":"save_crew","crew":crew})).unwrap();
    scope["id"]=s.request(&json!({"op":"team_create","name":"测试","template":crew,"space":"s1","project":s.root})).unwrap()["id"].clone();
    let mut roles = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let initial = s.request(&scope).unwrap();
    let team = &initial["team"];
    assert_eq!(team["layout"], crew["layout"]);
    assert_eq!(team["tab_names"], crew["tab_names"]);
    let mut rename = scope.clone();
    rename["op"] = json!("team_rename");
    rename["expected_name"] = json!("测试");
    rename["name"] = json!("开发联调");
    s.request(&rename).unwrap();
    assert!(s.request(&rename).is_err());
    let mut edit = scope.clone();
    edit["op"] = json!("team_layout");
    edit["expected_crew"] = team["crew"].clone();
    edit["expected_layout"] = team["layout"].clone();
    edit["layout"] = json!([{"axis":"row","ratio":70,
        "a":{"axis":"column","a":"前端","b":shell,"ratio":45},"b":second_shell},"后端"]);
    edit["tab_names"] = json!(["界面", "服务"]);
    assert!(s.request(&edit).is_err());
    edit["expected_tab_names"] = team["tab_names"].clone();
    for layout in [
        json!(["前端", "后端", "@shell-t9"]),
        json!(["前端", "后端", shell, shell]),
    ] {
        let mut bad = edit.clone();
        bad["layout"] = layout;
        bad["tab_names"] = json!(vec![""; bad["layout"].as_array().unwrap().len()]);
        assert!(s.request(&bad).is_err());
    }
    s.request(&edit).unwrap();
    let role = &initial["conversations"][0];
    let mut close = scope.clone();
    close["op"] = json!("team_close");
    close["member"] = role["member"].clone();
    close["expected_status"] = role["status"].clone();
    close["owner"] = role["owner"].clone();
    s.request(&close).unwrap();
    let mut remove = close.clone();
    remove["op"] = json!("team_remove");
    remove["expected_status"] = json!("offline");
    remove["operation_id"] = json!("remove");
    remove["expected_crew"] = team["crew"].clone();
    remove["expected_layout"] = edit["layout"].clone();
    remove["expected_tab_names"] = edit["tab_names"].clone();
    for (key, value) in [
        ("owner", json!("stale")),
        ("expected_layout", json!([])),
        ("expected_tab_names", json!(["", ""])),
        ("expected_crew", Value::Null),
    ] {
        let mut bad = remove.clone();
        bad[key] = value;
        assert!(s.request(&bad).is_err());
    }
    let mut live = remove.clone();
    live["member"] = json!("后端");
    live["owner"] = initial["conversations"][1]["owner"].clone();
    live["expected_status"] = json!("idle");
    assert!(s.request(&live).is_err());
    let mut removed = s.request(&remove).unwrap();
    removed["replayed"] = json!(true);
    drop(s);
    let mut s = open(dir.path());
    assert_eq!(s.request(&remove).unwrap(), removed);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["team"]["name"], "开发联调");
    assert_eq!(
        after["team"]["layout"],
        json!([{"axis":"row","ratio":70,"a":shell,"b":second_shell},"后端"])
    );
    assert_eq!(after["team"]["tab_names"], edit["tab_names"]);
    assert_eq!(
        after["team"]["crew"]["members"].as_array().unwrap().len(),
        1
    );
    assert_eq!(after["conversations"].as_array().unwrap().len(), 1);
    assert_eq!(
        after["conversations"][0]["owner"],
        initial["conversations"][1]["owner"]
    );
    assert_eq!(after["crews"], initial["crews"]);
    assert!(
        after["feed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == initial["feed"][0]["id"])
    );
    let old = target(&s.db, role["owner"].as_str().unwrap()).unwrap();
    assert!(
        crate::teams::validate_route(&s.db, &load(&s.db, &old.mission).unwrap(), &old).is_err()
    );
}

#[test]
fn stop_requires_idle_and_no_outstanding_work_and_is_not_replayed_after_a_crash() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut roles = Roles::default();
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let initial = s.request(&scope).unwrap();
    let role = &initial["conversations"][0];
    let owner = role["owner"].as_str().unwrap();
    let mut stop = scope.clone();
    stop["op"] = json!("team_offline");
    stop["operation_id"] = json!("stop");
    stop["member"] = role["member"].clone();
    stop["owner"] = role["owner"].clone();
    for status in [
        "working",
        "blocked",
        "waiting_permission",
        "initializing",
        "unreported",
        "uncertain",
        "disconnected",
    ] {
        s.db.execute(
            "UPDATE sessions SET status=? WHERE owner=?",
            [status, owner],
        )
        .unwrap();
        stop["expected_status"] = json!(status);
        assert!(s.request(&stop).is_err());
    }
    s.db.execute("UPDATE sessions SET status='idle' WHERE owner=?", [owner])
        .unwrap();
    stop["expected_status"] = json!("idle");
    let mut chat = scope.clone();
    chat["op"] = json!("team_chat");
    chat["expected_crew"] = initial["team"]["crew"].clone();
    chat["recipients"] = json!(["前端"]);
    chat["body"] = json!("ping");
    s.request(&chat).unwrap();
    assert!(s.request(&stop).is_err());
    run(&mut s, &mut roles);
    let old_probe = prepare(&mut s, true).unwrap().unwrap().run(&mut roles);
    assert_eq!(s.request(&stop).unwrap()["stopping"], "stopping");
    old_probe.commit(&mut s.db).unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["status"],
        "stopping"
    );
    assert!(s.request(&deletion(&scope)).is_err());
    assert!(s.request(&chat).is_err());
    drop(s);
    let mut s = open(dir.path());
    assert!(s.request(&stop).is_err());
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["status"], "disconnected");
    let mut online = stop.clone();
    online["op"] = json!("team_online");
    online["operation_id"] = json!("unsafe-start");
    online["expected_status"] = json!("disconnected");
    assert!(s.request(&online).is_err());
    run(&mut s, &mut roles);
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["status"],
        "idle"
    );
    assert_eq!(roles.launched.len(), 2);
}

#[test]
fn layout_update_guards_the_scope_and_preserves_live_routes_and_old_presets() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let id = scope["id"].as_str().unwrap();
    s.db.execute(
        "UPDATE missions SET doc=json_set(json_remove(doc,'$.team_layout'),'$.layout','legacy')",
        [],
    )
    .unwrap();
    let mut roles = Roles::default();
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let before = s.request(&scope).unwrap();
    assert_eq!(before["team"]["layout"], json!(["前端", "后端"]));
    assert!(load(&s.db, id).unwrap().team_layout.is_empty());
    let broken = json!([{"axis":"column","a":"前端"}]);
    s.db.execute(
        "UPDATE missions SET doc=json_set(doc,'$.team_layout',json(?1)) WHERE id=?2",
        [broken.to_string(), id.to_owned()],
    )
    .unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["team"]["layout"],
        before["team"]["layout"]
    );
    assert_eq!(
        load(&s.db, id).unwrap().team_layout,
        *broken.as_array().unwrap()
    );
    let mut edit = scope.clone();
    edit["op"] = json!("team_layout");
    edit["operation_id"] = json!("arrange");
    edit["expected_crew"] = before["team"]["crew"].clone();
    edit["expected_layout"] = before["team"]["layout"].clone();
    edit["layout"] = json!([{"axis":"row","a":"后端","b":"前端"}]);
    for (key, invalid) in [
        ("id", json!("other")),
        ("space", json!("other")),
        ("project", json!(dir.path())),
        ("expected_crew", Value::Null),
        ("expected_layout", Value::Null),
        ("expected_layout", json!(["后端", "前端"])),
        ("layout", Value::Null),
        ("layout", json!(["前端"])),
        ("layout", json!(["前端", "其他"])),
        ("layout", json!(["前端", "后端", "前端"])),
        ("layout", json!([{"axis":"row","a":"前端","b":"前端"}])),
        ("layout", json!([{"axis":"stack","a":"前端","b":"后端"}])),
        (
            "layout",
            json!([{"axis":"column","a":"前端","b":"后端","extra":1}]),
        ),
        ("layout", json!([{"axis":"row","a":"前端","c":"后端"}])),
    ] {
        let mut bad = edit.clone();
        bad[key] = invalid;
        assert!(s.request(&bad).is_err(), "{key}: {}", bad[key]);
    }
    assert_eq!(s.request(&scope).unwrap(), before);
    let result = s.request(&edit).unwrap();
    assert_eq!(s.request(&edit).unwrap(), result);
    let mut stale = edit.clone();
    stale["operation_id"] = json!("stale");
    assert!(s.request(&stale).is_err());
    let mut expected = before;
    expected["team"]["layout"] = edit["layout"].clone();
    expected["team"]["tab_names"] = json!([""]);
    assert_eq!(s.request(&scope).unwrap(), expected);
    assert_eq!(load(&s.db, id).unwrap().layout, "legacy");
    drop(s);
    let mut s = open(dir.path());
    assert_eq!(s.request(&scope).unwrap()["team"], expected["team"]);
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    assert_eq!(roles.launched.len(), 2);
    assert!(roles.sent.is_empty());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"],
        expected["conversations"]
    );
    observe_exits(&mut s, &scope);
    s.request(&deletion(&scope)).unwrap();
    assert!(s.request(&edit).is_err());
    assert!(s.request(&scope).is_err());
}

#[test]
fn split_ratios_validate_round_trip_and_reject_stale_edits() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let before = s.request(&scope).unwrap();
    let mut edit = scope.clone();
    edit["op"] = json!("team_layout");
    edit["expected_crew"] = before["team"]["crew"].clone();
    edit["expected_layout"] = before["team"]["layout"].clone();
    edit["layout"] = json!([{"axis":"row","a":"前端","b":"后端"}]);
    s.request(&edit).unwrap();
    edit["expected_layout"] = edit["layout"].clone();
    let original = s.request(&scope).unwrap();
    assert_eq!(original["team"]["layout"], edit["expected_layout"]);
    for bad in [
        json!(9),
        json!(91),
        json!(10.5),
        json!("50"),
        json!(true),
        Value::Null,
    ] {
        edit["layout"][0]["ratio"] = bad;
        assert!(s.request(&edit).is_err());
    }
    assert_eq!(s.request(&scope).unwrap(), original);
    edit["layout"][0]["ratio"] = json!(63);
    s.request(&edit).unwrap();
    let weighted = s.request(&scope).unwrap();
    assert_eq!(weighted["team"]["layout"], edit["layout"]);
    assert_eq!(weighted["conversations"], original["conversations"]);
    drop(s);
    let mut s = open(dir.path());
    edit["layout"][0]["ratio"] = json!(50);
    assert!(s.request(&edit).is_err());
    edit["expected_layout"][0]["ratio"] = json!(64);
    assert!(s.request(&edit).is_err());
    assert_eq!(s.request(&scope).unwrap()["team"], weighted["team"]);
}

#[test]
fn creation_and_addition_commit_the_layout_and_only_new_routes_together() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut scope = create(&mut s);
    let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    s.request(&deletion(&scope)).unwrap();
    let mut create = json!({"op":"team_create","space":"s1","project":s.root,"template":crew,
        "name":"联调","layout":[]});
    assert!(s.request(&create).is_err());
    assert_eq!(
        s.request(&json!({"op":"teams","space":"s1"})).unwrap()["teams"],
        json!([])
    );
    create["layout"] = json!([{"axis":"column","a":"后端","b":"前端","ratio":90}]);
    scope["id"] = s.request(&create).unwrap()["id"].clone();
    let before = s.request(&scope).unwrap();
    assert_eq!(before["team"]["layout"], create["layout"]);
    let mut add = scope.clone();
    add["op"] = json!("team_add");
    add["operation_id"] = json!("add-with-layout");
    add["expected_crew"] = crew;
    add["member"] = json!({"id":"QA","role":"测试","agent":"codex"});
    add["layout"] = json!([{"axis":"row","a":"QA","b":create["layout"][0],"ratio":33}]);
    assert!(s.request(&add).is_err());
    add["expected_layout"] = json!(["前端", "后端"]);
    assert!(s.request(&add).is_err());
    add["expected_layout"] = create["layout"].clone();
    let mut missing = add.clone();
    missing["layout"] = create["layout"].clone();
    assert!(s.request(&missing).is_err());
    let mut broken = add.clone();
    broken["member"]["agent"] = json!("unsupported");
    assert!(s.request(&broken).is_err());
    assert_eq!(s.request(&scope).unwrap(), before);
    let result = s.request(&add).unwrap();
    assert_eq!(s.request(&add).unwrap(), result);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["team"]["layout"], add["layout"]);
    let roles = after["conversations"].as_array().unwrap();
    assert_eq!(roles.len(), 3);
    assert_eq!(json!(roles[..2]), before["conversations"]);
    assert_eq!(roles[2]["member"], "QA");
    assert_eq!(roles[2]["status"], "initializing");
    s.request(&json!({"op":"team_add","space":"s1","project":s.root,"id":scope["id"],
        "expected_crew":after["team"]["crew"], "member":{"id":"lead","role":"协调","agent":"claude"}})).unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["team"]["layout"],
        json!([add["layout"][0], "lead"])
    );
}

#[test]
fn layout_limits_splits_and_accepts_all_64_members_or_an_empty_team() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let members = (0..64)
        .map(|i| json!({"id":i.to_string(),"role":"开发","agent":"codex"}))
        .collect::<Vec<_>>();
    s.request(&json!({"op":"save_crew","crew":{"id":"many","name":"全员","members":members}}))
        .unwrap();
    let template = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let tabs = |depth| {
        let tree = (1..=depth).fold(
            json!("0"),
            |a, i| json!({"axis":"row","a":a,"b":i.to_string()}),
        );
        let mut tabs = vec![tree];
        tabs.extend((depth + 1..64).map(|i| json!(i.to_string())));
        json!(tabs)
    };
    let mut req = json!({"op":"team_create","space":"s","project":s.root,"name":"全员",
        "template":template,"layout":tabs(9)});
    assert!(s.request(&req).is_err());
    req["layout"] = tabs(8);
    let id = s.request(&req).unwrap()["id"].clone();
    let data = s
        .request(&json!({"op":"team_snapshot","space":"s","project":s.root,"id":id}))
        .unwrap();
    assert_eq!(data["team"]["layout"], req["layout"]);
    assert!(
        s.request(
            &json!({"op":"team_add","space":"s","project":s.root,"id":id,
        "expected_crew":template,"member":{"id":"extra","role":"测试","agent":"claude"}})
        )
        .is_err()
    );
    req["template"] = Value::Null;
    assert!(s.request(&req).is_err());
    req["layout"] = json!([]);
    s.request(&req).unwrap();
}

#[test]
fn team_prompts_fold_distinct_legacy_duties_into_instructions() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let data = s.request(&scope).unwrap();
    for role in data["conversations"].as_array().unwrap() {
        let mut t = target(&s.db, role["owner"].as_str().unwrap()).unwrap();
        t.member.display_name = "成员名".into();
        t.member.prompt = "检查键盘".into();
        let prompt = |t: &Target| {
            crate::scheduler::team_prompt(&s.root, "key", t, "", "user", "ping").unwrap()
        };
        t.member.duty = String::new();
        let baseline = prompt(&t);
        assert!(!baseline.contains("\"duty\""));
        for duplicate in [
            &t.member.id,
            &t.member.role,
            &t.member.display_name,
            &t.member.prompt,
        ] {
            t.member.duty = format!(" {duplicate} ");
            assert_eq!(prompt(&t), baseline);
        }
        t.member.duty = "检查焦点".into();
        assert!(prompt(&t).contains("检查焦点"));
        assert!(prompt(&t).contains("检查键盘"));
    }
}

#[test]
fn deleting_a_team_is_scoped_persistent_and_does_not_retain_late_reports() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let id = scope["id"].as_str().unwrap();
    let remove = deletion(&scope);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let templates = s.request(&json!({"op":"templates"})).unwrap();
    let mut create = json!({"op":"team_create","space":"s1","project":s.root,
        "template":templates["crews"][0],"name":"联调","operation_id":"test-create"});
    assert_eq!(s.request(&create).unwrap()["id"], id);
    let old_create = create.clone();
    create["operation_id"] = json!("second-create");
    let other = s.request(&create).unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let mut second = scope.clone();
    second["id"] = other["id"].clone();
    let unaffected = s.request(&second).unwrap();
    assert_ne!(second["id"], id);
    for field in ["project", "space", "id", "operation_id"] {
        let mut wrong = remove.clone();
        wrong[field] = json!("invalid");
        assert!(s.request(&wrong).is_err());
    }
    assert!(crate::teams::deleted_team(&s.db, id).unwrap().is_none());
    let (key, owner): (String, String) = s.db.query_row(
        "SELECT id,owner FROM messages WHERE mission=? AND kind='initialize' AND recipient='前端'",
        [id], |r| Ok((r.get(0)?,r.get(1)?))
    ).unwrap();
    let path = s.root.join("spool/test-report.json");
    let report = json!({"id":"report","message":key,"member":"前端","route":owner,
        "kind":"question","body":"private reply"})
    .to_string();
    std::fs::write(&path, &report).unwrap();
    crate::inbox::import(&mut s.db, &s.root).unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["feed"][0]["body"],
        "private reply"
    );
    let chat = json!({"op":"team_chat","project":scope["project"],"space":scope["space"],
        "id":id,"expected_crew":templates["crews"][0],"body":"private input",
        "recipients":["*"],"operation_id":"test-note"});
    s.request(&chat).unwrap();
    f.lose_receipt = true;
    run(&mut s, &mut f); // one uncertain, one pending
    assert_eq!(f.sent.len(), 1);
    assert!(s.request(&remove).is_err());
    observe_exits(&mut s, &scope);
    assert_eq!(s.request(&remove).unwrap(), json!({"id":id}));
    assert!(s.request(&scope).is_err());
    assert_eq!(s.request(&second).unwrap(), unaffected);
    assert_eq!(s.request(&json!({"op":"templates"})).unwrap(), templates);
    std::fs::write(&path, &report).unwrap();
    drop(s);
    let mut s = open(dir.path());
    assert_eq!(
        crate::teams::deleted_team(&s.db, id).unwrap(),
        Some((
            "s1".to_string(),
            scope["project"].as_str().unwrap().to_string()
        ))
    );
    assert!(
        crate::teams::deleted_team(&s.db, other["id"].as_str().unwrap())
            .unwrap()
            .is_none()
    );
    assert_eq!(s.request(&remove).unwrap(), json!({"id":id}));
    assert!(s.request(&old_create).is_err());
    assert!(s.request(&chat).is_err());
    assert_eq!(s.request(&create).unwrap(), other);
    let all = s.request(&json!({"op":"teams","space":"s1"})).unwrap();
    assert_eq!(all["teams"].as_array().unwrap().len(), 1);
    assert_eq!(all["teams"][0]["id"], other["id"]);
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 1);
    assert_eq!(f.launched.len(), 4);
    assert!(!path.exists());
    assert_eq!(s.request(&second).unwrap(), unaffected);
    let remaining: bool =
        s.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE mission=?1)
          OR EXISTS(SELECT 1 FROM sessions WHERE mission=?1)
          OR EXISTS(SELECT 1 FROM missions WHERE id=?1)
          OR EXISTS(SELECT 1 FROM reports WHERE message=?2)",
            rusqlite::params![id, key],
            |r| r.get(0),
        )
        .unwrap();
    assert!(!remaining);
    let redacted: i64 =
        s.db.query_row(
            "SELECT count(*) FROM operations WHERE id IN ('test-create','test-note')
         AND request='{}' AND result='{}'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(redacted, 2);
}

#[test]
fn deleting_a_team_releases_only_its_own_session_for_recreation() {
    for agent in ["claude", "codex"] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        s.request(
            &json!({"op":"save_crew","crew":{"id":"one","name":"开发","members":[
                {"id":"a","agent":agent,"role":"Dev"}
            ]}}),
        )
        .unwrap();
        let template = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
        let first = uuid::Uuid::new_v4().to_string();
        let other = uuid::Uuid::new_v4().to_string();
        let request = |operation: &str, id: &str| {
            json!({"op":"team_create","operation_id":operation,
            "space":"s1","project":dir.path(),"origin":"pane-1","name":"同名","template":template,
            "sources":{"a":{"mode":"resume","id":id}}})
        };
        let team = s.request(&request("first", &first)).unwrap();
        s.request(&request("other", &other)).unwrap();
        let replacement = request("replacement", &first);
        assert!(s.request(&replacement).is_err());
        let remove = deletion(&json!({"space":"s1","project":dir.path(),"id":team["id"]}));
        s.request(&remove).unwrap();
        drop(s);
        let mut s = open(dir.path());
        let reserved = |s: &Store| crate::native::reserved(&s.db, agent).unwrap();
        assert_eq!(
            reserved(&s),
            std::collections::HashSet::from([other.clone()])
        );
        assert!(s.request(&request("conflict", &other)).is_err());
        let new = s.request(&replacement).unwrap();
        assert_ne!(team["id"], new["id"]);
        // A delayed duplicate delete must not release the new reservation.
        s.request(&remove).unwrap();
        assert_eq!(
            reserved(&s),
            std::collections::HashSet::from([first, other])
        );
    }
}

#[test]
fn deleting_during_a_claim_never_restarts_work_or_blocks_the_worker() {
    for phase in ["initializing", "launched", "sending", "sent", "probing"] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        let scope = create_with(&mut s, Some(Permission::Inherit));
        let mut f = Roles::default();
        if !matches!(phase, "initializing" | "launched") {
            run(&mut s, &mut f);
            run(&mut s, &mut f);
        }
        if matches!(phase, "sending" | "sent") {
            let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
            s.request(
                &json!({"op":"team_chat","project":scope["project"],"space":"s1",
                "id":scope["id"],"expected_crew":crew,"body":"test","recipients":["*"]}),
            )
            .unwrap();
        }
        let action = prepare(&mut s, true).unwrap().unwrap();
        let outcome = if matches!(phase, "initializing" | "sending") {
            s.request(&deletion(&scope)).unwrap();
            action.run(&mut f)
        } else {
            let outcome = action.run(&mut f);
            s.request(&deletion(&scope)).unwrap();
            outcome
        };
        outcome.commit(&mut s.db).unwrap();
        assert!(prepare(&mut s, true).unwrap().is_none());
        assert!(s.request(&scope).is_err());
        assert_eq!(f.sent.len(), usize::from(phase == "sent"));
        assert_eq!(
            f.launched.len(),
            match phase {
                "initializing" => 0,
                "launched" => 1,
                _ => 2,
            }
        );
    }
}

#[test]
fn failed_delete_rolls_back_the_team_and_does_not_revoke_its_claim() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create_with(&mut s, Some(Permission::Inherit));
    let action = prepare(&mut s, true).unwrap().unwrap();
    s.db.execute_batch(
        "CREATE TEMP TRIGGER reject_operation BEFORE INSERT ON operations
        BEGIN SELECT RAISE(ABORT,'simulated write error'); END;",
    )
    .unwrap();
    assert!(s.request(&deletion(&scope)).is_err());
    assert!(
        crate::teams::deleted_team(&s.db, scope["id"].as_str().unwrap())
            .unwrap()
            .is_none()
    );
    let mut f = Roles::default();
    action.run(&mut f).commit(&mut s.db).unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["terminal"],
        "t1b"
    );
    assert_eq!(f.launched, ["前端"]);
}

#[test]
fn team_scope_and_snapshot_are_required_and_old_pending_commands_stay_frozen() {
    let dir = TempDir::new().unwrap();
    let mut s = Store::open(dir.path()).unwrap();
    let old = s
        .request(
            &json!({"op":"create","agent":"codex","goal":"Old","project":s.root,"criteria":"Test",
        "tasks":[{"id":"T1","member":"codex","title":"No dispatch"}]}),
        )
        .unwrap();
    drop(s);
    let mut s = open(dir.path());
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert!(
        s.request(&json!({"op":"resume","mission":old["id"]}))
            .is_err()
    );
    assert!(
        s.request(&json!({"op":"new_session","goal":"Old"}))
            .is_err()
    );
    assert_eq!(
        load(&s.db, old["id"].as_str().unwrap()).unwrap().tasks[0].attempt,
        0
    );
    let team = s
        .request(&json!({"op":"team_create","space":"s1","project":s.root,"name":"空白小队"}))
        .unwrap();
    assert!(prepare(&mut s, true).unwrap().is_none());
    let mut scope = json!({"op":"team_snapshot","space":"other","id":team["id"],"project":s.root});
    assert!(s.request(&scope).is_err());
    scope["space"] = json!("s1");
    scope["project"] = json!(dir.path());
    assert!(s.request(&scope).is_err());
    scope["project"] = json!(s.root);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"], json!([]));
    assert_eq!(data["team"]["layout"], json!([]));
    assert_eq!(data["team"]["permission"], "collaboration");
    let list = s.request(&json!({"op":"teams","space":"s1"})).unwrap();
    assert_eq!(list["teams"].as_array().unwrap().len(), 1);
    assert_eq!(list["teams"][0]["project"], json!(s.root));
    assert_eq!(
        s.request(&json!({"op":"teams","space":"s1","project":dir.path()}))
            .unwrap()["teams"],
        json!([])
    );
    let mut add = scope.clone();
    add["op"] = json!("team_add");
    add["member"] = json!({"id":"dev","role":"工程师","agent":"codex"});
    add["expected_crew"] = data["team"]["crew"].clone();
    s.request(&add).unwrap();
    add["member"]["id"] = json!("dev2");
    assert!(s.request(&add).is_err());
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["layout"], json!(["dev"]));
    let role = &data["conversations"][0];
    assert_eq!(role["status"], "initializing");
    let t = target(&s.db, role["owner"].as_str().unwrap()).unwrap();
    assert_eq!(t.permission, Permission::Collaboration);
}

#[test]
fn inherited_agent_defaults_do_not_authorize_explicit_bypass_arguments() {
    let check = |agent: &str, args: &[&str]| {
        let member = serde_json::from_value(json!({"agent":agent,"id":"dev","args":args})).unwrap();
        crate::check_permission_args(&member, Permission::Inherit)
    };
    for args in [
        vec!["--dangerously-bypass-approvals-and-sandbox"],
        vec!["--yolo"],
        vec!["--sandbox=danger-full-access"],
        vec!["-sdanger-full-access"],
        vec!["-a", "never"],
        vec!["-anever"],
        vec!["--ask-for-approval=never"],
        vec!["-c", r#"approval_policy = "never""#],
        vec!["-csandbox_mode='danger-full-access'"],
        vec!["--config=profiles.dev.approval_policy='never'"],
        vec!["--config", "bypass_hook_trust=true"],
    ] {
        assert!(check("codex", &args).is_err(), "{args:?}");
    }
    for args in [
        vec!["--dangerously-skip-permissions"],
        vec!["--allow-dangerously-skip-permissions"],
        vec!["--permission-mode=bypassPermissions"],
        vec!["--permission-mode", "bypassPermissions"],
        vec![
            "--settings",
            r#"{"permissions":{"defaultMode":"bypassPermissions"}}"#,
        ],
    ] {
        assert!(check("claude", &args).is_err(), "{args:?}");
    }
    assert!(
        check(
            "codex",
            &[
                "--model",
                "local",
                "--sandbox=read-only",
                "-aon-request",
                "-c",
                "sandbox_mode='workspace-write'",
                "--config=approval_policy='on-request'"
            ]
        )
        .is_ok()
    );
    assert!(
        check(
            "claude",
            &[
                "--settings",
                "config.json",
                "--permission-mode",
                "plan",
                "--mcp-config=local.json"
            ]
        )
        .is_ok()
    );
}

#[test]
fn inherited_bypass_is_rejected_atomically_on_create_add_switch_and_retry() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let unsafe_role = json!({"id":"后端","agent":"claude","role":"开发","args":["--dangerously-skip-permissions"]});
    let safe = json!({"id":"前端","agent":"codex","role":"设计","args":["--model","local"]});
    s.request(
        &json!({"op":"save_crew","crew":{"id":"old","name":"旧配置","members":[safe,unsafe_role]}}),
    )
    .unwrap();
    let templates = s.request(&json!({"op":"templates"})).unwrap();
    let mut create = json!({"op":"team_create","name":"测试","project":s.root,"space":"s",
        "permission":"inherit","template":templates["crews"][0]});
    assert!(s.request(&create).is_err());
    assert_eq!(
        s.request(&json!({"op":"teams","space":"s"})).unwrap()["teams"],
        json!([])
    );
    assert!(prepare(&mut s, true).unwrap().is_none());
    create["template"] = Value::Null;
    let team = s.request(&create).unwrap();
    let scope = json!({"op":"team_snapshot","id":team["id"],"space":"s","project":s.root});
    let empty = s.request(&scope).unwrap();
    let mut add = json!({"op":"team_add","space":"s","id":scope["id"],"project":s.root,
        "expected_crew":empty["team"]["crew"],"member":unsafe_role});
    assert!(s.request(&add).is_err());
    assert_eq!(s.request(&scope).unwrap(), empty);
    add["member"] = safe;
    add["permission"] = json!("collaboration");
    s.request(&add).unwrap();
    let mut f = Roles::default();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let owner = data["conversations"][0]["owner"].as_str().unwrap();
    // Simulate an older app's saved arguments. Existing live routes stay
    // usable, but neither a permission change nor a retry may launch them.
    let mut t = target(&s.db, owner).unwrap();
    let mut m = load(&s.db, &t.mission).unwrap();
    t.member.args = vec!["--yolo".into()];
    m.crew.members[0].args.clone_from(&t.member.args);
    crate::store::save(&s.db, &m).unwrap();
    s.db.execute(
        "UPDATE sessions SET target=? WHERE owner=?",
        rusqlite::params![serde_json::to_string(&t).unwrap(), owner],
    )
    .unwrap();
    let previous = s.request(&scope).unwrap();
    let edit = json!({"op":"team_edit","space":"s","id":scope["id"],"project":s.root,
        "expected_crew":previous["team"]["crew"],"member":"前端","owner":owner,
        "permission":"inherit","confirm_replace":true});
    assert!(s.request(&edit).is_err());
    assert_eq!(s.request(&scope).unwrap(), previous);
    m.role_permissions.clear();
    t.permission = Permission::Inherit;
    crate::store::save(&s.db, &m).unwrap();
    s.db.execute(
        "UPDATE sessions SET target=?,status='exited' WHERE owner=?",
        rusqlite::params![serde_json::to_string(&t).unwrap(), owner],
    )
    .unwrap();
    let exited = s.request(&scope).unwrap();
    assert!(
        s.request(
            &json!({"op":"team_retry","space":"s","id":scope["id"],"project":s.root,
        "member":"前端","owner":owner})
        )
        .is_err()
    );
    assert_eq!(s.request(&scope).unwrap(), exited);
    assert_eq!(f.launched, ["前端"]);
}

#[test]
fn old_pending_bypass_is_failed_before_transport_without_stalling_other_roles() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let data = s.request(&scope).unwrap();
    let owner = data["conversations"][0]["owner"].as_str().unwrap();
    let mut t = target(&s.db, owner).unwrap();
    let mut m = load(&s.db, &t.mission).unwrap();
    // A previous build persisted the launch, but never called Core.
    t.permission = Permission::Inherit;
    t.member.args = vec!["--dangerously-bypass-approvals-and-sandbox".into()];
    m.role_permissions.insert(t.member.id.clone(), t.permission);
    m.crew.members[0].args.clone_from(&t.member.args);
    crate::store::save(&s.db, &m).unwrap();
    s.db.execute(
        "UPDATE sessions SET target=? WHERE owner=?",
        rusqlite::params![serde_json::to_string(&t).unwrap(), owner],
    )
    .unwrap();
    drop(s);
    let mut s = open(dir.path());
    let mut f = Roles::default();
    run(&mut s, &mut f);
    let after = s.request(&scope).unwrap();
    assert_eq!(f.launched, ["后端"]);
    assert_eq!(after["conversations"][0]["status"], "failed");
    assert_eq!(after["conversations"][1]["status"], "idle");
}

#[test]
fn full_access_is_confirmed_for_each_launch_and_survives_retry() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut cmd = json!({"op":"team_create","project":s.root,"space":"s1","name":"权限测试"});
    for mode in [
        json!(null),
        json!("Full"),
        json!(false),
        json!({"full":null}),
        json!("invalid"),
    ] {
        cmd["permission"] = mode;
        assert!(s.request(&cmd).is_err());
    }
    cmd["permission"] = json!("full");
    assert!(s.request(&cmd).is_err());
    cmd["confirm_full"] = json!("true");
    assert!(s.request(&cmd).is_err());
    assert!(
        s.request(&json!({"op":"teams","space":"s1"})).unwrap()["teams"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    cmd["confirm_full"] = json!(true);
    let team = s.request(&cmd).unwrap();
    let scope = json!({"op":"team_snapshot","space":"s1","project":s.root,"id":team["id"]});
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["permission"], "full");
    let mut add = json!({"op":"team_add","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],
        "member":{"id":"前端","role":"开发者","agent":"codex","confirm_full":true}});
    assert!(s.request(&add).is_err());
    add["permission"] = json!("invalid");
    add["confirm_full"] = json!(true);
    assert!(s.request(&add).is_err());
    add["permission"] = json!("full");
    s.request(&add).unwrap();
    let mut f = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut f);
    drop(s);
    let mut s = open(dir.path());
    let data = s.request(&scope).unwrap();
    let owner = data["conversations"][0]["owner"].as_str().unwrap();
    assert_eq!(target(&s.db, owner).unwrap().permission, Permission::Full);
    let mut retry = json!({"op":"team_retry","space":"s1","project":s.root,"id":team["id"],
        "member":"前端","owner":owner});
    assert!(s.request(&retry).is_err());
    retry["confirm_full"] = json!(true);
    s.request(&retry).unwrap();
    f.fail = false;
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let next = data["conversations"][0]["owner"].as_str().unwrap();
    assert_ne!(next, owner);
    assert_eq!(target(&s.db, next).unwrap().permission, Permission::Full);
    let send = json!({"op":"team_chat","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],"recipients":["前端"],"body":"ping"});
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    assert!(f.sent[0].1.contains("mcp__herdr_team__send_message"));
    s.db.execute(
        "UPDATE sessions SET target=json_remove(target,'$.permission') WHERE owner=?",
        [next],
    )
    .unwrap();
    assert!(s.request(&send).is_err());
}

#[test]
fn profile_edit_keeps_the_handle_and_live_route_even_during_a_probe() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let before = s.request(&scope).unwrap();
    let owner = before["conversations"][0]["owner"].as_str().unwrap();
    assert!(before["team"]["crew"]["members"][0].get("avatar").is_none());
    let edit = json!({"op":"team_edit","space":"s1","project":s.root,"id":scope["id"],
        "member":"前端","owner":owner,"expected_crew":before["team"]["crew"],
        "avatar":"preset:fox",
        "display_name":"界面设计","role":"设计师","duty":"交互","prompt":"检查焦点\n检查键盘"});
    for (key, value) in [
        ("owner", json!("stale")),
        ("space", json!("other")),
        ("member", json!("后端")),
        ("display_name", json!("名".repeat(65))),
        ("display_name", json!("bad\nname")),
        ("avatar", json!("preset:../fox")),
        ("avatar", json!(null)),
        ("prompt", json!(null)),
        ("role", json!("  ")),
    ] {
        let mut bad = edit.clone();
        bad[key] = value;
        assert!(s.request(&bad).is_err());
    }
    f.observed = Some("working");
    let probe = prepare(&mut s, true).unwrap().unwrap().run(&mut f);
    assert_eq!(s.request(&edit).unwrap()["replaced"], false);
    assert!(s.request(&edit).is_err()); // stale crew
    probe.commit(&mut s.db).unwrap();
    let role = target(&s.db, owner).unwrap();
    assert_eq!(role.member.id, "前端");
    assert_eq!(role.member.display_name, "界面设计");
    assert_eq!(role.member.avatar, "preset:fox");
    assert_eq!(role.member.role, "设计师");
    assert_eq!(role.member.duty, "交互");
    assert_eq!(role.member.prompt, "检查焦点\n检查键盘");
    assert_eq!(role.terminal, "t1b");
    assert_eq!(role.permission, Permission::Collaboration);
    drop(s);
    let mut s = open(dir.path());
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["owner"], owner);
    let crew = &after["team"]["crew"];
    assert_eq!(crew["members"][0]["display_name"], "界面设计");
    assert_eq!(crew["members"][0]["avatar"], "preset:fox");
    assert_eq!(before["crews"], after["crews"]);
    s.request(
        &json!({"op":"team_chat","space":"s1","project":s.root,"id":scope["id"],
        "expected_crew":crew,"recipients":["前端"],"body":"检查表单"}),
    )
    .unwrap();
    f.observed = None;
    run(&mut s, &mut f);
    assert_eq!(f.launched.len(), 2);
    assert!(f.sent[0].1.contains("@前端 (界面设计 · 设计师)"));
    assert!(f.sent[0].1.contains("检查键盘"));
    assert!(!f.sent[0].1.contains("preset:fox"));
    s.request(&json!({"op":"save_crew","crew":crew})).unwrap();
    let copy = s
        .request(&json!({"op":"copy_crew","crew":crew["id"]}))
        .unwrap();
    let copied = crate::commands::crew(&s.db, copy["id"].as_str().unwrap()).unwrap();
    assert_eq!(copied.members[0].display_name, "界面设计");
    assert_eq!(copied.members[0].avatar, "preset:fox");
    assert_eq!(copied.members[0].id, "前端");
}

#[test]
fn avatar_is_optional_and_can_be_changed_or_reset_without_restarting() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let initial = s.request(&scope).unwrap();
    let owner = initial["conversations"][0]["owner"].as_str().unwrap();
    let mut snapshot = initial.clone();
    for avatar in ["text:前端", "text:👩🏾‍💻", "text:12345678", "preset:owl-2", ""] {
        let result = s
            .request(&json!({"op":"team_edit","space":"s1","project":s.root,
            "id":scope["id"],"member":"前端","owner":owner,"avatar":avatar,
            "expected_crew":snapshot["team"]["crew"]}))
            .unwrap();
        assert_eq!(result["replaced"], false);
        snapshot = s.request(&scope).unwrap();
        let member = &snapshot["team"]["crew"]["members"][0];
        assert_eq!(
            member.get("avatar").and_then(Value::as_str),
            (!avatar.is_empty()).then_some(avatar)
        );
        assert_eq!(target(&s.db, owner).unwrap().member.avatar, avatar);
        assert_eq!(snapshot["conversations"], initial["conversations"]);
    }
    assert_eq!(snapshot, initial);
}

#[test]
fn template_rejects_avatar_paths_urls_and_invalid_text() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    for avatar in [
        "https://example.org/image.png",
        "/tmp/file",
        r"C:\face",
        "preset:",
        "preset:../a",
        "preset:abc.png",
        "preset:abcdefghijklmnopqrstuvwxyz1234567",
        "text:",
        "text:123456789",
        "text:bad\n",
        "text:a b",
        "text:👩\u{202e}a",
        "text:\u{200d}\u{fe0f}",
        "text:../a",
        r"text:C:\a",
        "text:a:b",
    ] {
        let result = s.request(&json!({"op":"save_crew","crew":{"id":"one","name":"Demo",
            "members":[{"id":"dev","agent":"codex","role":"Dev","avatar":avatar}]}}));
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("Invalid role avatar"),
            "{avatar:?}"
        );
    }
    assert_eq!(
        s.request(&json!({"op":"templates"})).unwrap()["crews"],
        json!([])
    );
}

#[test]
fn conflicting_mode_cannot_retire_the_existing_session() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let team = s
        .request(&json!({"op":"team_create","space":"s1","project":s.root,"name":"安全检查"}))
        .unwrap();
    let scope = json!({"op":"team_snapshot","id":team["id"],"space":"s1","project":s.root});
    let data = s.request(&scope).unwrap();
    s.request(
        &json!({"op":"team_add","id":team["id"],"space":"s1","project":s.root,
        "expected_crew":data["team"]["crew"],
        "member":{"id":"前端","agent":"codex","role":"开发","args":["--sandbox","read-only"]}}),
    )
    .unwrap();
    run(&mut s, &mut Roles::default());
    let data = s.request(&scope).unwrap();
    let result=s.request(&json!({"op":"team_edit","id":team["id"],"space":"s1","project":s.root,
        "member":"前端","owner":data["conversations"][0]["owner"],"expected_crew":data["team"]["crew"],
        "permission":"full","confirm_full":true,"confirm_replace":true}));
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("Conflicting role permission")
    );
    assert_eq!(s.request(&scope).unwrap(), data);
}

#[test]
fn team_permission_rolls_back_prior_initializations_if_an_argument_conflicts() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    s.request(
        &json!({"op":"team_add","space":"s1","id":scope["id"],"project":s.root,
        "expected_crew":data["team"]["crew"],"member":{"id":"qa","agent":"codex","role":"测试",
        "args":["--sandbox","read-only"]}}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let before = s.request(&scope).unwrap();
    let err = s.request(&permission_request(&before, "full")).unwrap_err();
    assert!(format!("{err:#}").contains("Conflicting role permission"));
    assert_eq!(s.request(&scope).unwrap(), before);
    let n: i64 =
        s.db.query_row("SELECT count(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
    assert_eq!(n, 3);
}

#[test]
fn manual_idle_check_is_only_valid_for_a_terminal_without_an_activity_signal() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let owner = data["conversations"][0]["owner"].as_str().unwrap();
    let mut req = json!({"op":"team_edit","space":"s1","project":s.root,"id":scope["id"],
        "member":"前端","owner":owner,"expected_crew":data["team"]["crew"],"permission":"inherit",
        "confirm_replace":true,"confirm_idle":true});
    for status in [
        "idle",
        "done",
        "working",
        "waiting_input",
        "waiting_permission",
        "disconnected",
    ] {
        s.db.execute(
            "UPDATE sessions SET status=? WHERE owner=?",
            [status, owner],
        )
        .unwrap();
        assert!(s.request(&req).is_err());
    }
    s.db.execute(
        "UPDATE sessions SET status='unreported' WHERE owner=?",
        [owner],
    )
    .unwrap();
    req["confirm_idle"] = json!(false);
    assert!(s.request(&req).is_err());
    req["confirm_idle"] = json!(true);
    assert_eq!(s.request(&req).unwrap()["replaced"], true);
}

fn permission_request(data: &Value, level: &str) -> Value {
    let team = &data["team"];
    let roles = team["crew"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let r = data["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["member"] == m["id"])
                .unwrap();
            json!({"member":r["member"],"owner":r["owner"],"permission":r["permission"],
            "expected_status":r["status"]})
        })
        .collect::<Vec<_>>();
    json!({"op":"team_permission","operation_id":"all","space":team["space"],"project":team["project"],
        "id":team["id"],"expected_crew":team["crew"],"roles":roles,"expected_permission":team["permission"],
        "permission":level,"confirm_replace":true,"confirm_resume":true,"confirm_full":level=="full"})
}

#[test]
fn claude_permission_restart_preserves_the_child_uuid_and_never_replays_the_stop() {
    use std::time::{Duration, Instant};
    let dir = TempDir::new().unwrap();
    let rt = crate::Runtime::start_teams(dir.path().into(), Roles::default()).unwrap();
    let parent = uuid::Uuid::new_v4().to_string();
    rt.request(
        json!({"op":"save_crew","crew":{"id":"pair","name":"两人","members":[
            {"id":"前端","agent":"codex","role":"开发"},
            {"id":"后端","agent":"claude","role":"审阅"}
        ]}}),
    )
    .unwrap();
    let template = rt.request(json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let team = rt
        .request(json!({"op":"team_create","space":"s","project":dir.path(),
        "name":"测试","template":template,"sources":{"后端":{"mode":"fork","id":parent}}}))
        .unwrap();
    let scope = json!({"op":"team_snapshot","space":"s","project":dir.path(),"id":team["id"]});
    let wait = || {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let data = rt.request(scope.clone()).unwrap();
            if data["conversations"]
                .as_array()
                .unwrap()
                .iter()
                .all(|r| r["status"] == "idle")
            {
                return data;
            }
            assert!(Instant::now() < until, "timeout: {data}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let before = wait();
    let claude = &before["conversations"][1];
    let child = claude["session"].as_str().unwrap();
    assert_ne!(child, parent);
    let req = permission_request(&before, "full");
    let probe = |t: &Target| Ok(Probe::Live(receipt(t)));
    for key in [
        "confirm_full",
        "confirm_resume",
        "operation_id",
        "expected_crew",
    ] {
        let mut bad = req.clone();
        bad[key] = Value::Null;
        assert!(
            rt.request_with_restart(bad, probe, |_, _| panic!("no stop without {key}"))
                .is_err()
        );
    }
    for failure in ["missing history", "busy", "changed session"] {
        assert!(
            rt.request_with_restart(
                req.clone(),
                |t| {
                    if t.member.agent != "claude" {
                        return probe(t);
                    }
                    match failure {
                        "busy" => Ok(Probe::Live(Receipt {
                            status: "working".into(),
                            ..receipt(t)
                        })),
                        "changed session" => Ok(Probe::Live(Receipt {
                            session: parent.clone(),
                            ..receipt(t)
                        })),
                        _ => Err(failure.into()),
                    }
                },
                |_, _| panic!("no stop when {failure}")
            )
            .is_err()
        );
    }
    assert_eq!(rt.request(scope.clone()).unwrap(), before);
    let mut stops = 0;
    let applied = rt
        .request_with_restart(req.clone(), probe, |t, status| {
            assert_eq!(t.session, child);
            assert_eq!(t.terminal, "t2");
            assert_eq!(t.ownership, claude["owner"]);
            assert_eq!(status, "idle");
            let staged = rt.request(scope.clone()).unwrap();
            assert_eq!(staged["team"]["permission"], "collaboration");
            assert_eq!(staged["conversations"][1]["status"], "stopping");
            assert!(
                rt.request_with_restart(req.clone(), probe, |_, _| panic!("duplicate stop"))
                    .is_err()
            );
            stops += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(stops, 1);
    assert_eq!(applied["replaced"], json!(["前端", "后端"]));
    assert_eq!(rt.request(req).unwrap(), applied);
    let after = wait();
    let current = &after["conversations"][1];
    assert_eq!(current["session"], child);
    assert_eq!(current["permission"], "full");
    assert_ne!(current["owner"], claude["owner"]);
    let edit = json!({"op":"team_edit","space":"s","project":dir.path(),"id":team["id"],
        "member":"后端","expected_crew":template,"owner":current["owner"],
        "expected_status":"idle","permission":"inherit","operation_id":"switch-back",
        "confirm_replace":true,"confirm_resume":true});
    rt.request_with_restart(edit, probe, |t, _| {
        assert_eq!(t.session, child);
        assert_eq!(t.source.as_ref().unwrap().mode, crate::SourceMode::Resume);
        assert_eq!(t.source.as_ref().unwrap().id, child);
        Ok(())
    })
    .unwrap();
    let restored = wait();
    assert_eq!(restored["conversations"][1]["session"], child);
    assert_eq!(restored["conversations"][1]["permission"], "inherit");
    rt.shutdown();
    let mut s = open(dir.path());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][1]["session"],
        child
    );
    assert_eq!(
        s.db.query_row(
            "SELECT COUNT(*) FROM messages WHERE kind='message'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[test]
fn partial_claude_stop_failure_retains_the_roster_permissions_and_conversation_ids() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    s.request(
        &json!({"op":"save_crew","crew":{"id":"two","name":"A","members":[
            {"id":"前端","agent":"claude","role":"Dev"},{"id":"后端","agent":"claude","role":"QA"}
        ]}}),
    )
    .unwrap();
    let crew = s.request(&json!({"op":"templates"})).unwrap()["crews"][0].clone();
    let team = s
        .request(&json!({"op":"team_create","name":"test","space":"s1",
        "project":s.root,"template":crew}))
        .unwrap();
    let scope = json!({"op":"team_snapshot","space":"s1","project":s.root,"id":team["id"]});
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let before = s.request(&scope).unwrap();
    let req = permission_request(&before, "full");
    drop(s);
    let rt = crate::Runtime::start_teams(dir.path().into(), f).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while rt.request(scope.clone()).unwrap()["conversations"] != before["conversations"] {
        assert!(std::time::Instant::now() < until);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let err = rt
        .request_with_restart(
            req.clone(),
            |t| Ok(Probe::Live(receipt(t))),
            |t, _| {
                if t.member.id == "后端" {
                    Err("unknown exit".into())
                } else {
                    Ok(())
                }
            },
        )
        .unwrap_err();
    assert!(err.contains("unknown exit"));
    let data = rt.request(scope.clone()).unwrap();
    assert_eq!(data["team"], before["team"]);
    assert_eq!(data["conversations"][0]["status"], "exited");
    for i in 0..2 {
        for key in ["session", "owner", "permission"] {
            assert_eq!(
                data["conversations"][i][key],
                before["conversations"][i][key]
            );
        }
    }
    assert!(
        rt.request_with_restart(
            req,
            |t| Ok(Probe::Live(receipt(t))),
            |_, _| panic!("repeat stop")
        )
        .is_err()
    );
    rt.shutdown();
    let mut s = open(dir.path());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["status"],
        "exited"
    );
    assert_eq!(
        s.db.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn claude_interrupted_permission_change_never_relaunches_or_repeats_a_stop() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let before = s.request(&scope).unwrap();
    let original = &before["conversations"][1];
    let req = permission_request(&before, "full");
    let role = target(&s.db, original["owner"].as_str().unwrap()).unwrap();
    s.request_phase(
        &req,
        crate::permission_restart::Phase::Prepare(&[(role, "idle")]),
    )
    .unwrap();
    drop(s); // no terminal outcome
    let mut s = open(dir.path());
    let after = s.request(&scope).unwrap();
    assert_eq!(after["team"]["permission"], "collaboration");
    assert_eq!(after["conversations"][1]["owner"], original["owner"]);
    assert_eq!(after["conversations"][1]["status"], "disconnected");
    for _ in 0..2 {
        run(&mut s, &mut f);
    }
    assert_eq!(s.request(&scope).unwrap(), before);
    assert!(
        s.request(&req)
            .unwrap_err()
            .to_string()
            .contains("Check terminal status")
    );
    assert_eq!(f.launched.len(), 2);
    assert!(f.sent.is_empty());
}

#[test]
fn claude_failed_launch_only_saves_permissions_and_exited_roles_require_an_original_id() {
    for status in ["failed", "exited"] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        let scope = create(&mut s);
        let mut f = Roles::default();
        run(&mut s, &mut f);
        run(&mut s, &mut f);
        let initial = s.request(&scope).unwrap();
        let role = &initial["conversations"][1];
        let owner = role["owner"].as_str().unwrap();
        let original = target(&s.db, owner).unwrap();
        s.db.execute(
            "UPDATE sessions SET status=?,checked=0,
            target=json_set(target,'$.session','','$.terminal','') WHERE owner=?",
            [status, owner],
        )
        .unwrap();
        let data = s.request(&scope).unwrap();
        let req = permission_request(&data, "full");
        if status == "failed" {
            let result = s.request(&req).unwrap();
            assert_eq!(result["replaced"], json!(["前端"]));
            let unchanged = target(&s.db, owner).unwrap();
            assert!(unchanged.terminal.is_empty() && unchanged.session.is_empty());
            assert_eq!(unchanged.permission, Permission::Full);
            assert_eq!(
                s.request(&scope).unwrap()["conversations"][0]["status"],
                "failed"
            );
        } else {
            assert!(s.request(&req).is_err());
            assert_eq!(s.request(&scope).unwrap(), data);
            s.db.execute(
                "UPDATE sessions SET target=? WHERE owner=?",
                rusqlite::params![serde_json::to_string(&original).unwrap(), owner],
            )
            .unwrap();
            s.request(&req).unwrap();
            run(&mut s, &mut f);
            run(&mut s, &mut f);
            let after = s.request(&scope).unwrap();
            assert_eq!(after["conversations"][1]["session"], original.session);
            assert_eq!(after["conversations"][1]["permission"], "full");
        }
    }
}

#[test]
fn stopped_role_keeps_its_slot_during_permission_changes_and_skips_broadcasts() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut roles = Roles::default();
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let initial = s.request(&scope).unwrap();
    let owner = initial["conversations"][0]["owner"].as_str().unwrap();
    s.db.execute(
        "UPDATE sessions SET status='closed',checked=0 WHERE owner=?",
        [owner],
    )
    .unwrap();
    let before = s.request(&scope).unwrap();
    let mut chat = scope.clone();
    chat["op"] = json!("team_chat");
    chat["expected_crew"] = before["team"]["crew"].clone();
    chat["recipients"] = json!(["后端", "前端"]);
    chat["body"] = json!("ping");
    assert!(s.request(&chat).is_err());
    chat["recipients"] = json!(["*"]);
    s.request(&chat).unwrap();
    run(&mut s, &mut roles);
    assert_eq!(roles.sent.len(), 1);
    assert_eq!(roles.sent[0].0, "后端");
    let changed = s.request(&permission_request(&before, "inherit")).unwrap();
    assert_eq!(changed["replaced"], json!(["后端"]));
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["owner"], owner);
    assert_eq!(after["conversations"][0]["status"], "offline");
    assert_eq!(after["conversations"][0]["closed"], true);
    assert_eq!(after["conversations"][0]["permission"], "inherit");
    assert_eq!(after["team"]["layout"], initial["team"]["layout"]);
    let list = s
        .request(&json!({"op":"teams","space":"s1","project":s.root,"roles":true}))
        .unwrap();
    assert_eq!(list["teams"][0]["roles"][0]["status"], "offline");
    assert_eq!(list["teams"][0]["roles"][0]["terminal"], "");
}

#[test]
fn team_permission_sets_the_default_even_when_empty_and_new_roles_inherit_it() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let team = s
        .request(&json!({"op":"team_create","space":"s","project":s.root,"name":"空队"}))
        .unwrap();
    let scope = json!({"op":"team_snapshot","space":"s","project":s.root,"id":team["id"]});
    let mut req = permission_request(&s.request(&scope).unwrap(), "full");
    req["confirm_full"] = json!(false);
    assert!(s.request(&req).is_err());
    req["confirm_full"] = json!(true);
    assert_eq!(s.request(&req).unwrap()["replaced"], json!([]));
    drop(s);
    let mut s = open(home.path());
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["permission"], "full");
    let mut add = json!({"op":"team_add","space":"s","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],"member":{"id":"dev","role":"开发","agent":"codex"}});
    assert!(s.request(&add).is_err());
    add["confirm_full"] = json!(true);
    s.request(&add).unwrap();
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["permission"],
        "full"
    );
}

#[test]
fn team_permission_reapplies_default_without_disturbing_a_matching_active_role() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let initial = s.request(&scope).unwrap();
    s.request(&json!({"op":"team_edit","space":"s1","id":scope["id"],"project":s.root,
        "expected_crew":initial["team"]["crew"],"member":"前端","owner":initial["conversations"][0]["owner"],
        "permission":"inherit","confirm_replace":true})).unwrap();
    run(&mut s, &mut f);
    s.db.execute(
        "UPDATE sessions SET status='working' WHERE member='后端'",
        [],
    )
    .unwrap();
    let before = s.request(&scope).unwrap();
    let req = permission_request(&before, "collaboration");
    assert_eq!(req["roles"][0]["permission"], "inherit");
    let result = s.request(&req).unwrap();
    assert_eq!(result["replaced"], json!(["前端"]));
    assert_eq!(s.request(&req).unwrap(), result);
    run(&mut s, &mut f);
    assert_eq!(f.launched.len(), 4);
    assert!(f.sent.is_empty());
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0], before["conversations"][0]);
    assert_eq!(after["conversations"][1]["permission"], "collaboration");
    assert_ne!(
        after["conversations"][1]["owner"],
        before["conversations"][1]["owner"]
    );
    assert!(
        load(&s.db, scope["id"].as_str().unwrap())
            .unwrap()
            .role_permissions
            .is_empty()
    );
    let review = s
        .request(&json!({"op":"teams","roles":true,"space":"s1","delete_review":scope["id"]}))
        .unwrap();
    assert_eq!(review["teams"][0]["prior_tools"], true);
    observe_exits(&mut s, &scope);
    s.request(&deletion(&scope)).unwrap();
    let stored: String =
        s.db.query_row("SELECT request FROM operations WHERE id='all'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(stored, "{}");
}

#[test]
fn team_permission_rejects_stale_or_partial_consent_and_rolls_back_if_last_role_is_busy() {
    let home = TempDir::new().unwrap();
    let mut s = open(home.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let before = s.request(&scope).unwrap();
    let req = permission_request(&before, "full");
    for key in [
        "space",
        "project",
        "expected_permission",
        "expected_crew",
        "permission",
        "confirm_replace",
        "confirm_full",
    ] {
        let mut bad = req.clone();
        bad[key] = Value::Null;
        assert!(s.request(&bad).is_err(), "{key}");
    }
    for key in ["member", "owner", "permission", "expected_status"] {
        let mut bad = req.clone();
        bad["roles"][1][key] = json!("stale");
        assert!(s.request(&bad).is_err(), "{key}");
    }
    let mut partial = req.clone();
    partial["roles"].as_array_mut().unwrap().pop();
    assert!(s.request(&partial).is_err());
    assert_eq!(s.request(&scope).unwrap(), before);
    for status in [
        "waiting_permission",
        "working",
        "disconnected",
        "unreported",
    ] {
        s.db.execute("UPDATE sessions SET status=? WHERE member='后端'", [status])
            .unwrap();
        let snapshot = s.request(&scope).unwrap();
        let mut changed = permission_request(&snapshot, "full");
        assert!(s.request(&changed).is_err());
        assert_eq!(s.request(&scope).unwrap(), snapshot);
        if status == "unreported" {
            changed["roles"][1]["confirm_idle"] = json!(true);
            assert_eq!(
                s.request(&changed).unwrap()["replaced"],
                json!(["前端", "后端"])
            );
        }
    }
}

#[test]
fn permission_change_requires_consent_and_an_idle_drained_role() {
    check_drained_role("idle", "done");
    check_drained_role("done", "idle");
}

fn check_drained_role(reviewed: &str, changed: &str) {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut f = Roles::default();
    let (scope, note, ack) = waiting_turn(&mut s, &mut f, false);
    let data = s.request(&scope).unwrap();
    let owner = note["owner"].as_str().unwrap();
    let mut edit = json!({"op":"team_edit","space":"s1","project":s.root,"id":scope["id"],
        "member":"前端","owner":owner,"expected_crew":data["team"]["crew"],"permission":"full",
        "operation_id":"change-mode","confirm_replace":true,"confirm_full":true,"expected_status":reviewed});
    s.db.execute(
        "UPDATE sessions SET status=? WHERE owner=?",
        [reviewed, owner],
    )
    .unwrap();
    for state in ["pending", "delivering", "written", "uncertain"] {
        s.db.execute(
            "UPDATE messages SET state=? WHERE id=?",
            [state, note["id"].as_str().unwrap()],
        )
        .unwrap();
        assert!(s.request(&edit).is_err());
        let snapshot = s.request(&scope).unwrap();
        assert!(s.request(&permission_request(&snapshot, "full")).is_err());
    }
    s.request(&ack).unwrap();
    let question = crate::store::post(
        &s.db,
        crate::store::Post {
            mission: scope["id"].as_str().unwrap(),
            task: "@team",
            owner,
            kind: "team_question",
            sender: "前端",
            recipient: "user",
            body: r#"[{"question":"请选择","options":[],"custom":true,"multi":false}]"#,
            reply: "",
            state: "open",
        },
    )
    .unwrap();
    assert!(s.request(&edit).is_err());
    s.db.execute(
        "UPDATE messages SET state='answered' WHERE id=?",
        [question],
    )
    .unwrap();
    for status in [
        changed,
        "exited",
        "failed",
        "working",
        "waiting_permission",
        "waiting_input",
        "disconnected",
        "initializing",
    ] {
        s.db.execute(
            "UPDATE sessions SET status=? WHERE owner=?",
            [status, owner],
        )
        .unwrap();
        assert!(s.request(&edit).is_err());
    }
    s.db.execute(
        "UPDATE sessions SET status=? WHERE owner=?",
        [reviewed, owner],
    )
    .unwrap();
    for key in ["confirm_replace", "confirm_full"] {
        let mut bad = edit.clone();
        bad[key] = json!(false);
        assert!(s.request(&bad).is_err());
    }
    let probe = prepare(&mut s, true).unwrap().unwrap().run(&mut f);
    let result = s.request(&edit).unwrap();
    assert_eq!(result["replaced"], true);
    assert_eq!(s.request(&edit).unwrap(), result);
    edit["operation_id"] = json!("another-edit");
    assert!(s.request(&edit).is_err());
    probe.commit(&mut s.db).unwrap();
    let old = target(&s.db, owner).unwrap();
    assert_eq!(old.terminal, "t1b");
    assert_eq!(old.permission, Permission::Collaboration);
    assert!(
        crate::teams::validate_route(&s.db, &load(&s.db, &old.mission).unwrap(), &old).is_err()
    );
    f.fail = true;
    run(&mut s, &mut f);
    let snapshot = s.request(&scope).unwrap();
    assert_eq!(snapshot["team"]["permission"], "collaboration");
    let roles = snapshot["conversations"].as_array().unwrap();
    assert_eq!(roles.len(), 2);
    assert_eq!(roles[0], data["conversations"][1]);
    assert_eq!(roles[1]["permission"], "full");
    assert_eq!(roles[1]["status"], "failed");
    let mut retry = json!({"op":"team_retry","space":"s1","project":s.root,"id":scope["id"],
        "member":"前端","owner":roles[1]["owner"]});
    assert!(s.request(&retry).is_err());
    retry["confirm_full"] = json!(true);
    s.request(&retry).unwrap();
    f.fail = false;
    run(&mut s, &mut f);
    let snapshot = s.request(&scope).unwrap();
    let renewed = &snapshot["conversations"][1];
    assert_eq!(renewed["permission"], "full");
    assert_ne!(renewed["owner"], roles[1]["owner"]);
    assert_ne!(renewed["owner"], owner);
    assert_eq!(f.sent.len(), 1);
    assert_eq!(
        crate::store::message(&s.db, note["id"].as_str().unwrap()).unwrap()["state"],
        "cancelled"
    );
}

#[test]
fn an_added_role_can_use_mcp_while_the_team_default_remains_inherit() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let team = s
        .request(
            &json!({"op":"team_create","space":"s1","project":s.root,"name":"混合",
        "permission":"inherit"}),
        )
        .unwrap();
    let scope = json!({"op":"team_snapshot","space":"s1","project":s.root,"id":team["id"]});
    let data = s.request(&scope).unwrap();
    let mut add = json!({"op":"team_add","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],"permission":"full",
        "member":{"id":"前端","agent":"codex","role":"开发"}});
    assert!(s.request(&add).is_err());
    add["permission"] = json!("collaboration");
    s.request(&add).unwrap();
    drop(s);
    let mut s = open(dir.path());
    let mut f = Roles::default();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["permission"], "inherit");
    assert_eq!(data["conversations"][0]["permission"], "collaboration");
    assert!(
        data["team"]["crew"]["members"][0]
            .get("permission")
            .is_none()
    );
    s.request(
        &json!({"op":"team_chat","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],"body":"ping","recipients":["前端"]}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let note = &data["feed"][0];
    let report = json!({"id":"mcp-reply","message":note["id"],"route":note["owner"],
        "member":"前端","kind":"message","to":"user","body":"pong","mcp_team":team["id"]});
    std::fs::write(s.root.join("spool/reply.json"), report.to_string()).unwrap();
    crate::inbox::import(&mut s.db, &s.root).unwrap();
    assert_eq!(s.request(&scope).unwrap()["feed"][0]["body"], "pong");
}

#[test]
fn templates_cannot_grant_permissions_and_old_records_keep_the_cli_reporter() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    s.request(
        &json!({"op":"save_crew","crew":{"id":"sample","name":"模板","permission":"full",
        "members":[{"id":"前端","role":"开发","agent":"codex","permission":"full"}]}}),
    )
    .unwrap();
    let data = s.request(&json!({"op":"templates"})).unwrap();
    let crew = &data["crews"][0];
    assert!(crew.get("permission").is_none());
    assert!(crew["members"][0].get("permission").is_none());
    let team = s
        .request(
            &json!({"op":"team_create","space":"s1","project":s.root,"name":"旧小队",
        "template":crew}),
        )
        .unwrap();
    // Simulate a pre-permission SQLite file with an outstanding launch.
    s.db.execute(
        "UPDATE missions SET doc=json_remove(doc,'$.permission')",
        [],
    )
    .unwrap();
    s.db.execute(
        "UPDATE sessions SET target=json_remove(target,'$.permission')",
        [],
    )
    .unwrap();
    drop(s);
    let mut s = open(dir.path());
    let scope = json!({"op":"team_snapshot","space":"s1","project":s.root,"id":team["id"]});
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["permission"], "inherit");
    let mut f = Roles::default();
    run(&mut s, &mut f);
    s.request(
        &json!({"op":"team_add","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],
        "member":{"id":"后端","agent":"claude","role":"开发","permission":"full"}}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    for role in data["conversations"].as_array().unwrap() {
        let t = target(&s.db, role["owner"].as_str().unwrap()).unwrap();
        assert_eq!(t.permission, Permission::Inherit);
    }
    s.request(
        &json!({"op":"team_chat","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":data["team"]["crew"],"recipients":["*"],"body":"ping"}),
    )
    .unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let prompt = &f.sent[0].1;
    let key = prompt
        .split_once("--message ")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    assert!(prompt.contains(&format!(
        "--member 前端 --id reply-{key} message 'text' --to user"
    )));
    assert!(
        f.sent[1]
            .1
            .contains("--member 后端 message 'text' --to user")
    );
    assert!(
        f.sent
            .iter()
            .all(|(_, p)| p.contains("herdr-cn-report") && !p.contains("mcp__herdr_team"))
    );
}

#[test]
fn mixed_initialization_is_prompt_free_and_only_the_failed_role_can_be_retried() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let team = s.request(&scope).unwrap()["team"].clone();
    let layout = json!([{"axis":"row","a":"后端","b":"前端"}]);
    s.request(
        &json!({"op":"team_layout","space":"s1","project":s.root,"id":team["id"],
        "expected_crew":team["crew"],"expected_layout":team["layout"],"layout":layout}),
    )
    .unwrap();
    let mut f = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    assert!(f.sent.is_empty());
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["layout"], layout);
    let roles = &data["conversations"];
    assert_eq!(roles[0]["status"], "failed");
    assert_eq!(roles[0]["error"], "Bad path");
    assert_eq!(roles[0]["retryable"], true);
    assert_eq!(roles[1]["status"], "idle");
    assert_eq!(roles[1]["terminal"], "t2");
    assert_eq!(roles[1]["retryable"], false);
    assert!(
        data["feed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] != "initialize")
    );
    let mut retry = scope.clone();
    retry["op"] = json!("team_retry");
    retry["member"] = roles[1]["member"].clone();
    assert!(s.request(&retry).is_err());
    retry["member"] = roles[0]["member"].clone();
    retry["owner"] = json!("stale");
    assert!(s.request(&retry).is_err());
    retry["owner"] = roles[0]["owner"].clone();
    s.request(&retry).unwrap();
    assert!(s.request(&retry).is_err());
    f.fail = false;
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端", "前端"]);
    assert!(f.sent.is_empty());
    let now = s.request(&scope).unwrap();
    assert_eq!(now["team"]["layout"], layout);
    assert_eq!(now["conversations"].as_array().unwrap().len(), 2);
    let snapshot = now["conversations"].as_array().unwrap();
    assert!(snapshot.iter().any(|r| r == &roles[1]));
    assert!(snapshot.iter().any(|r| r["member"] == "前端"
        && r["status"] == "idle"
        && r["owner"] != roles[0]["owner"]));
    let stale = target(&s.db, roles[0]["owner"].as_str().unwrap()).unwrap();
    assert!(
        crate::teams::validate_route(&s.db, &load(&s.db, &stale.mission).unwrap(), &stale).is_err()
    );
}

#[test]
fn lost_initialize_receipt_is_reconciled_by_probe_only() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    let action = prepare(&mut s, true).unwrap().unwrap();
    assert!(matches!(action, Action::Initialize { .. }));
    drop(action.run(&mut f));
    drop(s);
    let mut s = open(dir.path());
    let first = s.request(&scope).unwrap();
    assert_eq!(first["conversations"][0]["status"], "uncertain");
    assert_eq!(first["conversations"][0]["retryable"], false);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    run(&mut s, &mut f);
    assert_eq!(f.launched, ["前端", "后端"]);
    assert!(f.sent.is_empty());
    assert_eq!(
        s.request(&scope).unwrap()["conversations"][0]["terminal"],
        "t1b"
    );
    drop(s);
    let mut s = open(dir.path());
    let before = s.request(&scope).unwrap();
    assert!(
        before["conversations"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["terminal"] == "")
    );
    f.offline = true;
    run(&mut s, &mut f);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][0]["status"], "disconnected");
    assert_eq!(after["conversations"][0]["retryable"], false);
    f.offline = false;
    f.exited = true;
    run(&mut s, &mut f);
    let after = s.request(&scope).unwrap();
    assert_eq!(after["conversations"][1]["status"], "exited");
    assert_eq!(after["conversations"][1]["retryable"], true);
    assert_eq!(f.launched, ["前端", "后端"]);
}

#[test]
fn old_rejected_launch_recovers_from_a_verified_record_without_a_second_launch() {
    for exited in [false, true] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        let scope = create(&mut s);
        let mut f = Roles {
            lose_launch_address: true,
            ..Default::default()
        };
        run(&mut s, &mut f);
        run(&mut s, &mut f);
        drop(s);
        let mut s = open(dir.path());
        let before = s.request(&scope).unwrap();
        let role = &before["conversations"][0];
        assert_eq!(role["status"], "uncertain");
        let old_error = &before["feed"][0];
        assert_eq!(old_error["kind"], "error");
        let retry = json!({"op":"team_retry","project":scope["project"],"space":scope["space"],
            "id":scope["id"],"member":role["member"],"owner":role["owner"]});
        assert!(s.request(&retry).is_err());
        f.exited = exited;
        run(&mut s, &mut f);
        let snap = s.request(&scope).unwrap();
        let recovered = &snap["conversations"][0];
        let recovery = "@前端 · 已找回原角色终端 / Original role terminal recovered";
        assert!(snap["feed"].as_array().unwrap().contains(old_error));
        assert_eq!(role["owner"], recovered["owner"]);
        assert_eq!(recovered["retryable"], exited);
        assert_eq!(f.launched, ["前端", "后端"]);
        assert!(f.sent.is_empty());
        if exited {
            assert_eq!(recovered["status"], "exited");
            assert_eq!(recovered["terminal"], "");
            assert_eq!(recovered["needs_new"], true);
            assert_ne!(snap["feed"][0]["body"], recovery);
            assert!(s.request(&retry).is_err());
            let mut retry = retry;
            retry["confirm_new"] = json!(true);
            s.request(&retry).unwrap();
            assert!(s.request(&retry).is_err());
            f.lose_launch_address = false;
            run(&mut s, &mut f);
            assert_eq!(f.launched, ["前端", "后端", "前端"]);
        } else {
            assert_eq!(recovered["status"], "idle");
            assert_eq!(recovered["terminal"], "t1b");
            assert_eq!(recovered["error"], "");
            assert_eq!(snap["feed"][0]["kind"], "event");
            assert_eq!(snap["feed"][0]["body"], recovery);
            assert!(s.request(&retry).is_err());
            // A normal role check, another app restart, and further polling
            // must not report a second recovery.
            run(&mut s, &mut f);
            drop(s);
            let mut s = open(dir.path());
            run(&mut s, &mut f);
            run(&mut s, &mut f);
            assert_eq!(s.request(&scope).unwrap()["feed"], snap["feed"]);
            s.request(&json!({"op":"team_chat","project":scope["project"],"space":scope["space"],
                "id":scope["id"],"expected_crew":snap["team"]["crew"],"recipients":["前端"],"body":"hello"})).unwrap();
            run(&mut s, &mut f);
            assert_eq!(f.sent.len(), 1);
            assert_eq!(f.launched, ["前端", "后端"]);
        }
    }
}

#[test]
fn online_resumes_the_verified_child_only_and_keeps_it_after_a_launch_failure() {
    use crate::{SessionSource, SourceMode, team_lifecycle::relaunch_source};
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut roles = Roles::default();
    run(&mut s, &mut roles);
    run(&mut s, &mut roles);
    let initial = s.request(&scope).unwrap();
    let owner = initial["conversations"][0]["owner"].as_str().unwrap();
    let mut t = target(&s.db, owner).unwrap();
    let mut online = scope.clone();
    online["op"] = json!("team_online");
    online["member"] = json!("前端");
    online["owner"] = json!(owner);
    online["expected_status"] = json!("offline");
    let parent = uuid::Uuid::new_v4().to_string();
    let child = uuid::Uuid::new_v4().to_string();
    let resume = SessionSource {
        mode: SourceMode::Resume,
        id: child.clone(),
    };
    t.session = child.clone();
    assert_eq!(relaunch_source(&t, &online).unwrap().unwrap(), resume);
    t.source = Some(resume.clone());
    assert_eq!(relaunch_source(&t, &online).unwrap().unwrap(), resume);
    t.source = Some(SessionSource {
        mode: SourceMode::Fork,
        id: parent.clone(),
    });
    t.session = parent;
    assert!(relaunch_source(&t, &online).is_err());
    t.session.clear();
    assert!(relaunch_source(&t, &online).is_err());
    online["confirm_new"] = json!(true);
    assert_eq!(relaunch_source(&t, &online).unwrap(), None);
    t.session = child;
    s.db.execute(
        "UPDATE sessions SET status='offline', checked=0,target=? WHERE owner=?",
        rusqlite::params![serde_json::to_string(&t).unwrap(), owner],
    )
    .unwrap();
    s.request(&online).unwrap();
    let launched = s.request(&scope).unwrap();
    let next = launched["conversations"][1]["owner"].as_str().unwrap();
    assert_eq!(target(&s.db, next).unwrap().source.as_ref(), Some(&resume));
    roles.fail = true;
    run(&mut s, &mut roles);
    let failed = s.request(&scope).unwrap();
    assert_eq!(failed["conversations"][1]["status"], "failed");
    assert_eq!(failed["conversations"][1]["needs_new"], false);
    online["expected_status"] = json!("failed");
    online["owner"] = json!(next);
    s.request(&online).unwrap();
    let retried = s.request(&scope).unwrap();
    let next = retried["conversations"][1]["owner"].as_str().unwrap();
    assert_eq!(target(&s.db, next).unwrap().source.as_ref(), Some(&resume));
}

#[test]
fn scoped_chat_validates_all_recipients_and_team_ack_does_not_resend() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let mut send = scope.clone();
    send["op"] = json!("team_chat");
    let body = "测试\n第二行\t\"中文\" '单引号' $()";
    send["body"] = json!(body);
    send["expected_crew"] = s.request(&scope).unwrap()["team"]["crew"].clone();
    for targets in [
        json!([]),
        json!(["前端", "前端"]),
        json!(["*", "后端"]),
        json!(["前端", "陌生人"]),
    ] {
        send["recipients"] = targets;
        assert!(s.request(&send).is_err());
    }
    send["recipients"] = json!(["*"]);
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert_eq!(f.sent[0].0, "前端");
    assert_eq!(f.sent[1].0, "后端");
    let data = s.request(&scope).unwrap();
    assert_eq!(data["team"]["permission"], "collaboration");
    for (member, prompt) in &f.sent {
        let note = data["feed"]
            .as_array()
            .unwrap()
            .iter()
            .find(|note| note["recipient"] == member.as_str())
            .unwrap();
        assert!(prompt.contains(&format!("message_id={}", note["id"])));
        assert!(prompt.contains("mcp__herdr_team__send_message"));
        assert!(prompt.contains("to=\"user\""));
        assert!(prompt.contains("body (plain text)"));
        assert!(!prompt.contains("herdr-cn-report"));
        assert!(!prompt.contains(note["owner"].as_str().unwrap()));
        assert_eq!(prompt.contains("herdr_team.send_message"), member == "前端");
    }
    let prompt = &f.sent[0].1;
    if cfg!(windows) {
        assert!(!prompt.contains(['\n', '\t']));
        assert!(prompt.contains(&format!(r#""body":{}"#, json!(body))));
    } else {
        assert!(prompt.contains(&format!("From @user:\n{body}")));
    }
    assert!(f.sent[0].1.contains("@后端"));
    assert_eq!(data["feed"].as_array().unwrap().len(), 3);
    assert_eq!(data["feed"][0]["state"], "processed");
    send["recipients"] = json!(["后端"]);
    f.lose_receipt = true;
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent[2].0, "后端");
    let lost = s.request(&scope).unwrap();
    assert_eq!(lost["feed"][0]["state"], "uncertain");
    assert!(s.request(&send).is_err());
    let mut ack = scope.clone();
    ack["op"] = json!("team_ack");
    ack["message"] = lost["feed"][0]["id"].clone();
    s.request(&ack).unwrap();
    assert!(s.request(&ack).is_err());
    assert_eq!(s.request(&scope).unwrap()["feed"][0]["state"], "cancelled");
    assert_eq!(f.sent.len(), 3);
    f.lose_receipt = false;
    send["body"] = json!("下条消息");
    s.request(&send).unwrap();
    run(&mut s, &mut f);
    assert!(f.sent[3].1.contains("下条消息"));
}
#[test]
fn directed_tool_handoff_uses_its_own_message_id_without_echoing_the_user_reply() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    s.request(
        &json!({"op":"team_chat","space":"s1","project":s.root,"id":scope["id"],
            "expected_crew":crew,"body":"请同步给后端并回复我","recipients":["前端"]}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let note = &data["feed"][0];
    let owner = note["owner"].as_str().unwrap();
    // A valid incoming ID copied from another route cannot inject a reply
    // or consume the real sender's idempotency key.
    for field in ["mcp_team", "route", "member"] {
        let mut bad = json!({"id":format!("mcp:{owner}:user"),"message":note["id"],
            "route":owner,"member":"前端","mcp_team":scope["id"],"kind":"message",
            "to":"user","body":"拒绝跨队消息"});
        bad[field] = json!("other");
        std::fs::write(s.root.join("spool/wrong.json"), bad.to_string()).unwrap();
        crate::inbox::import(&mut s.db, &s.root).unwrap();
        assert_eq!(s.request(&scope).unwrap()["feed"], data["feed"]);
    }
    for to in ["user", "后端"] {
        let report = json!({"id":format!("mcp:{owner}:{to}"),"message":note["id"],
            "route":owner,"member":"前端","mcp_team":scope["id"],"kind":"message",
            "to":to,"body":format!("致 {to}")});
        for _ in 0..2 {
            std::fs::write(s.root.join("spool/role.json"), report.to_string()).unwrap();
            crate::inbox::import(&mut s.db, &s.root).unwrap();
        }
    }
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["feed"].as_array().unwrap().len(), 4);
    assert_eq!(data["feed"][1]["recipient"], "user");
    let handoff = &data["feed"][0];
    assert_eq!(handoff["sender"], "前端");
    assert_eq!(handoff["recipient"], "后端");
    assert_eq!(handoff["reply_to"], note["id"]);
    assert_eq!(f.sent.len(), 2);
    let prompt = &f.sent[1].1;
    assert!(prompt.contains(&format!("message_id={}", handoff["id"])));
    assert!(!prompt.contains(note["id"].as_str().unwrap()));
    assert!(prompt.contains("Respond only if requested or needed"));
    assert!(!prompt.contains("herdr-cn-report"));
}

#[test]
fn polling_unchanged_roles_never_writes_or_spins_and_recovery_clears_errors() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let writes = s.db.total_changes();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    assert!(prepare(&mut s, true).unwrap().is_none());
    assert_eq!(s.db.total_changes(), writes);
    f.offline = true;
    s.role_poll = Default::default();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"][0]["status"], "disconnected");
    assert_eq!(data["conversations"][0]["error"], "Core unavailable");
    f.offline = false;
    s.request(
        &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":data["team"]["crew"],"body":"hello","recipients":["前端"]}),
    )
    .unwrap();
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    assert_eq!(data["conversations"][0]["status"], "idle");
    assert_eq!(data["conversations"][0]["error"], "");
    assert!(data["feed"].as_array().unwrap().iter().all(|row| {
        !row["body"]
            .as_str()
            .unwrap_or_default()
            .contains("Original role terminal recovered")
    }));
}

#[test]
fn waiting_for_tools_holds_only_the_unready_role_across_restart_and_handles_exit() {
    for exit in [false, true] {
        let dir = TempDir::new().unwrap();
        let mut s = open(dir.path());
        let scope = create(&mut s);
        let mut f = Roles::default();
        run(&mut s, &mut f);
        run(&mut s, &mut f);
        f.observed = Some("waiting_startup");
        run(&mut s, &mut f);
        f.observed = None;
        let data = s.request(&scope).unwrap();
        assert_eq!(data["conversations"][0]["status"], "waiting_startup");
        s.request(
            &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
            "expected_crew":data["team"]["crew"],"body":"hello","recipients":["*"]}),
        )
        .unwrap();
        run(&mut s, &mut f);
        assert_eq!(f.sent.len(), 1);
        assert_eq!(f.sent[0].0, "后端");
        let pending = s.request(&scope).unwrap()["feed"][1].clone();
        assert_eq!(pending["recipient"], "前端");
        assert_eq!(pending["state"], "pending");
        assert_eq!(pending["attempt"], 0);
        assert_eq!(pending["tries"], 0);
        drop(s);
        let mut s = open(dir.path());
        f.exited = exit;
        run(&mut s, &mut f); // fresh probe before any more writes
        assert_eq!(f.sent.len(), 1);
        f.exited = false;
        run(&mut s, &mut f);
        let msg = crate::store::message(&s.db, pending["id"].as_str().unwrap()).unwrap();
        if exit {
            assert_eq!(msg["state"], "failed");
            assert_eq!(
                s.request(&scope).unwrap()["conversations"][0]["retryable"],
                true
            );
            assert_eq!(f.sent.len(), 1);
        } else {
            assert_eq!(msg["state"], "processed");
            assert_eq!(msg["attempt"], 1);
            assert_eq!(f.sent.len(), 2);
            assert_eq!(f.sent[1].0, "前端");
        }
        assert_eq!(f.launched.len(), 2);
    }
}

#[test]
fn tools_disappearing_at_probe_or_delivery_do_not_exhaust_the_retry_budget() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    s.request(
        &json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":crew,"body":"hello","recipients":["前端"]}),
    )
    .unwrap();
    for i in 0..6 {
        f.tools_disconnected = i % 2 == 1;
        f.observed = (!f.tools_disconnected).then_some("waiting_startup");
        run(&mut s, &mut f);
        let data = s.request(&scope).unwrap();
        assert_eq!(data["conversations"][0]["status"], "waiting_startup");
        let pending = &data["feed"][0];
        assert_eq!(pending["state"], "pending");
        assert_eq!(pending["tries"], 0);
        assert_eq!(pending["attempt"], 0);
        assert!(f.sent.is_empty());
        f.tools_disconnected = false;
        f.observed = None;
        s.role_poll = Default::default();
        run(&mut s, &mut f); // role reconnects before the next attempt
    }
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 1);
    let delivered = s.request(&scope).unwrap()["feed"][0].clone();
    assert_eq!(delivered["state"], "processed");
    assert_eq!(delivered["tries"], 1);
    assert_eq!(delivered["attempt"], 1);
}

#[test]
fn broadcasts_group_only_for_display_and_failed_recipients_do_not_stall_others() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let scope = create(&mut s);
    let mut f = Roles {
        fail: true,
        ..Default::default()
    };
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let data = s.request(&scope).unwrap();
    let mut cmd = json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":data["team"]["crew"],"body":"hello","recipients":["*"],"operation_id":"broadcast"});
    s.request(&cmd).unwrap();
    s.request(&cmd).unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 1);
    assert_eq!(f.sent[0].0, "后端");
    let data = s.request(&scope).unwrap();
    let rows = data["feed"].as_array().unwrap();
    assert_eq!(rows.iter().filter(|m| m["kind"] == "message").count(), 2);
    let key = rows[0]["group"].as_str().unwrap();
    assert_eq!(key.len(), 32);
    assert_eq!(rows[1]["group"], key);
    assert_eq!(rows[1]["broadcast"], true);
    assert_eq!(rows[0]["state"], "processed");
    assert_eq!(rows[1]["state"], "failed");
    cmd["recipients"] = json!(["前端", "后端"]);
    cmd["operation_id"] = json!("multi");
    s.request(&cmd).unwrap();
    let data = s.request(&scope).unwrap();
    assert_eq!(data["feed"][0]["broadcast"], false);
    assert_ne!(data["feed"][0]["group"], key);
    assert_eq!(data["feed"][0]["group"], data["feed"][1]["group"]);
    cmd["recipients"] = json!(["后端"]);
    cmd["operation_id"] = json!("single");
    s.request(&cmd).unwrap();
    let data = s.request(&scope).unwrap();
    assert!(data["feed"][0].get("group").is_none());
    assert!(data["feed"][0].get("broadcast").is_none());
}

fn waiting_turn(s: &mut Store, f: &mut Roles, queue_next: bool) -> (Value, Value, Value) {
    let scope = create(s);
    run(s, f);
    run(s, f);
    let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    let mut send = json!({"op":"team_chat","id":scope["id"],"space":"s1","project":s.root,
        "expected_crew":crew,"body":"ping","recipients":["前端"]});
    s.request(&send).unwrap();
    send["body"] = json!("next");
    f.unconfirmed_start = true;
    run(s, f);
    f.unconfirmed_start = false;
    if queue_next {
        s.request(&send).unwrap();
    }
    let data = s.request(&scope).unwrap();
    let note = data["feed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["state"] == "written")
        .unwrap()
        .clone();
    assert_eq!(note["error"], "");
    let grace: i64 =
        s.db.query_row(
            "SELECT due-created FROM messages WHERE id=?",
            [note["id"].as_str().unwrap()],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        grace >= 60,
        "a slow model can still be returning its tool call"
    );
    let mut ack = scope.clone();
    ack["op"] = json!("team_ack");
    ack["message"] = note["id"].clone();
    assert!(s.request(&ack).is_err());
    (scope, note, ack)
}

fn reply(s: &Store, note: &Value) {
    std::fs::write(
        s.root.join("spool/reply.json"),
        json!({"id":"reply","message":note["id"],"route":note["owner"],"member":"前端",
            "kind":"message","to":"user","body":"pong"})
        .to_string(),
    )
    .unwrap();
}

#[test]
fn unconfirmed_turn_blocks_only_its_route_and_imports_before_review() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut f = Roles::default();
    let (scope, note, ack) = waiting_turn(&mut s, &mut f, true);
    let crew = s.request(&scope).unwrap()["team"]["crew"].clone();
    let other = s
        .request(&json!({"op":"team_create","space":"s1","project":s.root,
        "template":crew,"name":"另一个小队"}))
        .unwrap();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    s.request(
        &json!({"op":"team_chat","id":other["id"],"space":"s1","project":s.root,
        "expected_crew":crew,"body":"other team","recipients":["前端"]}),
    )
    .unwrap();
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 2);
    assert!(f.sent[1].1.contains("other team"));
    s.db.execute("UPDATE messages SET due=1 WHERE state='written'", [])
        .unwrap();
    reply(&s, &note);
    run(&mut s, &mut f);
    assert_eq!(f.sent.len(), 3);
    assert!(f.sent[2].1.contains("next"));
    assert!(s.request(&ack).is_err());
    let data = s.request(&scope).unwrap();
    assert_eq!(data["feed"][0]["body"], "pong");
    assert_eq!(data["feed"][2]["state"], "processed");
}

#[test]
fn overdue_turn_survives_restart_and_indefinite_approval_until_a_late_reply() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut f = Roles::default();
    let (scope, note, ack) = waiting_turn(&mut s, &mut f, false);
    s.db.execute("UPDATE messages SET due=1 WHERE state='written'", [])
        .unwrap();
    drop(s);
    let mut s = open(dir.path());
    for status in [
        "working",
        "waiting_input",
        "waiting_permission",
        "waiting_permission",
    ] {
        f.observed = Some(status);
        s.role_poll = Default::default();
        run(&mut s, &mut f);
        assert_eq!(s.request(&scope).unwrap()["feed"][0]["state"], "written");
        assert!(s.request(&ack).is_err());
    }
    f.offline = true;
    s.role_poll = Default::default();
    run(&mut s, &mut f);
    run(&mut s, &mut f);
    let key = note["id"].as_str().unwrap();
    let msg = crate::store::message(&s.db, key).unwrap();
    assert_eq!(msg["state"], "uncertain");
    assert_eq!(msg["error"], "Check terminal");
    reply(&s, &note);
    let _ = prepare(&mut s, true).unwrap();
    assert_eq!(
        crate::store::message(&s.db, key).unwrap()["state"],
        "processed"
    );
    assert!(s.request(&ack).is_err());
    assert_eq!(f.sent.len(), 1);
    assert_eq!(f.launched.len(), 2);
}

#[test]
fn stale_idle_cannot_cancel_a_turn_before_a_fresh_probe() {
    let dir = TempDir::new().unwrap();
    let mut s = open(dir.path());
    let mut f = Roles::default();
    let (scope, _, ack) = waiting_turn(&mut s, &mut f, false);
    s.db.execute("UPDATE messages SET due=2 WHERE state='written'", [])
        .unwrap();
    s.db.execute("UPDATE sessions SET checked=1", []).unwrap();
    s.teams_only = false;
    let probe = prepare(&mut s, true).unwrap().unwrap();
    assert_eq!(s.request(&scope).unwrap()["feed"][0]["state"], "written");
    probe.run(&mut f).commit(&mut s.db).unwrap();
    run(&mut s, &mut f);
    assert_eq!(s.request(&scope).unwrap()["feed"][0]["state"], "uncertain");
    s.request(&ack).unwrap();
    assert_eq!(f.sent.len(), 1);
}

#[path = "team_view_tests.rs"]
mod team_view_tests;
