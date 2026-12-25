import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { cn, closeOverlay, openOverlay, panes, run, spaces } from "herdr";
import { DeleteTeam } from "./delete-team.js";
import { CategoryDialog, categoryMenuItems } from "./categories.js";
import { CategoryDelete } from "./category-delete.js";
import { RenameTeam } from "./rename-team.js";
import { TEAM_MOD, isTeamMod, teamsEnabled } from "./teams.js";

export function sidebarIconPath(name) {
  const dir = name === "filter" || name === "expand-all" ? "sheet-side" : name === "trash" ? TEAM_MOD : "workspace-chrome";
  return "mods/"+dir+"/"+name+".svg";
}

export function sidebarDialog(options, cx) {
  if (!options?.overlay) return null;
  if (options.categoryDelete) return new CategoryDelete(options,cx);
  if (options.categories) return new CategoryDialog(options,cx);
  if (options.deleteTeam) return new DeleteTeam(options, cx);
  if (options.renameTeam) return new RenameTeam(options, cx);
  return null;
}

export function drawSidebarMenu(side,t,o) {
  if ((o?.renameTeam || o?.deleteTeam || ["team","role"].includes(o?.menu)) && !teamsEnabled())
    return side.button(t,"disabled-close","x","Close",()=>closeOverlay(o.overlay));
  return side.menu.render(t);
}

export function templateButton(t, narrow, button) {
  if (!teamsEnabled()) return null;
  const label = "Team templates";
  const openTemplates = () => { if (teamsEnabled()) run("mod.open", { name: TEAM_MOD }); };
  if (narrow) return button(t, "sheet-templates", "layers", label, openTemplates).w(22);
  return h_flex().id("sheet-templates").h(28).min_w(0).px(8).gap(9).items_center().rounded(7)
    .role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .text_size(12.5).text_color(t.muted).hover(s => s.bg(t.hover).text_color(t.foreground)).cursor_pointer()
    .focus(s => s.bg(t.selected).text_color(t.accent)).on_click(openTemplates)
    .child(svg("mods/workspace-chrome/layers.svg").size(15).flex_none())
    .child(div().min_w(0).truncate().child(label));
}

export function editTeam({id, name, space, project}, action) {
  if (!teamsEnabled()) return;
  const target = {id, name, space, project};
  openOverlay({mod:"sheet-side", kind:"dialog", frame:"none", modal:true, width:420,
    props:action === "rename" ? {renameTeam:target} : {deleteTeam:target}});
}

// Capture a single target and a single close guard for the entire popup.
// The host and the destination dialog revalidate the route before writing.
export function branchItems({menu, overlay, space, tab, target, member, owner,category}) {
  if (menu==="category") return categoryMenuItems({category,overlay});
  if (!["tab", "team", "role"].includes(menu)) return null;
  const workspace = menu === "tab" && spaces().find(w => w.id === space && w.tabs.some(t => t.id === tab));
  const movable = workspace && !panes().some(p => p.tab === tab && isTeamMod(p.mod));
  let closed = false;
  const perform = action => () => {
    if (closed) return;
    closed = true;
    if (movable && (action === "tab" || action === "new-space"))
      return cn({op:"workspace_move_open", kind:action});
    closeOverlay(overlay);
    if (menu === "tab") {
      if (spaces().some(w => w.id === space && w.tabs.some(t => t.id === tab)))
        run(action === "rename" ? "tab.rename" : "tab.close", {id:tab});
      return;
    }
    if (menu === "team") return editTeam(target, action);
    if (!teamsEnabled()) return;
    openOverlay({mod:TEAM_MOD, kind:"dialog", frame:"none", modal:true, width:420,
      props:{page:"role-action", action, space:target.space, project:target.project, team:target.id, member, owner}});
  };
  return [
    {label:menu === "tab" ? "Rename tab" : menu === "role" ? "Rename role" : "Rename team",
      icon:"square-pen", action:perform("rename")},
    ...(movable ? [{label:"Move to workspace…", icon:"folder", action:perform("tab")}] : []),
    ...(movable && !workspace.machine ? [{label:"Move to new workspace…", icon:"folder-plus", action:perform("new-space")}] : []),
    {label:menu === "tab" ? "Close tab" : menu === "role" ? "Remove role" : "Delete team",
      icon:menu === "tab" ? "x" : "trash", tip:menu === "tab" ? "Close this tab and end its terminals." : null,
      danger:true, separated:true, action:perform("remove")},
  ];
}
