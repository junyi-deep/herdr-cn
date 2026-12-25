use super::*;
use crate::mirror::Document;
use model::{Model, Tab};

fn fixture() -> (Model, Value, HashMap<String, Value>) {
    let mut model = Model::default();
    let pane = |id: &str, page: &str| {
        Node::block(
            id,
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props: json!({"page":page,"space":"s","project":"/same","team":"demo","pane_names":{"a":{"name":"Leader","owner":"oa"}}}),
            },
        )
    };
    model.add_space(
        "s",
        "Project",
        "/same",
        Tab::with_pane("tab", "Demo", pane("anchor", "team")),
    );
    model.split("anchor", Axis::Row, "standalone", "t8");
    model.add_tab_unselected("s", Tab::with_pane("form", "New", pane("create", "create")));
    model.add_tab_unselected(
        "s",
        Tab::with_pane("settings", "Templates", pane("template", "templates")),
    );
    model.add_space(
        "other",
        "Project",
        "/same",
        Tab::new("other-tab", "Demo", "independent", "t9"),
    );
    let mut live = HashMap::new();
    let mut roles = vec![];
    for (member, addr) in [("a", "t1"), ("b", "t2")] {
        let owner = format!("o{member}");
        live.insert(addr.to_owned(),json!({"state":"live","labels":{"herdr-cn.core":"c","herdr-cn.mission":"demo",
            "herdr-cn.member":member,"herdr-cn.agent":"claude","herdr-cn.route":owner,"herdr-cn.task":"@team"}}));
        roles.push(json!({"member":member,"owner":owner,"agent":"claude","status":"idle","terminal":addr,"session":format!("session-{member}")}));
    }
    let team = json!({"id":"demo","space":"s","name":"Demo","project":"/same","roles":roles,
        "suspended":false,"layout":[{"axis":"column","a":"a","b":"b","ratio":65}]});
    let req =
        json!({"action":"keep","expected":{"enabled":true,"teams":[team],"core":"c","shells":[]}});
    (model, req, live)
}

fn retained() -> (Model, Value, HashMap<String, Value>) {
    let (mut model, mut req, live) = fixture();
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    let bytes = serde_json::to_vec(&Document::capture(&model, None)).unwrap();
    let persisted: Document = serde_json::from_slice(&bytes).unwrap();
    let mut restarted = Model::default();
    persisted.replace(&mut restarted, None);
    req["action"] = json!("restore");
    req["expected"]["teams"][0]["suspended"] = json!(true);
    req["expected"]["enabled"] = json!(false);
    (restarted, req, live)
}

#[test]
fn keep_survives_document_restart_and_restores_only_the_same_split() {
    let (mut model, mut req, live) = retained();
    assert_eq!(model.space("s").unwrap().tabs.len(), 1);
    assert_eq!(model.all_addresses(), ["t1", "t2", "t8", "t9"]);
    let split = model.tab("tab").unwrap().root.find("anchor").unwrap();
    assert_eq!(split.children()[0].size, Some(Size::Weight { weight: 65. }));
    assert_eq!(split.children()[1].size, Some(Size::Weight { weight: 35. }));
    let before = Document::capture(&model, None);
    req["action"] = json!("enable");
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    assert_eq!(before, Document::capture(&model, None));
    req["action"] = json!("restore");
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    assert_eq!(req["restore_ids"], json!(["demo"]));
    assert_eq!(model.all_addresses(), ["t8", "t9"]);
    let p = team_props(model.tab("tab").unwrap().root.find("anchor").unwrap()).unwrap();
    assert_eq!(p["space"], "s");
    assert_eq!(p["team"], "demo");
    assert_eq!(p["pane_names"]["a"]["name"], "Leader");
}

#[test]
fn closed_retained_terminals_can_restore_the_offline_team_without_its_old_tab() {
    let (mut model, mut req, mut live) = retained();
    let a = model.pane_of("t1").unwrap();
    let b = model.pane_of("t2").unwrap();
    model.remove_pane(&a);
    model.remove_pane(&b);
    live.clear();
    for role in req["expected"]["teams"][0]["roles"].as_array_mut().unwrap() {
        role["terminal"] = json!("");
        role["status"] = json!("exited");
    }
    let before = Document::capture(&model, None);
    let mut unknown = req.clone();
    unknown["expected"]["teams"][0]["roles"][0]["status"] = json!("unverified");
    assert!(prepare(&mut model, &mut unknown, &json!("c"), &live).unwrap());
    assert_eq!(before, Document::capture(&model, None));
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    assert_eq!(req["restore_ids"], json!(["demo"]));
    assert_eq!(model.all_addresses(), ["t8", "t9"]);
    assert!(
        model.space("s").unwrap().rest[BOOKMARKS]
            .get("demo")
            .is_none()
    );
}

