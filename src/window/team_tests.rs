#[test]
fn folder_change_preserves_existing_teams_and_rejects_wrong_projects() {
    in_own_process("team_folder_history");
}

#[gpui::test]
fn team_folder_history(cx: &mut gpui::TestAppContext) {
    use crate::mirror::Document;
    use crate::model::Tab;
    use serde_json::json;
    if !running_alone("team_folder_history") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        crate::cn::team_mod::NAME,
        r#"import {View,div} from "gpui-kit"; export default class Team extends View {render(){return div();}}"#,
        json!({"id":"main","type":"block","content":{"tab":"active"}}),
    );
    let mut core = crate::hc::offline();
    std::sync::Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
    assert!(crate::cn::start(core.clone()));
    let root = crate::mods::app_dir();
    let original = root.join("first");
    let current = root.join("second");
    let unrelated = root.join("unrelated");
    let key = format!("@shell-{:032x}", 10);
    for path in [&original, &current, &unrelated] {
        std::fs::create_dir_all(path).unwrap();
    }
    let create = |project: &std::path::Path| {
        crate::cn::call(
            json!({"op":"team_create","space":"s","project":project,"name":"Same",
            "layout":[key]}),
            false,
        )
        .unwrap()["id"]
            .clone()
    };
    let id = create(&original);
    let open = json!({"space":"s","props":{"page":"team","space":"s","project":original,
        "team":id,"team_target":{"member":key,"owner":key,"terminal":"t2"}}});
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        this.documents.entry(String::new()).or_default().available = true;
        this.model.add_space("s","Same",original.to_str().unwrap(),Tab::new("ta","","pa","t1"));
        this.live.insert("t1".into(), json!({"address":"t1","state":"live"}));
        this.live.insert("t2".into(), json!({"address":"t2","state":"live","labels":{
            "herdr-cn.slot-team":id,"herdr-cn.slot-core":"c","herdr-cn.slot":key,"herdr-cn.slot-owner":key}}));
        let opened = this.open_mod_tab(&open,"Same",crate::cn::team_mod::NAME.into(),true).unwrap();
        let pane = opened["pane"].as_str().unwrap();
        this.sync(window,cx);
        let slot = this.swap_view_slot(pane,"t2");
        let terminal = this.terms[&slot].view.clone();
        this.apply_workspace_folder("s", original.to_str().unwrap(), current.to_str().unwrap().to_owned(), window, cx).unwrap();
        assert_eq!(this.team_views()[0]["project"],json!(original));
        assert_eq!(this.team_views()[0]["terminal"],"t2");
        assert_eq!(this.terms[&slot].view,terminal);
        let split = this.prepare_split(Some(pane.to_owned()),crate::layout::Axis::Row,None,None,window).unwrap();
        assert_eq!(split.cwd, original.to_str().unwrap());
        // A real team in another folder and a new team with the same name
        // cannot be substituted for the existing team's route.
        let other = create(&current);
        let mut stale = open.clone();
        stale["props"]["project"] = json!(current);
        assert!(this.open_mod_tab(&stale,"Same",crate::cn::team_mod::NAME.into(),true).is_err());
        stale["props"]["project"] = json!(original);
        stale["props"]["team"] = other;
        assert!(this.open_mod_tab(&stale,"Same",crate::cn::team_mod::NAME.into(),true).is_err());
        stale["props"]["team"] = create(&unrelated);
        stale["props"]["project"] = json!(unrelated);
        assert!(this.open_mod_tab(&stale,"Same",crate::cn::team_mod::NAME.into(),true).is_err());
        assert_eq!(this.model.space("s").unwrap().tabs.len(),2);
        // Re-read the document without carrying over any ephemeral routes.
        let serialized = serde_json::to_vec(&Document::capture(&this.model,None)).unwrap();
        this.swapped.clear();
        this.teams = Default::default();
        this.model = Default::default();
        serde_json::from_slice::<Document>(&serialized).unwrap().replace(&mut this.model,None);
        assert_eq!(this.team_views()[0]["project"],json!(original));
        let reopened = this.open_mod_tab(&open,"Same",crate::cn::team_mod::NAME.into(),true).unwrap();
        assert_eq!(opened,reopened);
        assert_eq!(this.team_views()[0]["terminal"],"t2");
        assert_eq!(this.model.space("s").unwrap().tabs.len(),2);
        crate::cn::call(json!({"op":"team_delete","id":id,"space":"s","project":original,
            "operation_id":format!("team-delete-{}",id.as_str().unwrap())}),false).unwrap();
        assert!(super::teams::prune_deleted(&mut this.model,crate::cn::deleted_team));
        assert_eq!(this.model.space("s").unwrap().tabs.len(),1);
        assert!(this.open_mod_tab(&open,"Same",crate::cn::team_mod::NAME.into(),true).is_err());
    });
    crate::cn::shutdown();
}

