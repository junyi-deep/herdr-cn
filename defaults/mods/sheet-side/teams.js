import { cn, checking, openOverlay, run } from "herdr";
import { h_flex, v_flex } from "gpui-base";
import { avatar } from "./portraits.js";
import { belongsToWorkspace, localWorkspace, previousFolders } from "./workspace-folders.js";

export const TEAM_MOD = "herdr-team";
// New commands always use the shipped name. Layouts saved by older builds
// can still include the original pane ID until a workspace is edited.
export const isTeamMod = name => name === TEAM_MOD || name === "herdr-cn";
export const teamsEnabled = () => checking() || typeof cn !== "function" || cn({op:"team_enabled"})?.enabled!==false;

// Both sidebar instances are independent VMs. Cache only display metadata
// for visible local workspaces. Never read the feed or guess by pane title.
const cache = new Map();
// A render can include hundreds of repeated labels. Do not carry localized
// text into a later frame (the preferences may have changed).
const translations = new Map();
export function teamText(text) {
  if (!translations.has(text)) translations.set(text,cn({op:"translate",text}));
  return translations.get(text);
}
export function readTeams(sp, enabled=true) {
  translations.clear();
  const result = new Map();
  if (!enabled || !sp.length || checking() || typeof cn !== "function") {
    cache.clear();
    return result;
  }
  const revision = cn({op:"revision",roles:true});
  const history = previousFolders();
  for (const w of sp) {
    if (w.machine) continue;
    const folders = Array.isArray(history[w.id]) ? history[w.id] : [];
    const prior = cache.get(w.id);
    if (prior && prior.revision === revision && prior.folder === w.folder &&
        prior.history.length === folders.length && folders.every((f,i) => f === prior.history[i])) {
      result.set(w.id,prior.items);
      continue;
    }
    try {
      const data = cn({op:"teams",space:w.id,project:folders.length ? "" : w.folder || "",roles:true});
      if (data.disabled) { cache.clear();return new Map(); }
      const items = (data.teams ?? []).filter(team => team.id && team.space === w.id &&
        belongsToWorkspace(w,team.project,history))
        .map(team => ({...team,roles:(team.roles ?? []).map(displayRole)}));
      cache.set(w.id,{revision,folder:w.folder,history:folders.slice(),items});
      result.set(w.id,items);
    } catch { /* A database error must not disable normal tab switching. */ }
  }
  for (const id of cache.keys()) if (!result.has(id)) cache.delete(id);
  return result;
}

// Sidebar rows contain navigation and display data only. Never change the
// original status used for lifecycle checks, or mask a pending interaction.
function displayRole(role) {
  const {status,display_status}=role;
  return (status==="idle" || status==="done") && (display_status==="idle" || display_status==="done")
    ? {...role,status:display_status} : role;
}

export function openTeam(row,team,role) {
  if (!teamsEnabled()) return;
  const w = !row.machine && localWorkspace(row.id);
  if (!w || (team && (team.space!==w.id || !belongsToWorkspace(w,team.project)))) return;
  const props = {page:team?"team":"create",space:w.id,project:team?.project ?? w.folder ?? ""};
  const args = {space:w.id,mod:TEAM_MOD,name:team?.name ?? cn({op:"translate",text:"New team"}),props};
  if (team) {
    props.team = team.id;
    // The host resolves and verifies the route against the pane it just opened.
    // Do not queue a second action against whatever pane might be active later.
    props.team_target = role?.terminal && role.owner
      ? {member:role.member,terminal:role.terminal,owner:role.owner} : "feed";
  }
  run("tab.new",args);
}

export const roleAvatar = (t,role,size) => avatar(t,{...role,id:role.member},size);

