import { div, image, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { checking, cn, run, shared, setShared } from "herdr";
import { SpaceCategories } from "./categories.js";
import { teamTip } from "./workspace-folders.js";
import { editTeam } from "./team-actions.js";
import { TEAM_MOD, isTeamMod, openTeam, readTeams, roleAvatar, roleColor, roleLabel, teamStatus, teamText, contextMenu, teamMenu, teamsEnabled } from "./teams.js";

const sessionFilterKey = "cn.workspace.filter";
const sessionTypes = ["teams","agents","commands"];

export function sessionFilter() {
  // Previous versions stored either "all" or the single selected type.
  // An explicit empty array means hide all sessions, retaining workspace rows.
  // Keep the original filter (including team-only) intact across toggles.
  const enabled = teamsEnabled();
  const key = enabled ? sessionFilterKey : sessionFilterKey+".standalone";
  const choices = enabled ? sessionTypes : sessionTypes.slice(1);
  const value = shared(key);
  const types = Array.isArray(value) ? value : [value];
  const selected = new Set(types.every(v => choices.includes(v)) ? types : choices);
  return {selected,all:selected.size===choices.length,enabled,key,choices};
}

export function toggleSessionType(type) {
  const {selected,all,key,choices} = sessionFilter();
  if (type === "all") return setShared(key,all ? [] : choices);
  if (!choices.includes(type)) return;
  if (selected.has(type)) selected.delete(type); else selected.add(type);
  setShared(key,choices.filter(value => selected.has(value)));
}

function spaceButton(t, id, label, glyph, action) {
  return h_flex().id(id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .size(24).flex_none().rounded(6).items_center().justify_center().cursor_pointer().text_color(t.muted)
    .hover(s => s.bg(t.hover).text_color(t.foreground)).focus(s => s.bg(t.selected).text_color(t.accent))
    .on_mouse_down("left", (_e,cx) => cx.stop_propagation())
    .on_click((_e,cx) => { cx.stop_propagation(); action(cx); })
    .child(svg("mods/"+(glyph === "trash" ? TEAM_MOD : "workspace-chrome")+"/"+glyph+".svg").size(15));
}

// Follow the title and lead-program rules in sheet-tabs. User names win over
// transient shell titles, including when an agent is running in a split.
function tabName(tab, lead) {
  const program = lead?.program;
  if (tab.named && tab.name !== program?.name) return tab.name;
  if (program?.agent) {
    const title = lead.title ?? "";
    const live = title.replace(/^[^\p{L}\p{N}\p{Ps}\p{Pi}]+/u,"").replace(/^\[ [!.] \] /,"").trim();
    const path = /^[~/]|^[A-Za-z]:\\/.test(title.replace(/^[^\p{L}\p{N}~/]+/u,""));
    if (live && !path && !live.includes("@") && live !== lead.terminal &&
        live !== program.name && live.toLowerCase() !== program.key) return live;
  }
  return program?.name || lead?.name || (lead?.mod && lead.title) || "Terminal";
}

// Only the outer row paints selection and hover, including when the link
// sits between the disclosure and delete buttons.
function branchSurface(el, t, selected) {
  return selected ? el.bg(t.selected) : el.hover(s => s.bg(t.hover));
}

function branchLink(t, id, label, selected, action, nested = false) {
  return h_flex().id(id).role("button").tab_index(0).accessibility_label(label).tooltip(label)
    .aria_selected(selected).min_w(0).gap(6).items_center().rounded(7).cursor_pointer().text_size(12.5)
    .text_color(selected ? t.foreground : t.muted)
    .when(!nested, el => branchSurface(el, t, selected))
    .focus(s => (nested ? s : s.bg(t.selected)).text_color(t.accent))
    .on_click((_e,cx) => { cx.stop_propagation(); action(); });
}

const lamp = (t, status) => div().size(7).rounded_full().flex_none().bg(roleColor(t,status));
const caption = name => div().flex_1().min_w(0).truncate().child(name);
const indent = tree => tree ? 54 : 32;

// One instance per workspace sidebar. The parent owns machine grouping,
// drag targets and the scroll index. Only the fold choices survive a draw.
export class WorkspaceTree {
  constructor(save) {
    this.save = save;
    this.categories = new SpaceCategories(save);
    try { this.foldedTeams = new Set(JSON.parse(localStorage.getItem("teams.folded") ?? "[]")); } catch { this.foldedTeams = new Set(); }
    try { this.foldedRoles = new Set(JSON.parse(localStorage.getItem("roles.folded") ?? "[]")); } catch { this.foldedRoles = new Set(); }
  }

  foldAll(closed,sp) {
    this.foldedTeams = new Set(closed ? sp.map(w => w.id) : []);
    this.save("teams.folded",[...this.foldedTeams]);
    if (!closed) {
      this.foldedRoles.clear();
      this.save("roles.folded",[]);
    }
    if (!closed && this.categories.visible) {
      this.categories.folded.clear();
      this.save("categories.folded",[]);
    }
  }

  // Index the same pane snapshot used for git grouping once for all machines.
  snapshot(t, sp, ps) {
    this.categories.refresh(sp);
    this.filter = sessionFilter();
    const {selected:types,all,enabled} = this.filter;
    const showTeams = enabled && types.has("teams");
    let visible = showTeams ? this.categories.visibleSpaces(sp) : [];
    // Under All, one real tab is enough to draw a closed workspace's
    // disclosure. A workspace with no open tab may still have saved teams.
    if (all && this.foldedTeams.size)
      visible = visible.filter(w => !w.tabs?.length || !this.foldedTeams.has(w.id));
    const teams = readTeams(visible,showTeams);
    if (!types.size) return () => ({hasChildren:false, selectedAt:-1, children:[]});
    const teamViews = new Map(), leads = new Map();
    for (const p of ps) {
      const current = leads.get(p.tab);
      if (!current || (!current.program?.agent && p.program?.agent) ||
          (!current.terminal && p.terminal && !current.program?.agent)) leads.set(p.tab, p);
    }
    const views = checking() || !enabled ? [] : cn({op:"team_views"});
    for (const view of views ?? []) {
      if (view.page !== "team") continue;
      if (!teamViews.has(view.tab)) teamViews.set(view.tab, []);
      teamViews.get(view.tab).push(view);
    }
    return ({w, tree}) => {
      const local = w.machine ? [] : teams.get(w.id) ?? [];
      const folded = this.foldedTeams.has(w.id);
      // Do not build discarded role rows for a closed workspace.
      if (folded && (local.length || all && enabled))
        return {hasChildren:!!(local.length || w.tabs?.length),selectedAt:-1,children:[]};
      const entries = this.branches(w,local,teamViews,leads,folded);
      if (folded) return {hasChildren:entries.length>0,selectedAt:-1,children:[]};
      const children = entries.map(({tab, team, role, selected}) => {
        if (tab) return this.tabRow(t, tree, tab, leads.get(tab.id), selected, w.id);
        if (role) return this.roleRow(t, w, tree, team, role, selected);
        return this.teamRow(t, w, tree, team, selected);
      });
      return {
        hasChildren: entries.length > 0,
        selectedAt: entries.findIndex(child => child.selected),
        children,
      };
    };
  }

  controls(t, w, hasChildren) {
    const folded = this.foldedTeams.has(w.id);
    return h_flex().flex_none().items_center()
      .when(hasChildren, bar => bar.child(spaceButton(t, "space-teams-toggle-"+w.id,
        folded ? "Expand tabs" : "Collapse tabs", folded ? "chevron-right" : "chevron-down", cx => {
          if (folded) this.foldedTeams.delete(w.id); else this.foldedTeams.add(w.id);
          this.save("teams.folded", [...this.foldedTeams]);
          cx.notify();
        })))
      .when(!w.machine, bar => bar
        .when(this.filter?.enabled ?? teamsEnabled(),el=>el.child(spaceButton(t, "space-team-new-"+w.id, "New team", "team", () => openTeam(w))))
        .child(spaceButton(t, "space-tab-new-"+w.id, "New session", "plus", () => run("tab.new", {space:w.id}))));
  }

  // Keep real tab order. A team pane occupies its tab's slot, and teams whose
  // views were closed stay available after the open tabs. Names can repeat.
  branches(w, teams, teamViews, leads, folded) {
    const entries = [];
    const {selected:types,all,enabled} = this.filter;
    const remaining = new Map();
    for (const team of teams) remaining.set(team.id,team);
    const addTeam = (team, active, terminal) => {
      const roles = this.foldedRoles.has(team.id) ? [] : team.roles;
      const shown = active && terminal && roles.find(role => role.terminal === terminal);
      entries.push({team, selected:active && !shown});
      for (const role of roles) entries.push({team, role, selected:role === shown});
    };
    for (const tab of w.tabs ?? []) {
      const views = teamViews.get(tab.id);
      // Match whole tabs before building any roles. A split with an agent
      // is one agent tab. A hidden team is never a standalone terminal.
      if (!types.has("teams") && views?.some(view => view.space === w.id)) continue;
      const matches = views?.filter(view => view.space === w.id &&
        remaining.has(view.id) && remaining.get(view.id).project === view.project);
      const active = Boolean(w.active && tab.active);
      if (!matches?.length) {
        const lead = leads.get(tab.id);
        if (!enabled && isTeamMod(lead?.mod)) continue;
        if (!all && !(lead?.program?.agent ? types.has("agents") : types.has("commands") && lead?.terminal)) continue;
        entries.push({tab,selected:active});
        if (folded) return entries;
        continue;
      }
      const focused = matches.find(view => view.active) ?? matches[0];
      for (const view of matches) {
        const team = remaining.get(view.id);
        if (!team) continue;
        remaining.delete(view.id);
        addTeam(team, active && focused === view, view.terminal);
      }
    }
    for (const team of remaining.values()) addTeam(team,false);
    return entries;
  }

  tabRow(t, tree, tab, lead, selected, space) {
    const name = tabName(tab,lead);
    const label = tab.status ? name+" · "+roleLabel(tab.status) : name;
    const program = lead?.program;
    const graphic = program?.icon ? (program.tint ? svg(program.icon) : image(program.icon))
      : svg("mods/workspace-chrome/"+(isTeamMod(lead?.mod) ? "team" : lead?.mod ? "layers" : "terminal")+".svg");
    return contextMenu(branchLink(t,"space-tab-"+tab.id,label,selected,() => run("tab.select",{id:tab.id})),
      {menu:"tab",space,tab:tab.id})
      .h(28).pl(indent(tree)).pr(9).flex_none()
      .child(graphic.size(14).flex_none()).child(caption(name))
      .when(Boolean(tab.status), el => el.child(lamp(t,tab.status)));
  }

  teamRow(t, w, tree, team, selected) {
    const id = "space-team-"+w.id+"-"+team.id;
    const folded = this.foldedRoles.has(team.id);
    const status = teamStatus(team);
    const title = teamTip(w,team,team.name+" · "+roleLabel(status));
    const remove = () => editTeam(team, "remove");
    const label = teamTip(w,team,teamText("Delete team")+" · "+team.name);
    return branchSurface(h_flex(), t, selected)
      .h(28).pl(indent(tree)-24).pr(3).items_center().flex_none().min_w(0).rounded(7)
      .when(team.roles.length > 0, el => el.child(spaceButton(t,id+"-toggle",
        teamText(folded ? "Expand roles" : "Collapse roles")+" · "+team.name,
        folded ? "chevron-right" : "chevron-down", cx => {
          if (folded) this.foldedRoles.delete(team.id); else this.foldedRoles.add(team.id);
          this.save("roles.folded",[...this.foldedRoles]);
          cx.notify();
        })))
      .child(contextMenu(branchLink(t,id,title,selected,() => openTeam(w,team),true),teamMenu(team))
        .h_full().flex_1().pl(team.roles.length ? 0 : 24).pr(4)
        .child(svg("mods/workspace-chrome/team.svg").size(14).flex_none().text_color(selected ? t.accent : t.dim))
        .child(caption(team.name)).child(lamp(t,status)))
      .child(spaceButton(t,id+"-delete",label,"trash",remove));
  }

  roleRow(t, w, tree, team, role, selected) {
    const name = role.display_name || "@"+role.member;
    const label = teamTip(w,team,[role.display_name,"@"+role.member,roleLabel(role.status)].filter(Boolean).join(" · "));
    return contextMenu(branchLink(t,"space-role-"+w.id+"-"+team.id+"-"+role.member,label,selected,() => openTeam(w,team,role)),teamMenu(team,role))
      .h(27).pl(indent(tree)+20).pr(9).flex_none()
      .child(roleAvatar(t,role,19)).child(caption(name)).child(lamp(t,role.status));
  }
}
