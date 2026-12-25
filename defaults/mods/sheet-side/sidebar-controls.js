import { div } from "gpui-kit";
import { h_flex, Popup } from "gpui-base";
import { spaces } from "herdr";
import { SidebarMenu, icon } from "./menus.js";
import { newSpaceButton, openCategories, toggleCategories } from "./categories.js";
import { toggleSessionType } from "./workspace-tree.js";

// Fold changes belong to this view's machines, workspaces and agent list.
// Keep its popup in this VM, with the same keyboard handling as row menus.
function sidebarPopup(side,t,id,glyph,label,items,active=false) {
  const open = side.dropdown?.id === id;
  const dismiss = () => { if (side.dropdown?.id === id) side.dropdown = null; };
  const actions = () => items().map(item => ({...item,action:() => {
    if (side.dropdown?.id !== id) return;
    if (!item.mark) dismiss();
    item.action();
  }}));
  const trigger = side.button(t,id,glyph,label,(_e,cx) => {
    if (open) dismiss();
    else side.dropdown = {id,menu:new SidebarMenu({dismiss},cx,actions())};
    cx.notify();
  }).aria_selected(open || active).when(open || active,el => el.bg(t.selected))
    .when(active,el => el.relative().child(div().absolute().top(3).right(3).size(5).rounded_full().bg(t.accent)));
  const popup = () => Popup.new(id+"-popup",trigger).anchor("top_right");
  if (!open) return popup();
  // Keep focus and the current keyboard row while updating checkmarks.
  side.dropdown.menu.branch = actions();
  // Outside capture runs for both bounds. A click on a row or the trigger
  // must still reach it. A click elsewhere should also work on the first try.
  let outside = 0;
  const away = (event,cx) => {
    if (event.button === "left" && ++outside === 2) { dismiss(); cx.notify(); }
  };
  trigger.on_mouse_down_out(away).on_window_mouse_up("left",() => outside = 0);
  return popup().content(div().mt(3).w(192).rounded(9).shadow_md().border_1().border_color(t.border)
    .on_mouse_down_out(away).child(side.dropdown.menu.render(t)));
}

function foldMenu(side,t,agents) {
  const label = agents ? "Expand or collapse agent groups" : "Expand or collapse workspace sessions";
  const fold = closed => {
    if (agents) side.agents.foldAll?.(closed);
    else {
      const list = side.spaces;
      list.tree.foldAll(closed,spaces());
      if (!closed) {
        list.folded.clear();
        list.save("machines.folded",[]);
      }
    }
  };
  return sidebarPopup(side,t,agents ? "sheet-agent-fold" : "sheet-space-fold","expand-all",label,()=>[
    {label:"Expand all",action:() => fold(false)},
    {label:"Collapse all",action:() => fold(true)},
  ]);
}

export function agentControls(side,t,sort) {
  return h_flex().items_center().flex_none().child(foldMenu(side,t,true)).child(sort);
}

export function spaceControls(side,t,narrow) {
  const tree = side.spaces.tree;
  const add = newSpaceButton(side,t,narrow ? undefined : tree.categories);
  if (narrow) return add;
  const {selected,all,enabled} = tree.filter;
  const show = tree.categories.visible;
  const items = () => [["all","All","layers"],...(enabled?[["teams","Teams","team"]]:[]),["agents","Agent sessions","monitor"],
    ["commands","Command lines","terminal"],["categories","Show categories","folder"]].map(([value,label,glyph]) => {
    const master = value === "all";
    const category = value === "categories";
    const checked = category ? show : master ? all : selected.has(value);
    const partial = master && !all && selected.size > 0;
    return {label,icon:glyph,checked,tip:master ? (all ? "Clear all" : "Select all") : label,
      mark:t => h_flex().size(15).items_center().justify_center().rounded(4).border_1()
        .border_color(checked || partial ? t.accent : t.dim)
        .when(checked || partial,el => el.bg(t.accent)
          .child(icon(partial ? "minus" : "check",12).text_color(t.solid_foreground))),
      separated:category,action:category ? toggleCategories : () => toggleSessionType(value)};
  });
  return h_flex().items_center().flex_none()
    .child(side.button(t,"sheet-categories","folder-plus","Workspace categories",() => openCategories()))
    .child(sidebarPopup(side,t,"sheet-filter","filter","Filter sessions",items,!all || !show))
    .child(foldMenu(side,t,false)).child(add);
}
