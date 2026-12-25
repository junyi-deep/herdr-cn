import { panes, spaces } from "herdr";
import { openMenu } from "./kit.js";

// Window and taskbar menus end in a separator and Close. Keep those together
// and attach the immutable right-click target to this popup only.
function openWithMoves(items, source, moves) {
  const menu = [...items.slice(0, -2), ...moves, ...items.slice(-2)];
  return openMenu(menu, undefined, {source});
}

export function openTabMenu(items, space, id) {
  const owner = spaces().find(s => s.id === space && s.tabs.some(t => t.id === id));
  if (!owner || panes().some(p => p.tab === id && p.mod === "herdr-team")) return openMenu(items);
  const moves = [{label:"Move to workspace…", moveKind:"tab"}];
  if (!owner.machine) moves.push({label:"Move to new workspace…", moveKind:"new-space"});
  return openWithMoves(items, {tab:"tab", target:{id, space}}, moves);
}

export function openPaneMenu(items, pane, terminal, mod) {
  if (!terminal && !mod) return openMenu(items);
  const all = panes();
  const current = all.find(p => p.pane === pane && p.terminal === terminal && (p.mod ?? null) === (mod ?? null));
  if (!current || all.some(p => p.tab === current.tab && p.mod === "herdr-team")) return openMenu(items);
  const moves = [{label:"Move to tab…", moveKind:"pane"}];
  if (all.some(p => p.tab === current.tab && p.pane !== pane)) moves.push({label:"Move to new tab", moveKind:"new-tab"});
  return openWithMoves(items, {tab:"pane", target:{pane, terminal, mod}}, moves);
}
