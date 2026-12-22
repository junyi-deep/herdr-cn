import { checking, cn } from "herdr";
import { findNode } from "./sidebar.js";

export const TEAM_PANEL = { id: "herdr-cn", label: "Role sessions", icon: "mods/workspace-chrome/team.svg", width: 92 };

// A team shares its workspace's team-panel choice, separate from ordinary tabs.
// Missing means open roles on first entry. A saved null explicitly means hidden.
const key = space => "cn.team-panel." + space;

export function rememberTeamPanel(space, value) {
  if (space && !checking()) localStorage.setItem(key(space), JSON.stringify(value));
}

function teamChoice(space, enabled) {
  try {
    const raw = localStorage.getItem(key(space));
    const saved = raw == null ? undefined : JSON.parse(raw);
    if (saved === null || enabled.includes(saved)) return saved;
  } catch {}
  return TEAM_PANEL.id;
}

export function syncTeamPanel(tabs, root, space, selected, shown, enabled, cx) {
  const { id } = TEAM_PANEL;
  tabs.teamsEnabled = checking() || cn({op:"team_enabled"})?.enabled!==false;
  const team = tabs.teamsEnabled && space && selected && findNode(root, id) &&
    cn({ op: "team_views" })?.some(view => view.active && view.space === space && view.tab === selected && view.page === "team");
  if (team) {
    if (tabs.teamSpace !== space) {
      tabs.teamSpace = space;
      const want = teamChoice(space, enabled);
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
    return TEAM_PANEL;
  }

  // Leaving a team (including a restored layout) must run the tab bar's
  // normal workspace-switch path so it reads the last saved panel.
  if (tabs.teamSpace || (tabs.space === undefined && shown === id)) {
    tabs.teamSpace = null;
    tabs.space = null;
  }
  return null;
}
