import { cn } from "herdr";
import { findNode } from "./sidebar.js";

export const TEAM_PANEL = { id: "herdr-cn", label: "Role sessions", icon: "mods/workspace-chrome/team.svg", width: 92 };

// The role panel is temporary. Open it once on entering a team tab, then
// respect manual panel changes until the user switches tabs.
export function syncTeamPanel(tabs, root, selected, shown, cx) {
  const { id } = TEAM_PANEL;
  if (selected && findNode(root, id) &&
      cn({ op: "team_views" })?.some(view => view.active && view.tab === selected && view.page === "team")) {
    if (tabs.teamTab !== selected && shown !== id) tabs.showPanel(id, cx);
    tabs.teamTab = selected;
    return TEAM_PANEL;
  }

  // Leaving a team (including a restored layout) must run the tab bar's
  // normal workspace-switch path so it reads the last saved panel.
  if (tabs.teamTab || (tabs.space === undefined && shown === id)) {
    tabs.teamTab = null;
    tabs.space = null;
  }
  return null;
}
