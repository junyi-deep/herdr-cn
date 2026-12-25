import { cn, spaces } from "herdr";

// The origin is where the editor lives. The destination is the user's
// selection, which may be an inactive workspace with the same display name.
export function creationOrigin(view) {
  const {space,project} = view.scope, origin = view.options;
  const all = spaces(), target = all.find(s=>s.id===space && !s.machine);
  const home = all.find(s=>s.id===origin.space && !s.machine && s.active);
  const pane = view.view?.pane;
  if (!pane || !home || !target || !project || (target.folder ? target.folder!==project : view.oneOff!==view.scope) ||
      (home.folder || "")!==(origin.project || "")) return;
  if (cn({op:"team_views"}).some(v=>v.active && v.page==="create" && v.space===home.id &&
      v.pane===pane && (v.create_entry ?? 0)===(view.lastEntry ?? 0) && (v.project || "")===(origin.project || ""))) return pane;
}
