import { closeOverlay, cn, notify } from "herdr";
import { localWorkspace } from "./workspace-folders.js";
import { teamsEnabled } from "./teams.js";

// The host owns the native picker. Bind it to the right-clicked row, even
// when another workspace is active or the popup redraws while Git loads.
export function folderItems({space,machine,project,overlay}) {
  if (machine || !overlay || typeof project!=="string") return [];
  let used = false;
  const label = "Change workspace folder…";
  const tip = cn({op:"translate",text:teamsEnabled() ? "New teams use this folder. Existing sessions keep their folders." : "Existing sessions keep their folders."});
  return [{label,icon:"folder",tip:[tip,project].filter(Boolean).join("\n"),action:()=>{
    if (used) return;
    used = true;
    try {
      const w = localWorkspace(space);
      if (!w || (w.folder ?? "")!==project) throw Error("Workspace changed");
      cn({op:"workspace_folder_pick",space,project});
    } catch {
      notify({level:"error",title:cn({op:"translate",text:"Workspace changed. Open its menu again."})});
    } finally {
      closeOverlay(overlay);
    }
  }}];
}
