import { cn, spaces } from "herdr";

export const workspaceTip = w => [w.name,w.folder].filter(Boolean).join("\n");
export const workspaceMenu = w => ({menu:"space",space:w.id,machine:w.machine ?? null,project:w.folder ?? ""});
export const localWorkspace = space => spaces().find(w=>w.id===space && !w.machine);

// A saved team stays in its original project. Only the host can identify
// previous roots. Never infer them from a terminal's cwd or a team title.
export function previousFolders() {
  return cn({op:"workspace_folders"}) ?? {};
}

export function belongsToWorkspace(w,project,history) {
  if (!w || w.machine || !project) return false;
  if (!w.folder || w.folder===project) return true;
  const previous = (history ?? previousFolders())[w.id];
  return Array.isArray(previous) && previous.includes(project);
}

export function teamTip(w,team,text) {
  return w.folder && team.project!==w.folder ? text+"\n"+team.project : text;
}