#[test]
fn role_views_follow_their_pane_and_drop_on_route_loss() {
    in_own_process("team_terminal_switch");
}

#[gpui::test]
fn team_terminal_switch(cx: &mut gpui::TestAppContext) {
    use crate::layout::{Axis, Content, Node};
    use crate::model::Tab;
    use serde_json::json;
    if !running_alone("team_terminal_switch") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        "unused",
        "",
        json!({
            "id":"root", "type":"block", "content":{"tab":"active"}
        }),
    );
    let mut core = crate::hc::offline();
    std::sync::Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
    let record = json!({"address":"t2","state":"live","labels":{
        "herdr-cn.core":"c","herdr-cn.route":"r","herdr-cn.member":"dev",
        "herdr-cn.agent":"codex","herdr-cn.mission":"team","herdr-cn.task":"@team"
    }});
    let snapshot = json!({"team":{"space":"s","project":"/one","crew":{"members":[{"id":"dev","agent":"codex"}]}},
        "conversations":[{"member":"dev","terminal":"t2","owner":"r"}]});
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        this.model
            .add_space("s", "one", "/one", Tab::new("a", "", "pa", "t1"));
        let role = Node::block(
            "pb",
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props: json!({"page":"team","team":"team","space":"s","project":"/one"}),
            },
        );
        assert!(this.model.split_with("pa", Axis::Row, role));
        this.live
            .insert("t1".into(), json!({"address":"t1","state":"live"}));
        this.live.insert("t2".into(), record.clone());
        this.swapped.insert("pb".into(), "t2".into());
        this.teams.routes.insert(
            "pb".into(),
            super::teams::TeamRoute::from_snapshot(&snapshot, "t2").unwrap(),
        );
        this.sync(window, cx);
        assert!(this.pane_focus("pb", cx).unwrap().is_focused(window));
        assert!(this.visible_addresses().iter().any(|a| a == "t2"));
        this.run("pane.focus", json!({"pane":"pa"}), window, cx);
        assert!(this.pane_focus("pa", cx).unwrap().is_focused(window));
        assert!(!this.visible_addresses().iter().any(|a| a == "t2"));
        assert_eq!(this.team_views()[0]["active"], false);
        this.run("pane.focus", json!({"pane":"pb"}), window, cx);
        assert_eq!(this.team_views()[0]["terminal"], "t2");
        assert!(this.viewing_team_seat("pb#cn-seat-t2#swap", "t2"));
        this.live.insert("t3".into(), record.clone());
        assert!(!this.viewing_team_seat("pb#cn-seat-t3#swap", "t3"));
        this.live.remove("t3");
        // The same command still selects an ordinary terminal's own pane.
        assert_eq!(
            this.prepare_terminal_view("pa", Some("t1"))
                .unwrap()
                .as_deref(),
            Some("pa")
        );
        let blocked = this.run_as(
            "terminal.show",
            json!({"pane":"pa","terminal":"t2"}),
            false,
            window,
            cx,
        );
        assert!(blocked.get("error").is_some());
        assert!(!this.swapped.contains_key("pa"));
        let result = this.run_as(
            "terminal.show",
            json!({"pane":"pb","terminal":"t9"}),
            false,
            window,
            cx,
        );
        assert!(result.get("error").is_some());
        assert_eq!(
            this.team_views()[0]["terminal"],
            "t2",
            "a stale selection is not a request to hide"
        );
        let opened = json!({"pane":"pb"});
        let props = json!({"team":"team","space":"s","project":"/one","page":"team"});
        let feed = json!("feed");
        let mut other = props.clone();
        other["project"] = json!("/other");
        assert!(this.select_team_view(&opened, &other, &feed).is_err());
        assert!(
            this.select_team_view(&opened, &props, &json!({"terminal":"remote/t2"}))
                .is_err()
        );
        assert_eq!(this.team_views()[0]["terminal"], "t2");
        this.select_team_view(&opened, &props, &feed).unwrap();
        assert!(this.team_views()[0]["terminal"].is_null());
        assert!(!this.teams.routes.contains_key("pb"));
        this.swapped.insert("pb".into(), "t2".into());
        this.teams.routes.insert(
            "pb".into(),
            super::teams::TeamRoute::from_snapshot(&snapshot, "t2").unwrap(),
        );
        this.model
            .add_space("s2", "two", "/two", Tab::new("b", "", "pc", "t3"));
        this.sync(window, cx);
        assert!(!this.terms.contains_key("pb#swap"));
        assert_eq!(this.team_views()[0]["active"], false);
        this.model.focus_pane("pb");
        this.sync(window, cx);
        assert!(this.pane_focus("pb", cx).unwrap().is_focused(window));
        this.terms["pb#swap"]
            .view
            .update(cx, |t, _| t.ended = Some("holder_lost".into()));
        this.terminal_ended("pb#swap", window, cx);
        assert_eq!(this.team_views()[0]["terminal"], "t2");
        let mut changed = record;
        changed["labels"]["herdr-cn.member"] = json!("other");
        this.terminals_listed(
            json!({"terminals":[{"address":"t1","state":"live"},
            {"address":"t3","state":"live"},changed]}),
            window,
            cx,
        );
        assert!(!this.terms.contains_key("pb#swap"));
        assert!(this.team_views()[0]["terminal"].is_null());
        assert!(this.teams.routes.is_empty());
        assert_eq!(this.model.focused_pane().as_deref(), Some("pb"));
        assert!(
            this.terms.contains_key("pa"),
            "the ordinary terminal stays attached"
        );
    });
}

