// Pure tree transforms. Preserve the original draft for Reset and stale-write checks.
export const share=node=>node.ratio ?? 50;
const validRatio=n=>n===undefined || (Number.isInteger(n) && n>=10 && n<=90);
export function withRatio(node,path,ratio) {
  if (!path) {
    const next={...node,ratio};
    if (ratio===50) delete next.ratio;
    return next;
  }
  const child=path[0];
  return {...node,[child]:withRatio(node[child],path.slice(1),ratio)};
}

export const layoutOf = team => team.layout ?? team.crew.members.map(m=>m.id);
function collect(node,out) {
  if (typeof node==="string") out.push(node);
  else { collect(node.a,out); collect(node.b,out); }
}
export function leaves(node) {
  const out=[];
  collect(node,out);
  return out;
}

// A single traversal yields the tab number for every card in the editor.
export function tabIndex(tree) {
  const index=new Map();
  tree.forEach((node,i)=>{
    for (const id of leaves(node)) index.set(id,i);
  });
  return index;
}
export const depth=n=>typeof n==="string" ? 0 : 1+Math.max(depth(n.a),depth(n.b));
export const namesFor=(owner,tree)=>tree.map((_,i)=>owner?.tab_names?.[i] || "");
export const draft=(tree,names)=>({tree,names:names || tree.map(()=>"")});
export function expected(team) {
  const tree=layoutOf(team);
  return {expected_layout:tree,expected_tab_names:namesFor(team,tree)};
}
export const validName=s=>typeof s==="string" && [...s].length<=64 && !/[\u0000-\u001f\u007f-\u009f]/u.test(s);

// Use stable draft keys for template rows. An ID can be edited, or temporarily
// empty. Removing a leaf collapses its old split, preserving the surviving tab.
function mapTree(node,map) {
  if (typeof node==="string") return map(node);
  const a=mapTree(node.a,map), b=mapTree(node.b,map);
  return a==null || b==null ? a ?? b : {...node,a,b};
}
export function remap(d,map,ids=[]) {
  const tree=[], names=[];
  d.tree.forEach((n,i)=>{
    const next=mapTree(n,map);
    if (next!=null) { tree.push(next); names.push(d.names[i]); }
  });
  const present=new Set(tree.flatMap(leaves));
  for (const id of ids) if (!present.has(id)) { tree.push(id); names.push(""); }
  return draft(tree,names);
}

export function validLayout(original,{tree,names}) {
  if (!Array.isArray(tree) || !Array.isArray(names) ||
      tree.length!==names.length || !names.every(validName)) return false;
  const remaining=new Set(original.flatMap(leaves));
  const valid=(node,level)=>typeof node==="string" ? remaining.delete(node) :
    level<8 && ["row","column"].includes(node?.axis) && validRatio(node.ratio) && valid(node.a,level+1) && valid(node.b,level+1);
  return tree.every(n=>valid(n,0)) && !remaining.size;
}

export function moveTab(d,from,to,side) {
  const tabs=tabIndex(d.tree);
  const src=tabs.get(from) ?? -1, dst=tabs.get(to) ?? -1;
  if (src<0 || (dst<0 && side!=="last") || (side==="join" && dst===src) ||
      (side!=="before" && to===from)) return;
  const tree=[...d.tree],names=[...d.names];
  const reduced=mapTree(tree[src],id=>id===from ? null:id);
  const name=reduced==null ? names[src] : "";
  if (reduced==null) { tree.splice(src,1); names.splice(src,1); }
  else tree[src]=reduced;
  const i=side==="last" ? tree.length : dst-(reduced==null && src<dst ? 1:0);
  if (side==="before" || side==="last") {
    tree.splice(i,0,from); names.splice(i,0,name);
  } else if (side==="join") tree[i]={axis:"row",a:tree[i],b:from};
  else {
    const first=side==="left" || side==="top";
    tree[i]=mapTree(tree[i],id=>id!==to ? id : {axis:["left","right"].includes(side)?"row":"column",
      a:first ? from:to,b:first ? to:from});
  }
  return {tree,names,index:i};
}
