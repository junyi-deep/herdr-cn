import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { cn } from "herdr";
import { teamTip } from "./workspace-folders.js";
import { readTeams, openTeam, roleAvatar, roleLabel, roleColor, agentState, teamStatus, teamText, contextMenu, teamMenu, teamsEnabled } from "./teams.js";

export function withTeamAgents(view, native, sp, grouped) {
  view.hasRoles = false;
  const bySpace = readTeams(sp,teamsEnabled());
  if (!bySpace.size) return native;
  const active = cn({op:"team_views"})?.find(v=>v.active && v.page==="team");
  const verified = new Map();
  const roles = [];
  for (const w of sp) {
    if (w.machine) continue;
    const workspace = {id:w.id,name:w.name,folder:w.folder};
    for (const team of bySpace.get(w.id) ?? []) {
      const current = active?.space===w.id && active.id===team.id && active.project===team.project;
      for (const role of team.roles) {
        // A Core address can be reused. The host verifies live route labels
        // against the runtime before a role may replace an ordinary pane.
        if (role.verified_terminal === true) verified.set(role.terminal,w.id);
        // Keep age, pin and helper bookkeeping separate from native terminals,
        // including while a restart is still checking the original session.
        const address = "team:"+JSON.stringify([w.id,team.id,role.member]);
        roles.push({space:w.id,space_name:w.name,address,seq:0,team,role,workspace,
          status:agentState(role.status),
          activity:current && !active.terminal,
          focused:current && !!role.terminal && active.terminal===role.terminal});
      }
    }
  }
  if (!roles.length) return native;
  view.hasRoles = true;
  const list = native.filter(a=>!a.space || verified.get(a.address)!==a.space);
  if (!grouped) return list.concat(roles);
  // Stable workspace order, with unknown workspaces last. Avoid sorting the
  // native agents a second time just to insert their workspace's role rows.
  const buckets = new Map(), rest = [];
  for (const w of sp) buckets.set(w.id,[]);
  for (const a of list) (buckets.get(a.space) ?? rest).push(a);
  for (const a of roles) buckets.get(a.space).push(a);
  const result = [];
  for (const bucket of buckets.values()) for (const a of bucket) result.push(a);
  return result.concat(rest);
}

// A role already represented under its team is not also a native helper.
export function helperTerminals(all, list) {
  const verified = new Set();
  for (const a of list) if (a.role?.verified_terminal === true) verified.add(a.role.terminal);
  if (!verified.size) return all;
  // A retained native pane (different or unknown workspace) keeps its tree.
  for (const a of list) if (!a.role) verified.delete(a.address);
  return all.filter(k=>!verified.has(k.address));
}

// Group after native sorting, before the list is divided into sections.
// The first member holds the team's position and highest priority. Children
// keep their own status, age and navigation target.
export function groupRoleRows(items, urgency) {
  const rows = [];
  const teams = new Map();
  for (const item of items) {
    const {agent} = item;
    if (!agent.role) { rows.push(item); continue; }
    const key = JSON.stringify([agent.space,agent.team.id]);
    let group = teams.get(key);
    if (!group) {
      group = {...agent,roles:[]};
      teams.set(key,group);
      rows.push({...item,agent:group});
    }
    // Collapsed workspace sections still show the most urgent status.
    if (urgency(agent.status)>urgency(group.status)) group.status = agent.status;
    group.roles.push(agent);
  }
  return rows;
}

