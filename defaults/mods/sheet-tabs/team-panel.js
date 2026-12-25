import { checking, cn } from "herdr";
import { findNode } from "./sidebar.js";

export const TEAM_PANEL = { id: "herdr-team", label: "Role sessions", icon: "mods/workspace-chrome/team.svg", width: 92 };
const legacyPanel = { ...TEAM_PANEL, id: "herdr-cn" };
export const teamId = id => id === TEAM_PANEL.id || id === legacyPanel.id;

export function panelContext(tabs,root,space,selected,enabled,cx,shownPanel) {
  const panel = findNode(root,"panel"), body = findNode(root,"panel-body");
  const extra = syncTeamPanel(tabs,body,space?.id,selected,shownPanel(panel,body),enabled,cx);
  const panelSpace = extra ? null : space;
  const panelWidths = (extra?.width ?? 0) + (enabled.includes("files") ? 64 : 0) + (enabled.includes("changes") ? 86 : 0);
  const iconPadding = 7;
  const iconCount = enabled.filter(panel => panel === "files" || panel === "changes").length + (extra ? 1 : 0);
  return {panel,body,extra,panelSpace,panelWidths,iconPadding,iconWidths:iconCount * (14 + 2 * iconPadding)};
}

// A team shares its workspace's team-panel choice, separate from ordinary tabs.
// Missing means open roles on first entry. A saved null explicitly means hidden.
const key = space => "cn.team-panel." + space;

export function rememberTeamPanel(space, value) {
  if (space && !checking()) localStorage.setItem(key(space), JSON.stringify(value));
}

function teamChoice(space, enabled, panel) {
  try {
    const raw = localStorage.getItem(key(space));
    const saved = raw == null ? undefined : JSON.parse(raw);
    if (saved === null || (!teamId(saved) && enabled.includes(saved))) return saved;
  } catch {}
  // Panel IDs belong to the layout, not the Mod. A restored custom layout
  // may retain the old ID even after the installed Mod has been updated.
  return panel.id;
}

// The stack selects direct child IDs, which can belong to unrelated Mods in
// a custom layout. Prefer the docked Mod, falling back to an ID only where
// the layout snapshot omits content entirely.
function rolePanel(body) {
  const children = body?.children;
  if (Array.isArray(children)) {
    const actual = children.find(c => c.id && teamId(c.content?.mod) && c.content.props?.docked === true)
      ?? children.find(c => teamId(c.id) && teamId(c.content?.mod) && c.content.props?.docked !== false);
    if (actual) return {...TEAM_PANEL,id:actual.id};
  }
  for (const panel of [TEAM_PANEL,legacyPanel]) {
    const node = Array.isArray(children) ? children.find(c=>c.id===panel.id) : findNode(body,panel.id);
    if (node && node.content == null) return panel;
  }
}

export function syncTeamPanel(tabs, body, space, selected, shown, enabled, cx) {
  tabs.teamsEnabled = checking() || cn({op:"team_enabled"})?.enabled!==false;
  const panel = rolePanel(body);
  const team = tabs.teamsEnabled && space && selected && panel &&
    cn({ op: "team_views" })?.some(view => view.active && view.space === space && view.tab === selected && view.page === "team");
  if (team) {
    if (tabs.teamSpace !== space || tabs.teamPanel !== panel.id) {
      tabs.teamSpace = space;
      tabs.teamPanel = panel.id;
      const want = teamChoice(space, enabled, panel);
      tabs.teamShown = want;
      // An outstanding command may still change the panel after this paint.
      if (shown !== want || (tabs.pending && tabs.pending.want !== want)) tabs.showPanel(want, cx);
    } else if (tabs.pending?.want === shown) {
      tabs.pending = null;
      tabs.teamShown = shown;
    } else if (!tabs.pending && tabs.teamShown !== shown) {
      // Also remember a keyboard shortcut or the panel's own close button.
      tabs.teamShown = shown;
      rememberTeamPanel(space, shown);
    }
    return panel;
  }

  // Leaving a team (including a restored layout) must run the tab bar's
  // normal workspace-switch path so it reads the last saved panel.
  if (tabs.teamSpace || (tabs.space === undefined && panel && panel.id === shown)) {
    tabs.teamSpace = null;
    tabs.teamPanel = null;
    tabs.space = null;
  }
  return null;
}
