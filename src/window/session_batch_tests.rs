#[test]
fn batch_source_drag_binds_the_selected_role_and_cancels_outside() {
    in_own_process("session_batch_pointer_interaction");
}

#[gpui::test]
fn session_batch_pointer_interaction(cx: &mut gpui::TestAppContext) {
    use crate::mods;
    use gpui::{Modifiers, MouseButton, point, px};
    use serde_json::json;
    if !running_alone("session_batch_pointer_interaction") {
        return;
    }
    cx.update(gpui_base::init);
    // Run the shipped board in an isolated, offline window. Only the workspace
    // identity and native session lookup are synthetic.
    let dir = mods::mods_dir().join("batch-test");
    std::fs::create_dir_all(&dir).unwrap();
    let first = "00000000-0000-4000-8000-000000000001";
    let second = "00000000-0000-4000-8000-000000000002";
    let result = json!({"sources":[
        {"id":first,"name":"同名","updated":1700000000},
        {"id":second,"name":"同名","updated":1699999900}
    ]});
    for &(path, bytes) in mods::DEFAULT_MODS {
        let Some(name) = path
            .strip_prefix("herdr-team/")
            .filter(|s| s.ends_with(".js"))
        else {
            continue;
        };
        let script = std::str::from_utf8(bytes).unwrap();
        let contents = match name {
            "workspace-scope.js" => "export const creationOrigin=()=>'p1';".into(),
            "session-sources.js" => script.replace(
                "const result=cn(request);",
                &format!("const result={result};"),
            ),
            _ => script.to_owned(),
        };
        std::fs::write(dir.join(name), contents).unwrap();
    }
    let fixture = r#"
import {View} from "gpui-kit";
import {ScrollHandle,v_flex} from "gpui-base";
import {theme,setShared} from "herdr";
import {batchBoard,initBatch} from "./session-batch.js";
import {sourceArgs} from "./session-sources.js";
export default class Fixture extends View {
  init(_,cx){
    this.template={members:[
      {id:"dev",display_name:"开发者",agent:"claude"},
      {id:"qa",display_name:"审阅者",agent:"codex"}
    ]};
    const view=this.form={
      scroll:ScrollHandle.new(),wide:true,handle:cx.focus_handle(),
      scope:{space:"test",project:"/test"},view:{active:true,pane:"p1"},
      t:{...theme(),en:false,l:s=>s,zoom:1},
      choice:{...this.template,members:this.template.members.map(m=>({...m}))}
    };
    initBatch(view,cx,"p1");
  }
  render(){
    const v=this.form;
    return v_flex().size_full().track_focus(v.handle).child(batchBoard(v,v.t))
      .on_window_mouse_up("right",()=>{
        setShared("test.template",this.template);
        setShared("test.agents",v.choice.members.map(m=>m.agent));
        setShared("test.sources",sourceArgs(v,v,v.choice.members));
      });
  }
}
"#;
    let (_view, cx) = open_window(
        cx,
        "batch-test",
        fixture,
        json!({"id":"root","type":"block","titlebar":"none","content":{"mod":"batch-test"}}),
    );
    cx.simulate_resize(gpui::size(px(900.), px(640.)));
    let paint = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, cx| {
            w.simulate_next_frame(cx);
            w.draw(cx).clear(cx);
        });
    };
    paint(cx);
    let modifiers = Modifiers::default();
    let outside = point(px(5.), px(620.));
    let snapshot = |cx: &mut gpui::VisualTestContext, qa_agent: &str| {
        cx.simulate_mouse_up(outside, MouseButton::Right, modifiers);
        paint(cx);
        assert_eq!(
            mods::shared("test.template"),
            Some(json!({"members":[
                {"id":"dev","display_name":"开发者","agent":"claude"},
                {"id":"qa","display_name":"审阅者","agent":"codex"}
            ]}))
        );
        assert_eq!(
            mods::shared("test.agents"),
            Some(json!(["claude", qa_agent]))
        );
        mods::shared("test.sources")
    };
    assert_eq!(snapshot(cx, "codex"), Some(json!({})));
    let drag = |cx: &mut gpui::VisualTestContext, from, to, release| {
        cx.simulate_mouse_move(from, None, modifiers);
        cx.simulate_mouse_down(from, MouseButton::Left, modifiers);
        paint(cx);
        cx.simulate_mouse_move(to, MouseButton::Left, modifiers);
        paint(cx);
        if release != to {
            cx.simulate_mouse_move(release, MouseButton::Left, modifiers);
            paint(cx);
        }
        cx.simulate_mouse_up(release, MouseButton::Left, modifiers);
        paint(cx);
    };
    // Wide board: the two source rows and the first row's branch button
    // are on the left, and the two role targets are on the right.
    let row_one = point(px(90.), px(111.));
    let row_two = point(px(90.), px(164.));
    let fork = point(px(425.), px(111.));
    let dev = point(px(590.), px(77.));
    let qa = point(px(590.), px(142.));
    drag(cx, row_one, dev, outside);
    assert_eq!(snapshot(cx, "codex"), Some(json!({})));
    // Returning to the source after crossing the role may synthesize a click.
    // The subsequent click on the role must not consume a stale selection.
    drag(cx, row_one, dev, row_one);
    cx.simulate_click(dev, modifiers);
    paint(cx);
    assert_eq!(snapshot(cx, "codex"), Some(json!({})));
    drag(cx, row_one, dev, dev);
    let dev_only = Some(json!({"sources":{"dev":{"mode":"resume","id":first}}}));
    assert_eq!(snapshot(cx, "codex"), dev_only);
    // Hovering a Codex role with a Claude session must not switch its agent.
    // Dropping the fork changes the draft agent and assignment together.
    drag(cx, fork, qa, outside);
    assert_eq!(snapshot(cx, "codex"), dev_only);
    drag(cx, fork, qa, qa);
    assert_eq!(
        snapshot(cx, "claude"),
        Some(
            json!({"sources":{"dev":{"mode":"resume","id":first},"qa":{"mode":"fork","id":first}}})
        )
    );
    let undo = point(px(870.), px(26.));
    cx.simulate_mouse_move(undo, None, modifiers);
    cx.simulate_click(undo, modifiers);
    paint(cx);
    assert_eq!(snapshot(cx, "codex"), dev_only);
    drag(cx, fork, qa, qa);
    for p in [row_two, dev] {
        cx.simulate_mouse_move(p, None, modifiers);
        cx.simulate_click(p, modifiers);
        paint(cx);
    }
    assert_eq!(
        snapshot(cx, "claude"),
        Some(
            json!({"sources":{"dev":{"mode":"resume","id":second},"qa":{"mode":"fork","id":first}}})
        )
    );
}
