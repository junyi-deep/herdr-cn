import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { cn } from "herdr";
import { readTeams, openTeam, roleAvatar, roleLabel, roleColor, agentState, teamStatus, contextMenu, teamMenu } from "./teams.js";

export function withTeamAgents(native, sp, grouped) {
  const bySpace = readTeams(sp);
  const active = cn({op:"team_views"})?.find(v=>v.active && v.page==="team");
  const known = new Set(native.map(a=>a.address));
  const roles = [];
  for (const w of sp) {
    for (const team of bySpace.get(w.id) ?? []) {
      const current = active?.space===w.id && active.id===team.id && active.project===team.project;
      for (const role of team.roles) {
        if (role.terminal && known.has(role.terminal)) continue;
        // A team lives in a mod pane. Its sessions have no permanent pane,
        // and a pending launch has no terminal address to pin or focus.
        const address = role.terminal || "team:"+team.id+":"+role.member;
        roles.push({space:w.id,space_name:w.name,address,seq:0,team,role,workspace:w,
          status:agentState(role.status),
          activity:current && !active.terminal,
          focused:current && !!role.terminal && active.terminal===role.terminal});
        if (role.terminal) known.add(role.terminal);
      }
    }
  }
  if (!roles.length) return native;
  const list = [...native,...roles];
  if (grouped) {
    const order = new Map(sp.map((w,i)=>[w.id,i]));
    list.sort((a,b)=>(order.get(a.space)??Infinity)-(order.get(b.space)??Infinity));
  }
  return list;
}

// Group visible roles only within the current workspace section. In the
// priority list each role stays in the section for its own status.
export function groupRoleRows(t, members, folded, ageFor) {
  const teams = new Map();
  for (const {agent} of members) {
    if (!agent.role) continue;
    if (!teams.has(agent.team.id)) teams.set(agent.team.id, []);
    teams.get(agent.team.id).push(agent);
  }
  return agent => {
    const roles = teams.get(agent.team.id);
    if (roles?.length > 1) return roles[0] === agent ? teamRows(t, roles, folded, ageFor) : [];
    return [roleRow(t, agent, false, ageFor)];
  };
}

function teamRows(t, roles, foldedTeams, ageFor) {
  const {workspace,team,activity} = roles[0];
  const id = "agent-team-"+workspace.id+"-"+team.id;
  const folded = foldedTeams.has(id);
  const selected = activity || (folded && roles.some(a=>a.focused));
  const status = teamStatus({roles:roles.map(a=>a.role)});
  const toggle = cn({op:"translate",text:folded ? "Expand roles" : "Collapse roles"})+" · "+team.name;
  const title = [cn({op:"translate",text:"Open team activity"}),team.name,roleLabel(status)].join(" · ");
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
  return folded ? [parent] : [parent,...roles.map(a=>roleRow(t,a,false,ageFor,true))];
}

export function roleRow(t, a, rail, ageFor, nested = false) {
  const {role,team,workspace} = a;
  const name = role.display_name || "@"+role.member;
  const tip = [workspace.name,team.name,role.display_name,"@"+role.member,roleLabel(role.status)].filter(Boolean).join(" · ");
  return contextMenu(h_flex(),teamMenu(team,role)).id("agent-role-"+team.id+"-"+role.member).role("button").tab_index(0)
    .accessibility_label(tip).tooltip(tip).h(30).px(rail?2:8).gap(rail?3:7).rounded(7)
    .when(nested,el=>el.pl(32))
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