#[test]
fn team_split_headers_target_their_own_seat() {
    in_own_process("team_split_interaction");
}

#[test]
fn team_grips_swap_and_move_without_reopening_terminals() {
    in_own_process("team_drag_interaction");
}

#[gpui::test]
fn team_drag_interaction(cx: &mut gpui::TestAppContext) {
    use crate::layout::{Content, Node};
    use crate::model::Tab;
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px, size};
    use serde_json::json;
    if !running_alone("team_drag_interaction") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        "unused",
        "",
        json!({
            "id":"main","type":"block","content":{"tab":"active","pane":{"gap":1}}
        }),
    );
    cx.simulate_resize(size(px(900.), px(500.)));
    cx.run_until_parked();

    // Use the actual runtime with ordinary team shell slots. No CLI, credentials
    // or live Core are needed. Keep a second tab to catch accidental rewrites.
    let mut core = crate::hc::offline();
    std::sync::Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
    assert!(crate::cn::start(core.clone()));
    let project = crate::mods::app_dir();
    let a = format!("@shell-{:032x}", 1);
    let b = format!("@shell-{:032x}", 2);
    let other = format!("@shell-{:032x}", 3);
    let first = json!({"axis":"row","ratio":45,"a":a,"b":b});
    let create = json!({"op":"team_create","operation_id":"drag-fixture",
        "space":"s","project":project,"name":"Test","layout":[first,other],
        "tab_names":["pair","single"]});
    let id = crate::cn::call(create, false).unwrap()["id"].clone();
    let read = || {
        crate::cn::call(
            json!({"op":"team_snapshot","space":"s","project":project,"id":id}),
            false,
        )
        .unwrap()["team"]
            .clone()
    };
    let (left, right, original) = view.update_in(cx, |this, window, cx| {
        this.core = core;
        let props = json!({"space":"s","project":project,"team":id,"page":"team"});
        let role = Node::block(
            "pb",
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props,
            },
        );
        this.model.add_space(
            "s",
            "fixture",
            project.to_str().unwrap(),
            Tab::with_pane("a", "", role),
        );
        for (addr, key) in [("t2", &a), ("t3", &b)] {
            let labels = json!({"herdr-cn.slot-team":id,"herdr-cn.slot-core":"c",
                "herdr-cn.slot":key,"herdr-cn.slot-owner":key});
            let record = json!({"address":addr,"state":"live","labels":labels});
            this.live.insert(addr.into(), record);
        }
        let route = this.team_terminal("pb", "t3").unwrap();
        this.swapped.insert("pb".into(), "t3".into());
        this.teams.routes.insert("pb".into(), route);
        this.sync(window, cx);
        let left = this.swap_view_slot("pb", "t2");
        let right = this.swap_view_slot("pb", "t3");
        let original = (
            this.terms[&left].view.clone(),
            this.terms[&right].view.clone(),
        );
        (left, right, original)
    });
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    draw(cx);
    let drag = |cx: &mut VisualTestContext, edge: bool, cancel: bool| {
        let (src, dst) = view.read_with(cx, |this, _| {
            let bounds = this.bounds.borrow();
            (bounds[&left], bounds[&right])
        });
        let start = point(src.center().x, src.top() + crate::settings::z(9.));
        let end = if edge {
            point(dst.center().x, dst.top() + px(3.))
        } else {
            dst.center()
        };
        cx.simulate_mouse_move(start, None, Modifiers::default());
        draw(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.pane_grip_hover.as_ref(), Some(&left))
        });
        cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
        draw(cx);
        view.read_with(cx, |this, _| assert!(this.pane_drag.is_some()));
        cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
        draw(cx);
        if cancel {
            cx.simulate_keystrokes("escape");
        }
        cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
        draw(cx);
        view.read_with(cx, |this, _| {
            assert!(this.pane_drag.is_none());
            assert_eq!(this.terms[&left].view, original.0);
            assert_eq!(this.terms[&right].view, original.1);
            assert_eq!(this.model.active_tab().unwrap().root.panes().len(), 1);
        });
    };
    drag(cx, false, true);
    assert_eq!(read()["layout"], json!([first, other]));
    drag(cx, false, false);
    assert_eq!(
        read()["layout"],
        json!([{"axis":"row","ratio":45,"a":b,"b":a},other])
    );
    view.read_with(cx, |this, _| {
        let bounds = this.bounds.borrow();
        assert!(bounds[&left].left() > bounds[&right].left());
        assert_eq!(this.team_views()[0]["terminal"], "t2");
    });
    drag(cx, true, false);
    let saved = read();
    assert_eq!(
        saved["layout"],
        json!([{"axis":"column","a":a,"b":b},other])
    );
    assert_eq!(saved["tab_names"], json!(["pair", "single"]));
    view.read_with(cx, |this, _| {
        let bounds = this.bounds.borrow();
        assert!(bounds[&left].top() < bounds[&right].top());
    });
    // A layout edit can commit before the window receives its next revision.
    // Even a move computed from the still-visible page must not overwrite it.
    let stale = view.read_with(cx, |this, _| this.team_drag_start(&left).unwrap());
    let newer = json!([{"axis":"row","a":b,"b":a},other]);
    let edit = json!({"op":"team_layout","operation_id":"concurrent-edit","id":id,
        "space":"s","project":project,"expected_crew":saved["crew"],
        "expected_tab_names":saved["tab_names"],"expected_layout":saved["layout"],
        "layout":newer,"tab_names":saved["tab_names"]});
    crate::cn::call(edit, false).unwrap();
    view.update_in(cx, |this, window, cx| {
        this.team_drag_release(stale, Some((right.clone(), None)), window, cx);
    });
    assert_eq!(read()["layout"], newer);
    crate::cn::shutdown();
}