export function teamRows(t, agent, foldedTeams, ageFor, byPriority) {
  const {workspace,team,activity,roles} = agent;
  if (roles.length===1) return [roleRow(t,agent,false,ageFor)];
  const id = "agent-team-"+workspace.id+"-"+team.id;
  const folded = foldedTeams.has(id);
  const selected = activity || (folded && roles.some(a=>a.focused));
  const status = byPriority ? agent.role.status : teamStatus(team);
  const toggle = teamText(folded ? "Expand roles" : "Collapse roles")+" · "+team.name;
  const title = teamTip(workspace,team,[teamText("Open team activity"),team.name,roleLabel(status)].join(" · "));
  const button = (suffix,tip,action)=>h_flex().id(id+suffix).role("button").tab_index(0)
    .accessibility_label(tip).tooltip(tip).items_center().rounded(7).cursor_pointer()
    .border_1().border_color("#00000000").focus(s=>s.border_color(t.accent))
    .on_click((_e,cx)=>{ cx.stop_propagation(); action(cx); });
  const parent = h_flex().id(id).h(30).min_w(0).flex_none().items_center().rounded(7)
    .when(selected,el=>el.bg(t.selected)).when(!selected,el=>el.hover(s=>s.bg(t.hover)))
    .child(button("-toggle",toggle,cx=>{
      if (folded) foldedTeams.delete(id); else foldedTeams.add(id);
      cx.notify();
    }).size(24).flex_none().justify_center().text_color(t.muted).hover(s=>s.bg(t.hover))
      .child(svg("mods/workspace-chrome/chevron-"+(folded?"right":"down")+".svg").size(14)))
    .child(contextMenu(button("-feed",title,()=>openTeam(workspace,team)),teamMenu(team)).aria_selected(selected)
      .h_full().min_w(0).flex_1().pr(8).gap(7)
      .child(svg("mods/workspace-chrome/team.svg").size(15).flex_none().text_color(t.dim))
      .child(div().flex_1().min_w(0).truncate().font_medium().text_color(t.foreground).child(team.name))
      .child(div().text_size(11).text_color(t.dim).flex_none().child(String(roles.length)))
      .child(div().size(7).rounded_full().flex_none().bg(roleColor(t,status))));
  return folded ? [parent] : [parent,...roles.map((a,i)=>roleRow(t,a,false,ageFor,i===roles.length-1 ? "last" : "middle"))];
}

export function roleRow(t, a, rail, ageFor, branch) {
  const {role,team,workspace} = a;
  const nested = !!branch;
  const name = role.display_name || "@"+role.member;
  const tip = teamTip(workspace,team,[workspace.name,team.name,role.display_name,"@"+role.member,roleLabel(role.status)].filter(Boolean).join(" · "));
  return contextMenu(h_flex(),teamMenu(team,role)).id("agent-role-"+workspace.id+"-"+team.id+"-"+role.member).role("button").tab_index(0)
    .accessibility_label(tip).tooltip(tip).h(30).px(rail?2:8).gap(rail?3:7).rounded(7)
    .when(nested,el=>el.pl(12).child(div().w(12).h(branch==="last"?15:30).self_start().flex_none()
      .border_l(1.5).border_color(t.input).child(div().w_full().h(15).border_b(1.5).border_color(t.input))))
    .items_center().justify_center().min_w(0).flex_none().cursor_pointer()
    .when(a.focused,el=>el.bg(t.selected)).hover(s=>s.bg(t.hover))
    .border_1().border_color("#00000000").focus(s=>s.border_color(t.accent))
    .on_click(()=>openTeam(workspace,team,role))
    .child(roleAvatar(t,role,19))
    .when(!rail,el=>el.child(div().min_w(0).when(nested,e=>e.flex_1()).when(!nested,e=>e.max_w(112))
        .truncate().text_color(t.foreground).child(name))
      .when(!nested,e=>e.child(div().min_w(0).flex_1().truncate().text_color(t.dim).child("· "+team.name)))
      .child(div().text_size(11).text_color(t.dim).flex_none().child(ageFor(a))))
    .child(div().size(7).rounded_full().flex_none().bg(roleColor(t,role.status)));
}

// Capture only the sections and live helper families represented by this
// view. Preserve Core's native ordering, helper ownership and forced alerts.
export function agentFolder(view,groups,helpers,readChoices,writeChoices) {
  const ids = [], parents = [];
  let idle = false;
  for (const {id,state,members} of groups) {
    if (state === "idle") idle = true;
    else ids.push(id);
    for (const {agent} of members) {
      if (agent.roles?.length > 1) ids.push("agent-team-"+agent.workspace.id+"-"+agent.team.id);
    }
  }
  for (const [address,kids] of helpers) if (kids.length) parents.push(address);
  // Do not retain whole team, workspace or terminal snapshots in the handler.
  return closed => {
    if (closed) for (const id of ids) view.folded.add(id);
    else view.folded.clear();
    if (idle) {
      view.autoIdle = false;
      view.idleOpen = !closed;
      if (view.persist) localStorage.setItem("idle.open",String(!closed));
    }
    if (!parents.length) return;
    const choices = readChoices();
    let changed = false;
    for (const address of parents) if (choices[address] !== closed) {
      choices[address] = closed;
      changed = true;
    }
    if (changed && view.persist) writeChoices(choices);
  };
}
