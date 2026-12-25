import { div } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";

const clamp=(value,min,max)=>Math.min(max,Math.max(min,Math.round(value)));

// Only the dialog owns this preference. A change to the viewport limits
// what is drawn without overwriting the requested size or the team's draft.
export function layoutFrame(view,t,body) {
  const viewport=view.layoutViewport ?? globalThis.window?.viewport_size?.();
  const width=(viewport?.width || 1100)/t.zoom, height=(viewport?.height || 760)/t.zoom;
  const fit=({w,h}={})=>({
    w:clamp(w ?? Math.min(1000,width*.91),380,Math.max(1,width-20)),
    h:clamp(h ?? height*.83,340,Math.max(1,height-20)),
  });
  const size=fit(view.layoutSize);
  const apply=(mode,next,cx)=>{
    const {w,h}=view.layoutSize ?? {};
    view.layoutSize={w:mode==="height"?w:next.w,h:mode==="width"?h:next.h};
    cx.notify();
  };
  const drag=({position},cx,finish)=>{
    const start=view.layoutDrag;
    if (!start) return;
    const d=view.layoutEdit;
    if (d?.drag || d?.resize || start.zoom!==t.zoom) { view.layoutDrag=null;return; }
    // The surface remains centered, so each edge moves half the size
    // change. Pointer positions are in window pixels, lengths in design px.
    if (position) apply(start.mode,fit({
      w:start.w+2*(position.x-start.x)/t.zoom,
      h:start.h+2*(position.y-start.y)/t.zoom,
    }),cx);
    if (finish) { view.layoutDrag=null;cx.notify(); }
  };
  const grip=(mode,name)=>{
    const tip=t.l(name);
    return h_flex().id("cn-layout-window-"+mode).absolute().role("splitter").tab_index(0)
      .accessibility_label(tip).tooltip(tip+"\n"+t.l("Drag or use arrow keys. Double-click or press Enter to restore the default size."))
      .rounded(6).border_1().border_color("#00000000").text_color(t.muted)
      .hover(s=>s.bg(t.hover).text_color(t.accent))
      .focus(s=>s.border_color(t.accent).text_color(t.accent))
      .when(view.layoutDrag?.mode===mode,el=>el.bg(t.selected).text_color(t.accent))
      .on_mouse_down("left",({position,click_count},cx)=>{
        cx.stop_propagation();
        const d=view.layoutEdit;
        if (d) d.drag=d.resize=d.press=null;
        view.layoutDrag=null;
        if (click_count===2) return apply(mode,{},cx);
        if (position) view.layoutDrag={mode,...position,...size,zoom:t.zoom};
        cx.notify();
      })
      .on_key_down(({key},cx)=>{
        const delta={left:[-24,0],right:[24,0],up:[0,-24],down:[0,24]}[key];
        if (key!=="enter" && (!delta || (mode==="width" && !delta[0]) || (mode==="height" && !delta[1]))) return;
        cx.stop_propagation();
        view.layoutDrag=null;
        apply(mode,delta?fit({w:size.w+delta[0],h:size.h+delta[1]}):{},cx);
      });
  };
  return v_flex().id("cn-layout-stage").size_full().min_w(0).min_h(0).items_center().justify_center()
    .on_size_change((next,cx)=>{
      if (next.width>0 && next.height>0 && (next.width!==viewport?.width || next.height!==viewport?.height)) {
        view.layoutDrag=null;
        view.layoutViewport=next;
        cx.notify();
      }
    })
    .on_window_mouse_move((e,cx)=>drag(e.pressed_button==="left"?e:{},cx,e.pressed_button!=="left"))
    .on_window_mouse_up("left",(e,cx)=>drag(e,cx,true))
    .child(body.relative().w(size.w).h(size.h).flex_none().shadow_md()
      .child(grip("width","Resize layout editor width").w(8).top(16).bottom(32).right(0).cursor_col_resize())
      .child(grip("height","Resize layout editor height").h(8).left(16).right(32).bottom(0).cursor_row_resize())
      .child(grip("corner","Resize layout editor").size(28).right(4).bottom(4).cursor_nwse_resize()
        .flex_col().items_end().justify_center().pr(6).gap(2)
        .children([1,2,3].map(n=>h_flex().gap(2).children(
          Array.from({length:n},()=>div().size(3).rounded_full().bg(t.muted)))))));
}