#[gpui::test]
fn team_split_interaction(cx: &mut gpui::TestAppContext) {
    use crate::layout::{Content, Node};
    use crate::model::Tab;
    use gpui::{Modifiers, MouseButton, VisualTestContext, point, px, size};
    use serde_json::json;
    if !running_alone("team_split_interaction") {
        return;
    }
    let probe = r#"
import { View, div } from "gpui-kit";
import { panes, props, setShared } from "herdr";
export default class Probe extends View {
  render() {
    const p = panes().find(p => p.pane === props().pane);
    if (p) setShared("header." + p.terminal, [p.name, p.focused, p.zoomed]);
    return div().size_full();
  }
}
"#;
    let (view, cx) = open_window(
        cx,
        "sheet-pane",
        probe,
        json!({
            "id":"main", "type":"block", "content":{"tab":"active", "pane":{
                "gap":1, "veil":0.15, "header":{"content":{"mod":"sheet-pane"},"height":32}
            }}
        }),
    );
    cx.simulate_resize(size(px(900.), px(500.)));
    cx.run_until_parked(); // Finish the first poll before mounting the offline fixture.
    let props = json!({"page":"team","team":"team","space":"s","project":"/one"});
    let route = |this: &mut super::AppWindow, owner: &str| {
        let snapshot = json!({"team":{"space":"s","project":"/one","layout":[{"axis":"row","a":"dev","b":"qa"}],
            "crew":{"members":[{"id":"dev","agent":"codex","display_name":"Developer"},
                {"id":"qa","agent":"claude","display_name":"Reviewer"}]}},
            "conversations":[{"member":"dev","terminal":"t2","owner":"r2"},{"member":"qa","terminal":"t3","owner":owner}]});
        for (address, member, agent, key) in
            [("t2", "dev", "codex", "r2"), ("t3", "qa", "claude", owner)]
        {
            this.live.insert(
                address.into(),
                json!({"address":address,"state":"live","labels":{
                    "herdr-cn.core":"c","herdr-cn.route":key,"herdr-cn.member":member,
                    "herdr-cn.agent":agent,"herdr-cn.mission":"team","herdr-cn.task":"@team"
                }}),
            );
        }
        let current = super::teams::TeamRoute::resolve(
            &snapshot,
            "t2",
            &props,
            &this.core.hello["core"]["id"],
            &this.live,
        )
        .unwrap();
        this.swapped.insert("pb".into(), "t2".into());
        this.teams.routes.insert("pb".into(), current);
    };
    let header = |this: &super::AppWindow, address: &str| {
        let slot = this.swap_view_slot("pb", address);
        let copy = &this.copies[&format!("{slot}#frame")];
        assert_eq!(copy.inst.props["terminal"], address);
        copy.inst.props["pane"].as_str().unwrap().to_owned()
    };
    let draw = |cx: &mut VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
    };
    let (left, right, dev, qa) = view.update_in(cx, |this, window, cx| {
        let mut core = crate::hc::offline();
        std::sync::Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"c"}});
        this.core = core;
        let role = Node::block(
            "pb",
            Content::Mod {
                name: crate::cn::team_mod::NAME.into(),
                props: props.clone(),
            },
        );
        this.model
            .add_space("s", "one", "/one", Tab::with_pane("a", "", role));
        this.documents.entry(String::new()).or_default().available = true;
        route(this, "r3");
        this.sync(window, cx);
        (
            this.swap_view_slot("pb", "t2"),
            this.swap_view_slot("pb", "t3"),
            header(this, "t2"),
            header(this, "t3"),
        )
    });
    draw(cx);
    assert_eq!(
        crate::mods::shared("header.t2"),
        Some(json!(["Developer", true, false]))
    );
    assert_eq!(
        crate::mods::shared("header.t3"),
        Some(json!(["Reviewer", false, false]))
    );
    let (a, b) = view.read_with(cx, |this, _| {
        assert!(this.pane_movable(&left) && this.pane_movable(&right));
        let bounds = this.bounds.borrow();
        (bounds[&left], bounds[&right])
    });
    // Both the header and the terminal's menu target the inactive right seat.
    let head = point(b.center().x, b.top() + px(8.));
    for at in [head, b.center()] {
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        draw(cx);
        view.update_in(cx, |this, window, cx| {
            let menu = this.overlays.last().expect("team pane context menu");
            let menu_props = &this.copies[&menu.slot].inst.props;
            assert_eq!(menu_props["tab"], "pane");
            assert_eq!(
                menu_props["target"],
                json!({"pane":"pb","teamSeat":qa,"terminal":"t3"})
            );
            this.close_overlay(&menu.id.clone(), window, cx);
        });
        draw(cx);
    }
    view.update_in(cx, |this, window, cx| {
        let sibling = this.terms[&left].view.clone();
        let target = this.terms[&right].view.clone();
        let result = this.run_as(
            "pane.rename",
            json!({"pane":qa,"name":"  QA window  "}),
            false,
            window,
            cx,
        );
        assert_eq!(result["ok"], true, "{result}");
        // The normal tab document is sufficient to restore the caption.
        let saved =
            serde_json::to_value(crate::mirror::Document::capture(&this.model, None)).unwrap();
        let loaded: crate::mirror::Document = serde_json::from_value(saved).unwrap();
        loaded.replace(&mut this.model, None);
        this.run("pane.rename", json!({"pane":qa}), window, cx);
        let prompt = &this.copies["overlay:rename"].inst.props;
        assert_eq!(prompt["value"], "QA window");
        assert_eq!(prompt["command"]["args"]["pane"], qa);
        this.close_overlay("rename", window, cx);
        assert_eq!(this.terms[&left].view, sibling);
        assert_eq!(this.terms[&right].view, target);
        assert_eq!(this.team_views()[0]["terminal"], "t2");
        assert!(this.model.active_tab().unwrap().root.title.is_none());
    });
    draw(cx);
    assert_eq!(
        crate::mods::shared("header.t3"),
        Some(json!(["QA window", false, false]))
    );
    view.update_in(cx, |this, window, cx| {
        this.run("pane.rename", json!({"pane":qa,"name":" "}), window, cx);
    });
    draw(cx);
    assert_eq!(
        crate::mods::shared("header.t3"),
        Some(json!(["Reviewer", false, false]))
    );
    cx.simulate_click(b.center(), Modifiers::default());
    draw(cx);
    view.update_in(cx, |this, window, cx| {
        assert_eq!(this.model.focused_pane().as_deref(), Some("pb"));
        assert_eq!(this.team_views()[0]["terminal"], "t3");
        assert_eq!(this.visible_addresses(), ["t3"]);
        assert_eq!(
            this.terminal_menu_target(&left, "t2"),
            json!({"pane":"pb","terminal":"t2","teamSeat":dev})
        );
        assert_eq!(
            this.terminal_menu_target(&right, "t3"),
            json!({"pane":"pb","terminal":"t3","teamSeat":qa})
        );
        assert_eq!(this.veil(Some(0.15), &right), None);
        assert_eq!(this.veil(Some(0.15), &left), Some(0.15));
        this.run("pane.focus", json!({"pane":dev}), window, cx);
        assert!(this.terms[&left].focus.is_focused(window));
        assert_eq!(this.team_views()[0]["terminal"], "t2");
    });
    draw(cx);
    let start = point(a.right(), a.center().y);
    let end = point(start.x + px(60.), start.y);
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    draw(cx);
    let width = view.read_with(cx, |this, _| this.bounds.borrow()[&left].size.width);
    assert!(width > a.size.width + px(40.));
    view.update_in(cx, |this, window, cx| {
        let sibling = this.terms[&left].view.clone();
        this.run("pane.zoom", json!({"pane":qa}), window, cx);
        assert_eq!(this.terms[&left].view, sibling);
        assert_eq!(this.team_pane_tree("pb").unwrap().id, right);
        assert!(!this.pane_movable(&left) && !this.pane_movable(&right));
        assert!(this.terms[&right].focus.is_focused(window));
        assert!(this.model.active_tab().unwrap().zoomed.is_none());
    });
    draw(cx);
    assert_eq!(
        crate::mods::shared("header.t3"),
        Some(json!(["Reviewer", true, true]))
    );
    view.update_in(cx, |this, window, cx| {
        this.run("pane.zoom", json!({}), window, cx);
        assert_eq!(this.team_pane_tree("pb").unwrap().panes().len(), 2);
    });
    draw(cx);
    view.update_in(cx, |this, window, cx| {
        assert_eq!(this.bounds.borrow()[&left].size.width, width);
        this.run("pane.go", json!({"direction":"left"}), window, cx);
        assert_eq!(this.team_views()[0]["terminal"], "t2");
        this.documents.entry(String::new()).or_default().available = true;
        let reply = this.run_as(
            "pane.resize",
            json!({"direction":"left","px":30}),
            false,
            window,
            cx,
        );
        assert!(reply.get("error").is_none(), "{reply}");
    });
    draw(cx);
    view.update_in(cx, |this, window, cx| {
        assert!(this.bounds.borrow()[&left].size.width < width - px(15.));
        this.restore_team_proportions("s", "/different", "team");
        assert_ne!(
            this.team_pane_tree("pb").unwrap().children()[0].size,
            Some(super::Span::Weight { weight: 50. })
        );
        this.handle(
            super::Request::Cn(crate::mods::WindowAction::TeamLayoutApplied {
                space: "s".into(),
                project: "/one".into(),
                team: "team".into(),
            }),
            window,
            cx,
        );
    });
    draw(cx);
    view.update_in(cx, |this, window, cx| {
        assert!(f32::from(this.bounds.borrow()[&left].size.width - a.size.width).abs() <= 1.);
        // Same address, different owner. Queued clicks must never fall back to the current seat or its tab.
        this.run("pane.focus", json!({"pane":dev}), window, cx);
        this.run(
            "pane.rename",
            json!({"pane":qa,"name":"Old owner"}),
            window,
            cx,
        );
        assert_eq!(
            this.team_caption(&json!({"pane":qa})).unwrap().as_deref(),
            Some("Old owner")
        );
        let drag = this.team_drag_start(&left).unwrap();
        assert_eq!(
            this.team_drag_target(&drag, b.center()),
            Some((right.clone(), None))
        );
        assert_eq!(this.team_drag_target(&drag, a.center()), None);
        route(this, "replacement");
        this.sync(window, cx);
        assert_eq!(this.team_drag_target(&drag, b.center()), None);
        let next = header(this, "t3");
        assert_ne!(next, qa);
        assert_eq!(this.team_caption(&json!({"pane":next})).unwrap(), None);
        let overlays = this.overlays.len();
        for command in [
            "pane.focus",
            "pane.zoom",
            "pane.close",
            "pane.split",
            "pane.rename",
        ] {
            let mut args = json!({"pane":qa});
            if command == "pane.split" {
                args["direction"] = json!("right");
            } else if command == "pane.rename" {
                args["name"] = json!("stale");
            }
            let reply = this.run_as(command, args, false, window, cx);
            assert!(reply.get("error").is_some(), "{command}: {reply}");
            assert_eq!(this.team_views()[0]["terminal"], "t2");
        }
        assert_eq!(this.overlays.len(), overlays);
        assert!(this.pending_launches.is_empty());
        assert_eq!(this.team_pane_tree("pb").unwrap().panes().len(), 2);
        assert_eq!(this.model.active_tab().unwrap().root.panes().len(), 1);
    });
}

include!("workspace_folder_tests.rs");
include!("workspace_category_tests.rs");
include!("team_mode_window_tests.rs");
include!("workspace_move_tests.rs");
include!("session_batch_tests.rs");
