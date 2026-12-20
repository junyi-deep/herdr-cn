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
    let snapshot = json!({"team":{"crew":{"members":[{"id":"dev","agent":"codex"}]}},
        "conversations":[{"member":"dev","terminal":"t2","owner":"r"}]});
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        this.model
            .add_space("s", "one", "/one", Tab::new("a", "", "pa", "t1"));
        let role = Node::block(
            "pb",
            Content::Mod {
                name: "herdr-cn".into(),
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
        let snapshot = json!({"team":{"layout":[{"axis":"row","a":"dev","b":"qa"}],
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
                name: "herdr-cn".into(),
                props: props.clone(),
            },
        );
        this.model
            .add_space("s", "one", "/one", Tab::with_pane("a", "", role));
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
        let bounds = this.bounds.borrow();
        (bounds[&left], bounds[&right])
    });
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
            super::Request::TeamLayoutApplied {
                space: "s".into(),
                project: "/one".into(),
                team: "team".into(),
            },
            window,
            cx,
        );
    });
    draw(cx);
    view.update_in(cx, |this, window, cx| {
        assert!(f32::from(this.bounds.borrow()[&left].size.width - a.size.width).abs() <= 1.);
        // Same address, different owner. Queued clicks must never fall back to the current seat or its tab.
        this.run("pane.focus", json!({"pane":dev}), window, cx);
        route(this, "replacement");
        this.sync(window, cx);
        assert_ne!(header(this, "t3"), qa);
        let overlays = this.overlays.len();
        for command in ["pane.focus", "pane.zoom", "pane.close", "pane.split"] {
            let mut args = json!({"pane":qa});
            if command == "pane.split" {
                args["direction"] = json!("right");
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
