// Display-only projections belong to the exact snapshot, never to a team ID.
// Reconnecting and role replacement can both change owners under a stable ID.
// A WeakMap drops the indexes as soon as the host snapshot is gone.
import { layoutOf, leaves } from "./layout-tree.js";

const projections=new WeakMap();
export function projection(snapshot) {
  let result=projections.get(snapshot);
  if (!result) {
    const members=new Map(), roles=new Map();
    for (const member of snapshot.team.crew.members) members.set(member.id,member);
    for (const role of snapshot.conversations) roles.set(role.member,role);
    result={members,roles};
    projections.set(snapshot,result);
  }
  return result;
}

export function tabPlan(snapshot) {
  const p=projection(snapshot);
  if (!p.tabs) {
    const tree=layoutOf(snapshot.team);
    p.tabs={groups:tree.map(leaves),key:JSON.stringify(tree,["axis","a","b"])};
  }
  return p.tabs;
}

// A broadcast is one user action. Keep its per-recipient receipts together
// without merging repeats, older records or identical message text.
export function groupMessages(feed,interactions=[]) {
  const open=new Set(interactions.map(c=>c.id));
  const rows=[], groups=new Map();
  for (let i=feed.length-1; i>=0; i--) {
    const msg=feed[i];
    if (msg.kind==="question" && open.has(msg.id)) continue;
    if (msg.group && msg.sender==="user") {
      let group=groups.get(msg.group);
      if (!group) {
        group=[];
        groups.set(msg.group,group);
        rows.push(group);
      }
      group.push(msg);
    } else rows.push([msg]);
  }
  return rows;
}

export function turns(snapshot) {
  const p=projection(snapshot);
  return p.turns ??= groupMessages(snapshot.feed,snapshot.interactions ?? []);
}
