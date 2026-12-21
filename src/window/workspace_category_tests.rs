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
    setShared("cn.workspace.categories",["a","b","c"].map(id=>({id,name:id,members:[]})));
  }
  render(){
    this.groups.refresh();
    return v_flex().size_full().justify_center()
      .children(this.groups.items.map(c=>this.groups.header(theme(),this,null,c,1)));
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
    assert_eq!(groups[2]["id"], "a");
    assert!(crate::mods::shared("test.fold").is_none());
    cx.simulate_click(last, mods);
    paint(cx);
    assert_eq!(
        crate::mods::shared("test.fold"),
        Some(json!(["[null,\"a\"]"]))
    );
}