// A sheet-side dialog lives in a separate mod scope. Match the workbench's
// border and inset while leaving height to the measured content.
export function teamDialog(t,id,focus,close,body,layout) {
  // The scrollbar bounds clip their contents. Keep the curved surface and
  // its shadow outside those bounds, and the padding inside the scroll area.
  return v_flex().id(id).track_focus(focus).min_w(0).min_h(0).max_h_full()
    .m(9).rounded(16).shadow_sm().overflow_hidden()
    .bg(t.surface).border_1().border_color(t.border).text_color(t.foreground).text_size(13)
    .on_key_down((e,cx)=>{if(e.key==="escape"){cx.stop_propagation();close();}})
    .child(layout ? body(layout) :
      v_flex().id(id+"-scroll").w_full().min_h(0).flex_shrink(1).overflow_y_scrollbar().mode("hover")
        .child(body(v_flex().w_full().flex_none().p(20).gap(12))));
}

export const teamButton=(t,id,label,click,kind)=>h_flex().id(id).role("button").tab_index(0)
  .accessibility_label(label).tooltip(label).min_h(33).px(14).py(6).rounded(10).items_center()
  .text_size(12.5).font_medium().cursor_pointer().border_1().border_color("#00000000")
  .bg(kind==="primary"?t.solid:kind==="danger"?t.blocked.slice(0,7)+"16":t.hover)
  .text_color(kind==="primary"?t.solid_foreground:kind==="danger"?t.blocked:t.foreground)
  .hover(s=>kind==="primary"?s.opacity(0.86):s.bg(kind==="danger"?t.blocked.slice(0,7)+"24":t.selected))
  .focus(s=>s.border_color(t.accent))
  .on_click((_e,cx)=>{cx.stop_propagation();click(cx);}).child(label);

export function teamMenu({id,space,project,name},role) {
  return {menu:role?"role":"team",target:{id,space,project,name},
    ...(role ? {member:role.member,owner:role.owner} : {})};
}

// Keep a row's identity captured when opening a menu. Switching tabs or
// workspaces while it is open must not redirect an action to the active tab.
export function contextMenu(el,options) {
  const show=cx=>{
    cx.stop_propagation();
    if (["team","role"].includes(options.menu) && !teamsEnabled()) return;
    const space = options.menu==="space";
    const category = options.menu==="category";
    openOverlay({mod:"sheet-side",kind:"popup",width:category?284:space?228:216,height:category?120:space?310:options.menu==="tab"?148:84,props:options});
  };
  return el.on_mouse_down("right",(_e,cx)=>show(cx))
    .on_key_down((e,cx)=>{
      if (e.key==="contextmenu" || e.keystroke==="shift-f10" || e.key==="f10" && e.modifiers?.shift) show(cx);
    });
}

const states = {
  waiting_permission:["Needs approval",6],waiting_input:["Waiting for input",6],
  blocked:["Needs you",6],waiting_auth:["Sign in required",6],
  uncertain:["Needs review",5],failed:["Initialization failed",5],
  disconnected:["Disconnected",5],exited:["Offline",2],offline:["Offline",2],error:["Error",5],
  stopping:["Stopping",2],closing:["Closing",2],
  working:["Working",4],running:["Running",4],waiting_startup:["Connecting team tools",4],
  initializing:["Initializing",4],recovering:["Recovering",4],
  done:["Done",3],unreported:["Activity unknown",2],
  idle:["Idle",1],ready:["Ready",1],empty:["No roles yet",0],
};
const priority = status => states[status]?.[1] ?? 2;
export const roleLabel = (status,translate=teamText) => translate(states[status]?.[0] ?? "Activity unknown");
export const teamStatus = team => team.roles.reduce((top,r) =>
  priority(r.status)>priority(top) ? r.status : top,"empty");
export function roleColor(t,status) {
  const n = priority(status);
  return n>=5 ? t.blocked : n===4 ? t.working : n===3 ? t.done : n===1 ? t.idle || t.dim : t.dim;
}
export function agentState(status) {
  const n = priority(status);
  return n>=5 ? "blocked" : n===4 ? "working" : n===3 ? "done" : n===2 ? "unreported" : "idle";
}
