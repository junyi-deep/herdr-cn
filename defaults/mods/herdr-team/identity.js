// New routes and assets use the shipped identity. Only reading a persisted
// dock selection accepts the old key. It is never used to grant permissions.
import { openOverlay } from "herdr";

export const teamMod = "herdr-team";
export const teamAssets = "mods/"+teamMod+"/";

export function rolePanel(node) {
  if (!node || node.hidden) return false;
  if (node.id==="panel-body") {
    const active=node.children?.find(child=>child.id===node.active);
    if (active?.hidden || (node.children && !active)) return false;
    if (active?.content) {
      const {mod,props}=active.content;
      return (mod===teamMod || mod==="herdr-cn") && props?.docked===true;
    }
    return node.active===teamMod || node.active==="herdr-cn";
  }
  return (node.children ?? []).some(rolePanel);
}

export function openTeamOverlay(width,props,height) {
  return openOverlay({mod:teamMod,kind:"dialog",frame:"none",modal:true,width,
    ...(height===undefined ? {} : {height}),props});
}
