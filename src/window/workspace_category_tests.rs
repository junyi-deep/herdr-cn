#[test]
fn category_review_rechecks_identity_and_waits_for_document_and_terminals() {
    in_own_process("category_interaction");
}

#[gpui::test]
fn category_interaction(cx: &mut gpui::TestAppContext) {
    use crate::{mirror::Document, model::Tab, mods};
    use serde_json::json;
    if !running_alone("category_interaction") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        "sheet-side",
        r#"import {View,div} from "gpui-kit"; export default class Review extends View {render(){return div();}}"#,
        json!({"id":"root","type":"block","content":{"tab":"active"}}),
    );
    let mut core = crate::hc::with_test_rpc(|req| {
        Some(Ok(match req["method"].as_str() {
            Some("terminal.list") => json!({"terminals":[]}),
            _ => json!({}),
        }))
    });
    std::sync::Arc::get_mut(&mut core).unwrap().hello = json!({"core":{"id":"isolated"}});
    assert!(crate::cn::start(core.clone()));
    let project = mods::app_dir();
    let create = |space: &str| {
        crate::cn::call(
            json!({"op":"team_create","name":"Demo","space":space,"project":project}),
            false,
        )
        .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let old = create("a");
    let keep = create("c");
    const KEY: &str = "cn.workspace.categories";
    let group = json!({"id":"one","name":"开发","members":["[null,\"a\"]","[null,\"b\"]"]});
    let other = json!({"id":"two","name":"归档","members":["[null,\"c\"]"]});
    let before = json!([group, other]);
    view.update_in(cx, |this, window, cx| {
        this.core = core;
        this.documents.entry(String::new()).or_default().available = true;
        for (space, tab, pane, term) in [
            ("a", "ta", "pa", "t1"),
            ("b", "tb", "pb", "t2"),
            ("c", "tc", "pc", "t3"),
        ] {
            this.model
                .add_space(space, "Same", "/current", Tab::new(tab, "", pane, term));
        }
        this.sync(window, cx);
        mods::set_shared(KEY.into(), before.clone());
        this.review_category(group.clone(), window, cx);
        let dialog = this.overlays.last().unwrap();
        let rows = &this.copies[&dialog.slot].inst.props["categoryDelete"]["spaces"];
        assert_eq!(rows.as_array().unwrap().len(), 2);
        assert_eq!(rows[0]["teams"][0]["id"], old);
        assert_eq!(rows[0]["teams"][0]["project"], json!(project));
        assert!(rows[1]["teams"].as_array().unwrap().is_empty());
        assert!(!rows.to_string().contains("\"t1\""));
        let canceled = dialog.id.clone();
        this.close_overlay(&canceled, window, cx);
        this.commit_category(&canceled, false, window, cx);
        this.review_category(group.clone(), window, cx);
        let stale = this.overlays.last().unwrap().id.clone();
        let later = create("b");
        this.commit_category(&stale, false, window, cx);
        assert!(crate::cn::deleted_team(&old).is_none());
        assert_eq!(this.model.spaces.len(), 3);
        assert!(this.closing_terminals.is_empty());
        assert_eq!(mods::shared(KEY).unwrap(), before);

        this.review_category(group, window, cx);
        let id = this.overlays.last().unwrap().id.clone();
        this.commit_category(&stale, false, window, cx);
        assert_eq!(this.model.spaces.len(), 3);
        this.commit_category(&id, false, window, cx);
        assert!(crate::cn::deleted_team(&old).is_some());
        assert!(crate::cn::deleted_team(&later).is_some());
        assert!(crate::cn::deleted_team(&keep).is_none());
        assert_eq!(this.model.spaces.len(), 1);
        assert_eq!(this.model.address_of("pc").as_deref(), Some("t3"));
        assert_eq!(this.closing_terminals.len(), 2);
        this.documents.get_mut("").unwrap().document = Some(Document::capture(&this.model, None));
        this.finish_category_removal(window, cx);
        assert_eq!(mods::shared(KEY).unwrap(), before);
        this.closing_terminals.clear();
        this.documents.get_mut("").unwrap().document = None;
        this.finish_category_removal(window, cx);
        assert_eq!(mods::shared(KEY).unwrap(), before);
        this.documents.get_mut("").unwrap().document = Some(Document::capture(&this.model, None));
        this.finish_category_removal(window, cx);
        assert_eq!(mods::shared(KEY).unwrap(), json!([other]));
    });
    crate::cn::shutdown();
}

#[test]
fn category_order_uses_header_drags_without_toggling_on_drop() {
    in_own_process("category_pointer_interaction");
}

