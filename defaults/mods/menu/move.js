import { closeOverlay, panes, props, spaces } from "herdr";

// Capture the choices once. The host resolves the source from the live popup,
// checking its tab / pane / terminal again before presenting a destination.
export function moveItems(p) {
  const target = p?.target;
  if (!target || target.teamSeat != null) return [];
  if (p.tab === "tab") {
    const owner = spaces().find(s => s.id === target.space && s.tabs.some(t => t.id === target.id));
    if (!owner || panes().some(a => a.tab === target.id && a.mod === "herdr-team")) return [];
    return [
      ["Move to workspace…", "workspace_move_open", {kind:"tab", icon:"folder"}],
      ...(!owner.machine ? [["Move to new workspace…", "workspace_move_open", {kind:"new-space", icon:"folder-plus"}]] : []),
    ];
  }
  if (p.tab !== "pane" || (!target.terminal && !target.mod)) return [];
  const all = panes();
  const pane = all.find(a => a.pane === target.pane && a.terminal === target.terminal && (a.mod ?? null) === (target.mod ?? null));
  if (!pane || all.some(a => a.tab === pane.tab && a.mod === "herdr-team")) return [];
  // movable is false while zoomed, even when other panes are present.
  const split = all.some(a => a.tab === pane.tab && a.pane !== pane.pane);
  return [
    ["Move to tab…", "workspace_move_open", {kind:"pane", icon:"panel-right"}],
    ...(split ? [["Move to new tab", "workspace_move_open", {kind:"new-tab", icon:"plus"}]] : []),
  ];
}

export function menuKey(menu, list, e, cx, row = menu.at) {
  if (e.key === "up" || e.key === "down") {
    menu.at = (row + (e.key === "up" ? list.length - 1 : 1)) % list.length;
    menu.handle.focus();
    menu.scroll.scroll_to_item(menu.at);
  } else if (e.key === "enter" || e.key === "space") menu.choose(list[row]);
  else if (e.key === "escape") closeOverlay(props().overlay);
  else return;
  cx.stop_propagation();
  cx.notify();
}
