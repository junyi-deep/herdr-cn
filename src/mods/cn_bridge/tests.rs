use super::*;

#[test]
fn native_header_colors_are_live_without_exposing_or_mutating_slots() {
    let data = json!([{"pane":"a","slot":"s"},{"pane":"b","slot":"t"}]);
    let colors = HashMap::from([("s".to_owned(), crate::vt::Rgb(2, 13, 255))]);
    assert_eq!(
        from_host(&header_panes(&data, &colors)),
        json!([
            {"pane":"a","slot":null,"program_background":"#020dff"},
            {"pane":"b","slot":null,"program_background":null}
        ])
    );
    assert_eq!(data[0]["slot"], "s");
    assert_eq!(
        from_host(&header_panes(&data, &HashMap::new()))[0]["program_background"],
        Value::Null
    );
}

#[test]
fn rename_preserves_both_local_edits_and_never_overwrites_an_earlier_backup() {
    use super::super::sync_defaults;
    use std::fs;
    let root = std::env::temp_dir().join(format!("herdr-team-upgrade-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mods = root.join("mods");
    let record = root.join("installed.json");
    sync_defaults(&mods, &record, &[("herdr-cn/main.js", b"old")]).unwrap();
    for (dir, text) in [
        ("herdr-cn-edited", "saved"),
        ("herdr-cn", "my edits"),
        ("herdr-team", "name collision"),
    ] {
        fs::create_dir_all(mods.join(dir)).unwrap();
        fs::write(mods.join(dir).join("main.js"), text).unwrap();
    }
    for _ in 0..2 {
        sync_defaults(&mods, &record, &[("herdr-team/main.js", b"new")]).unwrap();
        assert!(!mods.join("herdr-cn").exists());
        for (dir, text) in [
            ("herdr-cn-edited", "saved"),
            ("herdr-cn-edited-2", "my edits"),
            ("herdr-team-edited", "name collision"),
            ("herdr-team", "new"),
        ] {
            assert_eq!(
                fs::read_to_string(mods.join(dir).join("main.js")).unwrap(),
                text
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}

fn scope(name: &str, props: Value) -> Scope {
    Scope::new(&Instance {
        name: name.into(),
        props,
    })
}

#[test]
fn team_mode_only_settings_can_review_or_confirm() {
    let apply = json!({"op":"team_mode_apply","action":"keep","expected":{}});
    for name in ["sheet-side", TEAM_MOD, "cn-search", "frame-palette"] {
        let s = scope(name, json!({}));
        assert!(s.authorize(&apply).is_err());
        assert!(s.authorize(&json!({"op":"team_mode"})).is_err());
        assert!(s.authorize(&json!({"op":"team_enabled"})).is_ok());
    }
    let settings = scope("frame-settings", json!({}));
    assert!(settings.authorize(&apply).is_ok());
    assert!(settings.invoke(apply, &RefCell::default()).is_err());
}
#[test]
fn category_actions_belong_to_different_sidebar_instances() {
    let show = json!({"op":"category_review"});
    let apply = json!({"op":"category_commit","confirm_idle":false});
    let props = json!({"overlay":"modal","categoryDelete":{"name":"one"}});
    let dialog = scope("sheet-side", props.clone());
    let menu = scope(
        "sheet-side",
        json!({"overlay":"popup","menu":"category","category":{"id":"a"}}),
    );
    assert!(menu.authorize(&show).is_ok());
    assert!(menu.authorize(&apply).is_err());
    assert!(dialog.authorize(&show).is_err());
    assert!(dialog.authorize(&apply).is_ok());
    assert!(dialog.authorize(&json!({"op":"category_commit"})).is_err());
    for invalid in [
        scope("clone", props),
        scope("sheet-side", json!({"categoryDelete":{}})),
        scope(
            "sheet-side",
            json!({"overlay":"popup","menu":"category","category":{"id":""}}),
        ),
    ] {
        assert!(invalid.authorize(&show).is_err());
        assert!(invalid.authorize(&apply).is_err());
    }
}

#[test]
fn workspace_folder_picker_only_accepts_the_exact_local_menu() {
    let props = json!({"overlay":"menu","menu":"space","machine":null,"space":"a","project":"/a"});
    let panel = scope("sheet-side", props.clone());
    let req = json!({"op":PICK_FOLDER,"space":"a","project":"/a"});
    let before=SNAPSHOT.with_borrow_mut(|s|std::mem::replace(&mut s.spaces,
        json!([{"id":"a","folder":"/a","machine":null},{"id":"b","folder":"/a","machine":null}])));
    assert!(panel.authorize(&req).is_ok());
    for (key, value) in [("space", "b"), ("project", "/b"), ("folder", "/picked")] {
        let mut changed = req.clone();
        changed[key] = json!(value);
        assert!(panel.authorize(&changed).is_err());
    }
    let other = scope("other", props);
    assert!(other.authorize(&req).is_err());
    assert!(other.authorize(&json!({"op":FOLDERS})).is_err());
    let search = scope("cn-search", json!({"overlay":"popup"}));
    assert!(search.authorize(&json!({"op":FOLDERS})).is_ok());
    assert!(search.authorize(&req).is_err());
    assert!(
        scope("cn-search", Value::Null)
            .authorize(&json!({"op":FOLDERS}))
            .is_err()
    );
    assert!(
        scope("clone", json!({"overlay":"popup","name":"cn-search"}))
            .authorize(&json!({"op":FOLDERS}))
            .is_err()
    );
    assert!(scope("sheet-side", Value::Null).authorize(&req).is_err());
    for spaces in [
        json!([]),
        json!([{"id":"a","folder":"/changed"}]),
        json!([{"id":"a","folder":"/a","machine":"remote"}]),
    ] {
        SNAPSHOT.with_borrow_mut(|s| s.spaces = spaces);
        assert!(panel.authorize(&req).is_err());
    }
    SNAPSHOT.with_borrow_mut(|s| s.spaces = before);
}

#[test]
fn drafts_return_once_to_the_opening_instance_and_expire_with_it() {
    let reads = RefCell::new(LiveReads::default());
    let call = |s: &Scope, req| s.invoke(req, &reads).map(|value| from_host(&value));
    let begin = |s: &Scope| call(s, json!({"op":"layout_draft.begin"})).unwrap();
    let take = |s: &Scope, token: &Value| {
        call(s, json!({"op":"layout_draft.take","token":token})).unwrap()
    };
    let editor = |token: &Value| {
        scope(
            TEAM_MOD,
            json!({"page":"layout-edit","draft":{"token":token},"overlay":"o1"}),
        )
    };
    let parent = scope(TEAM_MOD, json!({"page":"templates"}));
    let other = scope(TEAM_MOD, json!({"page":"templates"}));
    let old = begin(&parent);
    let token = begin(&parent);
    let second = begin(&other);
    let reply = json!({"op":"layout_draft.apply","tree":["a"],"names":["私有页名"],"token":second});
    let popup = editor(&token);
    let fake = scope(
        "other",
        json!({"page":"layout-edit","draft":{"token":token},"overlay":"o1"}),
    );
    assert!(call(&fake, reply.clone()).is_err());
    assert!(call(&parent, reply.clone()).is_err());
    assert!(call(&editor(&old), reply.clone()).is_err());
    assert!(take(&parent, &token).is_null());
    call(&popup, reply.clone()).unwrap();
    assert!(super::super::REVISIONS.with_borrow(|r| reads.borrow_mut().changed(r)));
    assert!(call(&popup, reply.clone()).is_err());
    assert!(take(&other, &token).is_null());
    assert!(take(&other, &second).is_null());
    assert!(take(&parent, &old).is_null());
    assert_eq!(
        take(&parent, &token),
        json!({"tree":["a"],"names":["私有页名"]})
    );
    assert!(take(&parent, &token).is_null());
    assert!(call(&popup, reply.clone()).is_err());
    drop(other);
    assert!(call(&editor(&second), reply).is_err());
}

#[test]
fn launch_options_require_the_original_dialog_and_active_team_pane() {
    let views = SNAPSHOT.with_borrow(|s| s.cn.views.clone());
    publish_team_views(
        json!([{"page":"team","id":"a","active":true,"space":"s","project":"/p","pane":"p1"}]),
    );
    let req = json!({"op":"team_launch_args","id":"a","space":"s","project":"/p"});
    let dialog = json!({"page":"launch-args","overlay":"popup","team":"a","space":"s","project":"/p","pane":"p1"});
    let editor = scope(TEAM_MOD, dialog.clone());
    let batch = json!({"op":"team_batch","action":"offline","id":"a","space":"s","project":"/p"});
    let batch_dialog = scope(
        TEAM_MOD,
        json!({"page":"team-batch","action":"offline","overlay":"popup","team":"a","space":"s","project":"/p","pane":"p1"}),
    );
    assert!(batch_dialog.authorize(&batch).is_ok());
    assert!(editor.authorize(&batch).is_err());
    assert!(batch_dialog.authorize(&req).is_err());
    let mut other = batch.clone();
    other["action"] = json!("online");
    assert!(batch_dialog.authorize(&other).is_err());
    assert!(editor.authorize(&req).is_ok());
    assert!(scope("clone", dialog.clone()).authorize(&req).is_err());
    assert!(scope(TEAM_MOD, Value::Null).authorize(&req).is_err());
    for key in ["id", "space", "project"] {
        let mut stale = req.clone();
        stale[key] = json!("different");
        assert!(editor.authorize(&stale).is_err());
    }
    assert!(
        editor
            .authorize(&json!({"op":"team_create","launch_args":[]}))
            .is_err()
    );
    assert!(
        editor
            .authorize(&json!({"op":"team_create","agent_overrides":{"dev":"codex"}}))
            .is_err()
    );
    publish_team_views(
        json!([{"page":"team","id":"a","active":true,"space":"s","project":"/p","pane":"p2"}]),
    );
    assert!(editor.authorize(&req).is_err());
    assert!(batch_dialog.authorize(&batch).is_err());
    publish_team_views(views);
}

#[test]
fn authority_comes_from_the_instance_not_the_request() {
    let panel = scope(TEAM_MOD, Value::Null);
    let settings = scope("frame-settings", Value::Null);
    let other = scope("clone", json!({"name":TEAM_MOD,"overlay":"x"}));
    for op in ["proxy.get", "proxy.set", "proxy.test"] {
        let req = json!({"op":op,"name":"frame-settings"});
        assert!(settings.authorize(&req).is_ok());
        assert!(panel.authorize(&req).is_err());
        assert!(other.authorize(&req).is_err());
    }
    for req in [
        json!({"op":"save_crew"}),
        json!({"op":"delete_crew"}),
        json!({"op":"copy_crew"}),
        json!({"op":"team_chat"}),
        json!({"op":"team_ack"}),
        json!({"op":"team_create"}),
        json!({"op":"team_add"}),
        json!({"op":"team_add","layout":[]}),
        json!({"op":"team_add","expected_layout":[]}),
        json!({"op":"team_create","permission":"full"}),
        json!({"op":"team_create","confirm_full":true}),
        json!({"op":"team_layout"}),
        json!({"op":"team_respond"}),
        json!({"op":"team_answer"}),
        json!({"op":"team_permission"}),
        json!({"op":"team_shell"}),
    ] {
        assert!(panel.authorize(&req).is_ok());
        assert!(
            scope(crate::cn::team_mod::LEGACY, Value::Null)
                .authorize(&req)
                .is_err()
        );
        assert!(settings.authorize(&req).is_err());
        assert!(other.authorize(&req).is_err());
    }
    assert!(other.authorize(&json!({"op":"teams","roles":true})).is_ok());
}

#[test]
fn workspace_confirmations_bind_action_identity_and_old_name() {
    let team = json!({"space":"s","project":"/p","id":"a","name":"old"});
    let rename = scope("sheet-side", json!({"overlay":"x","renameTeam":team}));
    let delete = scope("sheet-side", json!({"overlay":"x","deleteTeam":team}));
    let mut req = json!({"space":"s","project":"/p","id":"a","op":"team_delete"});
    assert!(delete.authorize(&req).is_ok());
    assert!(rename.authorize(&req).is_err());
    req["release"] = json!({"name":"other"});
    assert!(delete.authorize(&req).is_err());
    req["release"]["name"] = json!("old");
    assert!(delete.authorize(&req).is_ok());
    assert!(rename.authorize(&req).is_err());
    req.as_object_mut().unwrap().remove("release");
    assert!(
        scope("sheet-side", json!({"deleteTeam":team}))
            .authorize(&req)
            .is_err()
    );
    for key in ["space", "project", "id"] {
        let mut wrong = req.clone();
        wrong[key] = json!("other");
        assert!(delete.authorize(&wrong).is_err());
    }
    req["op"] = json!("team_rename");
    req["expected_name"] = json!("stale");
    assert!(rename.authorize(&req).is_err());
    req["expected_name"] = json!("old");
    assert!(rename.authorize(&req).is_ok());
    assert!(delete.authorize(&req).is_err());
}

#[test]
fn creation_binds_the_active_form_and_the_selected_local_workspace_by_id() {
    let panel = scope(
        TEAM_MOD,
        json!({"page":"create","space":"a","project":"/a"}),
    );
    let stale = scope(
        TEAM_MOD,
        json!({"page":"create","space":"b","project":"/b"}),
    );
    let moved = scope(
        TEAM_MOD,
        json!({"page":"create","space":"a","project":"/moved"}),
    );
    let team = scope(TEAM_MOD, json!({"page":"team","space":"a","project":"/a"}));
    let (views, spaces) = SNAPSHOT.with_borrow_mut(|s| {
        (
            std::mem::replace(
                &mut s.cn.views,
                json!([
                    {"active":true,"space":"a","pane":"p1","project":"/a","page":"create"},
                    {"active":false,"space":"b","pane":"p2","project":"/b","page":"create"}
                ]),
            ),
            std::mem::replace(
                &mut s.spaces,
                json!([
                    {"id":"a","name":"same","active":true,"folder":"/a"},
                    {"id":"b","name":"same","active":false,"folder":"/b"},
                    {"id":"c","name":"same","active":false,"folder":""},
                    {"id":"remote","machine":"other","folder":"/b"}
                ]),
            ),
        )
    });
    for op in ["team_sources", "team_create", "workspace_permission_reset"] {
        let req = json!({"op":op,"space":"b","project":"/b","origin":"p1"});
        assert!(panel.authorize(&req).is_ok());
        let mut override_req = req.clone();
        override_req["agent_overrides"] = json!({"dev":"codex"});
        assert_eq!(panel.authorize(&override_req).is_ok(), op == "team_create");
        assert!(stale.authorize(&override_req).is_err());
        override_req["origin"] = json!("p2");
        assert!(panel.authorize(&override_req).is_err());
        assert!(stale.authorize(&req).is_err());
        assert!(moved.authorize(&req).is_err());
        assert!(team.authorize(&req).is_err());
        for (key, value) in [
            ("space", "remote"),
            ("space", "gone"),
            ("space", "a"),
            ("project", "/a"),
            ("project", ""),
            ("origin", "p2"),
        ] {
            let mut wrong = req.clone();
            wrong[key] = json!(value);
            assert!(panel.authorize(&wrong).is_err(), "{key} = {value}");
        }
        let mut manual = req;
        manual["space"] = json!("c");
        assert!(panel.authorize(&manual).is_ok());
        manual.as_object_mut().unwrap().remove("origin");
        assert!(panel.authorize(&manual).is_err());
    }
    SNAPSHOT.with_borrow_mut(|s| {
        s.cn.views = views;
        s.spaces = spaces;
    });
}

#[test]
fn workspace_consent_requires_the_active_team_and_is_never_a_retry_grant() {
    let panel = scope(TEAM_MOD, json!({"docked":true}));
    let other = scope("clone", Value::Null);
    let old = SNAPSHOT.with_borrow(|s| s.cn.views.clone());
    publish_team_views(json!([{"active":true,"page":"team","id":"a","space":"s","project":"/p"}]));
    for op in ["team_add", "workspace_permission_reset"] {
        let mut req = json!({"op":op,"id":"a","space":"s","project":"/p","workspace_choice":"rev"});
        assert!(panel.authorize(&req).is_ok());
        assert!(other.authorize(&req).is_err());
        req["id"] = json!("b");
        assert!(panel.authorize(&req).is_err());
    }
    for op in ["team_create", "team_retry", "team_permission"] {
        assert!(
            panel
                .authorize(
                    &json!({"op":op,"id":"a","space":"s","project":"/p","workspace_choice":"rev"})
                )
                .is_err()
        );
    }
    publish_team_views(old);
}

#[test]
fn native_sources_follow_the_active_project_even_after_tab_switch() {
    let panel = scope(TEAM_MOD, Value::Null);
    let other = scope("sheet-side", Value::Null);
    let initial = SNAPSHOT.with_borrow(|s| s.cn.views.clone());
    publish_team_views(json!([{"active":true,"space":"s","project":"/p","page":"team"}]));
    let req = json!({"op":"team_sources","space":"s","project":"/p"});
    let add = json!({"op":"team_add","space":"s","project":"/p","sources":[]});
    assert!(panel.authorize(&req).is_ok());
    assert!(panel.authorize(&add).is_ok());
    assert!(other.authorize(&req).is_err());
    assert!(other.authorize(&add).is_err());
    for views in [
        json!([{"active":false,"space":"s","project":"/p","page":"team"}]),
        json!([{"active":true,"space":"s","project":"/other","page":"team"}]),
        json!([{"active":true,"space":"z","project":"/p","page":"team"}]),
        json!([{"active":true,"space":"s","project":"","page":"team"}]),
    ] {
        publish_team_views(views);
        assert!(panel.authorize(&req).is_err());
        assert!(panel.authorize(&add).is_err());
    }
    publish_team_views(json!([{"active":true,"space":"s","project":"","page":"create"}]));
    assert!(panel.authorize(&req).is_ok());
    publish_team_views(initial);
}

#[test]
fn search_cache_requires_a_real_overlay_and_tracks_all_navigation_changes() {
    let reads = RefCell::new(LiveReads::default());
    let request = json!({"op":"revision","roles":true,"navigation":true});
    let search = scope("cn-search", json!({"overlay":"test"}));
    let read = |scope: &Scope| from_host(&scope.invoke(request.clone(), &reads).unwrap());
    for other in [
        scope("cn-search", Value::Null),
        scope("clone", json!({"overlay":"test"})),
    ] {
        assert!(read(&other).is_number());
    }
    let mut previous = read(&search);
    assert!(previous["roles"].is_number() && previous["navigation"].is_string());
    for key in ["spaces", "panes", "terminals", VIEWS, FOLDERS] {
        let fresh = RefCell::new(LiveReads::default());
        assert_eq!(previous["navigation"], navigation_revision(&fresh));
        bump_revision(key);
        assert!(super::super::REVISIONS.with_borrow(|r| fresh.borrow_mut().changed(r)));
        let current = read(&search);
        assert_eq!(previous["roles"], current["roles"]);
        assert_ne!(previous["navigation"], current["navigation"]);
        previous = current;
    }
    bump_revision("focused");
    assert_eq!(read(&search), previous);
}

#[test]
fn legacy_name_is_only_a_reference_never_an_authorized_instance() {
    let props = json!({"page":"team","space":"s","project":"p","team":"a"});
    let request = json!({"op":"team_layout","id":"a"});
    for name in [
        crate::cn::team_mod::LEGACY,
        "herdr-team-edited",
        "herdr-team-copy",
    ] {
        assert!(scope(name, props.clone()).authorize(&request).is_err());
    }
    assert!(scope(TEAM_MOD, props).authorize(&request).is_ok());
}

#[test]
fn equal_publications_retain_the_first_projection_allocation() {
    let old = SNAPSHOT.with_borrow(|s| s.cn.views.clone());
    let views = json!([{"id":"probe","active":true}]);
    assert!(publish_team_views(views.clone()));
    let ptr = || SNAPSHOT.with_borrow(|s| s.cn.views.as_array().unwrap().as_ptr());
    let before = ptr();
    let reads = RefCell::new(LiveReads::default());
    let key = navigation_revision(&reads);
    assert!(!publish_team_views(views));
    assert_eq!(ptr(), before);
    assert_eq!(key, navigation_revision(&reads));
    publish_team_views(old);
}