#[gpui::test]
fn category_pointer_interaction(cx: &mut gpui::TestAppContext) {
    use gpui::{Modifiers, MouseButton, point, px};
    use serde_json::json;
    if !running_alone("category_pointer_interaction") {
        return;
    }
    let fixture = r#"
import {View} from "gpui-kit";
import {v_flex} from "gpui-base";
import {theme,setShared} from "herdr";
import {SpaceCategories} from "./categories.js";
export default class Fixture extends View {
  init(){
    this.pressed=this.over=null;
    this.groups=new SpaceCategories((key,value)=>setShared("test.fold",value));
    setShared("cn.workspace.categories",["a","b"].map(id=>({id,name:id,members:[]})));
  }
  render(){
    this.groups.refresh();
    return v_flex().size_full().justify_center()
      .children(this.groups.headings.map(c=>this.groups.header(theme(),this,null,c,1)));
  }
}
"#;
    let (_view, cx) = open_window(
        cx,
        "sheet-side",
        fixture,
        json!({"id":"root","type":"block","titlebar":"none","content":{"mod":"sheet-side"}}),
    );
    let paint = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
    };
    paint(cx);
    let middle = cx.update(|window, _| window.viewport_size().height * 0.5);
    let first = point(px(75.0), middle - px(31.0));
    let last = point(px(75.0), middle + px(31.0));
    let mods = Modifiers::default();
    cx.simulate_mouse_move(first, None, mods);
    cx.simulate_mouse_down(first, MouseButton::Left, mods);
    cx.simulate_mouse_move(last, MouseButton::Left, mods);
    paint(cx);
    cx.simulate_mouse_up(last, MouseButton::Left, mods);
    paint(cx);
    let groups = crate::mods::shared("cn.workspace.categories").unwrap();
    assert_eq!(groups[0]["id"], "b");
    assert_eq!(groups[1]["id"], "a");
    const BEFORE: &str = "cn.workspace.beforeUncategorized";
    assert_eq!(crate::mods::shared(BEFORE), Some(json!(["b"])));
    // Drag the virtual heading itself from the middle to the front. No
    // synthetic group or implicit click should be written by the drop.
    let second = point(px(75.0), middle);
    cx.simulate_mouse_move(second, None, mods);
    cx.simulate_mouse_down(second, MouseButton::Left, mods);
    cx.simulate_mouse_move(first, MouseButton::Left, mods);
    paint(cx);
    cx.simulate_mouse_up(first, MouseButton::Left, mods);
    paint(cx);
    assert_eq!(crate::mods::shared(BEFORE), Some(json!([])));
    assert_eq!(crate::mods::shared("cn.workspace.categories"), Some(groups));
    assert!(crate::mods::shared("cn.workspace.selectedCategory").is_none());
    assert!(crate::mods::shared("test.fold").is_none());
    cx.simulate_click(last, mods);
    paint(cx);
    assert_eq!(
        crate::mods::shared("test.fold"),
        Some(json!(["[null,\"a\"]"]))
    );
    assert_eq!(
        crate::mods::shared("cn.workspace.selectedCategory"),
        Some(json!({"id":"a","machine":null}))
    );
}

#[test]
fn category_follows_the_exact_new_space_only_when_launch_commits() {
    in_own_process("category_launch_interaction");
}