#[test]
fn moved_recycled_and_unverified_sessions_are_never_reclaimed() {
    for scenario in [
        "swap",
        "moved",
        "lost",
        "recycled",
        "replaced",
        "unverified",
        "core",
        "project",
    ] {
        let (mut model, mut req, mut live) = retained();
        let a = model.pane_of("t1").unwrap();
        let b = model.pane_of("t2").unwrap();
        match scenario {
            "swap" => model.swap_panes(&a, &b).unwrap(),
            "moved" => model.swap_panes(&a, "standalone").unwrap(),
            "lost" => {
                model.remove_pane(&a);
            }
            "recycled" => live.get_mut("t1").unwrap()["labels"]["herdr-cn.route"] = json!("new"),
            "replaced" => {
                live.get_mut("t1").unwrap()["labels"]["herdr-cn.route"] = json!("new");
                req["expected"]["teams"][0]["roles"][0]["owner"] = json!("new");
            }
            "unverified" => req["expected"]["teams"][0]["roles"][0]["status"] = json!("unverified"),
            "project" => req["expected"]["teams"][0]["project"] = json!("/different"),
            "core" => live.get_mut("t1").unwrap()["labels"]["herdr-cn.core"] = json!("new"),
            _ => unreachable!(),
        }
        let before = Document::capture(&model, None);
        assert!(
            prepare(&mut model, &mut req, &json!("c"), &live).unwrap(),
            "{scenario}"
        );
        assert_eq!(req["restore_ids"], json!([]));
        assert_eq!(before, Document::capture(&model, None));
    }
}

#[test]
fn exit_plan_removes_team_pages_only_and_rejects_foreign_panes() {
    let (mut model, mut req, live) = fixture();
    req["action"] = json!("exit");
    model.add_tab_unselected("other", Tab::new("extra", "Elsewhere", "moved", "t2"));
    let before = Document::capture(&model, None);
    assert!(prepare(&mut model, &mut req, &json!("c"), &live).is_err());
    assert_eq!(before, Document::capture(&model, None));
    model.remove_tab("extra");
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    assert_eq!(model.all_addresses(), ["t8", "t9"]);
    assert_eq!(model.address_of("standalone").as_deref(), Some("t8"));
    assert!(model.tab("form").is_none());
    assert!(model.tab("settings").is_none());
    assert!(model.space("s").unwrap().rest.get(BOOKMARKS).is_none());
}

#[test]
fn interrupted_return_reverts_only_reviewed_panes_and_never_resumes_dispatch() {
    let (mut model, mut req, live) = retained();
    let native = Document::capture(&model, None);
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    let intermediate = Document::capture(&model, None);
    let mut restarted = Model::default();
    intermediate.replace(&mut restarted, None);
    assert_eq!(pending(&restarted), [("s".to_owned(), "demo".to_owned())]);
    hide_pages(&mut restarted);
    assert!(
        recover(
            &mut restarted,
            "s",
            "demo",
            &json!("c"),
            &HashMap::new(),
            true
        )
        .is_none()
    );
    assert_eq!(Document::capture(&restarted, None), intermediate);
    assert!(recover(&mut restarted, "s", "demo", &json!("c"), &live, true).is_some());
    assert_eq!(Document::capture(&restarted, None), native);
    assert!(pending(&restarted).is_empty());
    // Confirmed SQLite commit after the Core CAS only needs marker cleanup.
    assert!(recover(&mut model, "s", "demo", &json!("c"), &live, false).is_some());
    assert!(pending(&model).is_empty());
    assert_eq!(model.all_addresses(), ["t8", "t9"]);
}

#[test]
fn unverified_roles_can_only_be_kept_without_attaching_or_stopping_them() {
    let (mut model, mut req, live) = fixture();
    req["expected"]["teams"][0]["roles"][0]["status"] = json!("unverified");
    req["expected"]["teams"][0]["roles"][0]["terminal"] = json!("");
    req["action"] = json!("exit");
    assert!(prepare(&mut model, &mut req, &json!("c"), &live).is_err());
    req["action"] = json!("keep");
    assert!(!prepare(&mut model, &mut req, &json!("c"), &live).unwrap());
    assert_eq!(model.all_addresses(), ["t2", "t8", "t9"]);
}