#[gpui::test]
fn category_launch_interaction(cx: &mut gpui::TestAppContext) {
    use crate::{model::Tab, mods};
    use serde_json::json;
    if !running_alone("category_launch_interaction") {
        return;
    }
    let (view, cx) = open_window(
        cx,
        "unused",
        "",
        json!({"id":"root","type":"row","children":[]}),
    );
    const KEY: &str = "cn.workspace.categories";
    const SEL: &str = "cn.workspace.selectedCategory";
    let old = json!([null, "existing"]).to_string();
    let a = json!({"id":"a","name":"One","members":[old]});
    let b = json!({"id":"b","name":"Two","members":[]});
    let groups = json!([a, b]);
    let args = json!({"name":"Same","folder":"/same"});
    let select = |id: &str| mods::set_shared(SEL.into(), json!({"id":id,"machine":null}));
    view.update_in(cx, |this, window, _| {
        this.documents.entry(String::new()).or_default().available = true;
        this.model.add_space(
            "existing",
            "Same",
            "/same",
            Tab::new("te", "", "pe", "already"),
        );
        mods::set_shared(KEY.into(), groups.clone());
        select("a");
        let launch = |this: &mut super::AppWindow| {
            this.prepare_launch("space.new", &args, true, window)
                .unwrap()
                .unwrap()
        };
        drop(launch(this));
        let duplicate = launch(this);
        assert!(
            this.commit_launch(duplicate, "already", "/same".into(), true)
                .is_err()
        );
        let first = launch(this);
        select("b");
        let second = launch(this);
        assert_eq!(mods::shared(KEY), Some(groups.clone()));
        // Complete two launches in reverse order, while a rename and reorder
        // happen in the sidebar. None of the names or paths are unique.
        let mut changed = json!([b, a]);
        changed[1]["name"] = json!("Renamed");
        mods::set_shared(KEY.into(), changed.clone());
        let two = this
            .commit_launch(second, "second", "/same".into(), true)
            .unwrap();
        let one = this
            .commit_launch(first, "first", "/same".into(), false)
            .unwrap();
        let current = mods::shared(KEY).unwrap();
        assert_eq!(
            current[0]["members"],
            json!([json!([null, two["space"]]).to_string()])
        );
        assert_eq!(
            current[1]["members"],
            json!([old, json!([null, one["space"]]).to_string()])
        );
        assert_eq!(current[1]["name"], "Renamed");
        assert_eq!(mods::shared(SEL).unwrap()["created"], two["space"]);
        assert_eq!(this.model.spaces.len(), 3);
        let other = this
            .prepare_launch("space.new", &json!({"machine":"lab"}), true, window)
            .unwrap()
            .unwrap();
        assert!(matches!(
            other.target,
            super::LaunchTarget::Space { category: None, .. }
        ));
        let scripted = this
            .prepare_launch("space.new", &args, false, window)
            .unwrap()
            .unwrap();
        assert!(matches!(
            scripted.target,
            super::LaunchTarget::Space { category: None, .. }
        ));
        let missing = launch(this);
        mods::set_shared(KEY.into(), json!([a]));
        this.commit_launch(missing, "third", "/same".into(), true)
            .unwrap();
        select("a");
        mods::set_shared("cn.workspace.showCategories".into(), json!(false));
        let hidden = launch(this);
        this.commit_launch(hidden, "fourth", "/same".into(), true)
            .unwrap();
        assert_eq!(mods::shared(KEY), Some(json!([a])));
    });
}

#[test]
fn category_last_workspace_is_visible_and_selectable_in_a_short_window() {
    in_own_process("category_scroll_interaction");
}

#[gpui::test]
fn category_scroll_interaction(cx: &mut gpui::TestAppContext) {
    use crate::{model::Tab, mods};
    use serde_json::json;
    if !running_alone("category_scroll_interaction") {
        return;
    }
    cx.update(gpui_base::init);
    let fixture = r#"
import {View} from "gpui-kit";
import {theme,setShared,props} from "herdr";
import {CategoryDialog} from "./categories.js";
export default class Fixture extends View {
    init(_opts,cx) { this.dialog=new CategoryDialog(props(),cx); }
    render(){
        const d=this.dialog;
        return d.render(theme()).on_key_down((e,cx)=>{
            if(e.key!=="f8")return;
            const s=d.scroll;
            setShared("test.scroll",{focus:d.rowFocus.is_focused(),cursor:d.cursor,selected:[...d.selected],
                height:s.viewport_size().height,offset:s.offset().y,extent:s.content_size().height});
        });
    }
}
"#;
    let (view, cx) = open_window(
        cx,
        "sheet-side",
        fixture,
        json!({"id":"root","type":"row","children":[]}),
    );
    cx.simulate_resize(gpui::size(gpui::px(630.), gpui::px(400.)));
    view.update_in(cx, |this, window, cx| {
        for i in 0..70 {
            this.model.add_space(
                &format!("s{i}"),
                "Same",
                "/same",
                Tab::new(
                    &format!("tab{i}"),
                    "",
                    &format!("p{i}"),
                    &format!("t{}", i + 1),
                ),
            );
        }
        this.sync(window, cx);
        this.open_overlay(
            "category-test".into(),
            json!({"mod":"sheet-side","kind":"dialog","frame":"none",
            "modal":true,"width":464,"props":{"categories":true}}),
            window,
            cx,
        );
    });
    let paint = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.simulate_next_frame(cx);
            window.draw(cx).clear(cx);
        });
    };
    paint(cx);
    for key in ["down", "end", "space", "f8"] {
        cx.simulate_keystrokes(key);
        paint(cx);
    }
    let observed = mods::shared("test.scroll").expect("category list received keyboard input");
    assert_eq!(observed["focus"], true, "{observed}");
    assert_eq!(observed["cursor"], 69, "{observed}");
    assert_eq!(
        observed["selected"],
        json!(["[null,\"s69\"]"]),
        "{observed}"
    );
    let height = observed["height"].as_f64().unwrap();
    assert!(height >= 54. && height < 300., "{observed}");
    assert!(
        height + observed["offset"].as_f64().unwrap() >= observed["extent"].as_f64().unwrap() - 2.,
        "{observed}"
    );
}
