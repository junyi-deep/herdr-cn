import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";

test("the templates command opens the shipped herdr-team mod",()=>{
  const manifest = JSON.parse(readFileSync(new URL("../defaults/mods/herdr-team/mod.json", import.meta.url), "utf-8"));
  expect(manifest.palette[0]).toMatchObject({command:"mod.open", args:{name:"herdr-team"}});
});

import { searchCrews, searchItems, pageWindow, increments } from "../defaults/mods/herdr-team/list-model.js";
import { projection, turns, tabPlan } from "../defaults/mods/herdr-team/team-projection.js";
import { withRatio, tabIndex, validLayout, leaves } from "../defaults/mods/herdr-team/layout-tree.js";

test("search does no member work on empty input or repaint and invalidates on snapshot replacement",()=>{
  let reads=0;
  const crews=Array.from({length:1000},(_,i)=>({id:i,name:"a",get members(){
    reads++;
    return [{role:"Team "+i}];
  }}));
  expect(searchCrews(crews,"")).toBe(crews);
  expect(reads).toBe(0);
  const filtered=searchCrews(crews,"team 997");
  expect(filtered[0]).toBe(crews[997]);
  for (let i=0;i<100;i++) expect(searchCrews(crews,"team 997")).toBe(filtered);
  expect(reads).toBe(1000);
  expect(searchCrews([{name:"a",id:997,members:[{role:"Other"}]}],"team 997")).toHaveLength(0);
  const items=[{search:"one"},{search:"two"}];
  expect(searchItems(items,"t")).toBe(searchItems(items,"t"));
  expect(searchItems(items,"one")[0]).toBe(items[0]);
});

test("bounded paging covers exact multiples, a trailing command and smaller replacement lists",()=>{
  for (const count of [0,1,24,25,48,1001]) {
    const indices:number[]=[];
    for(let cursor=0;cursor<count;cursor+=increments.pagedown) {
      const page=pageWindow(count,cursor);
      for(let i=page.start;i<page.end;i++) indices.push(i);
    }
    expect(indices).toEqual(Array.from({length:count},(_,i)=>i));
    expect(pageWindow(count,10000).index).toBe(Math.max(0,count-1));
    expect(pageWindow(count,-1).start).toBe(0);
  }
});

test("snapshot projections cache tabs and receipts without carrying a previous owner into a replacement",()=>{
  const snapshot={
    team:{id:"t",crew:{members:[{id:"a"},{id:"b"}]},layout:[{axis:"row",a:"a",b:"b"}]},
    conversations:[{member:"a",owner:"first"}],
    interactions:[{id:"q"}],
    feed:[{id:"q",kind:"question"},{id:"b",group:"group",sender:"user"},{id:"a",group:"group",sender:"user"}],
  };
  expect(tabPlan(snapshot).groups).toEqual([["a","b"]]);
  expect(tabPlan(snapshot)).toBe(tabPlan(snapshot));
  expect(turns(snapshot)).toEqual([[snapshot.feed[2],snapshot.feed[1]]]);
  expect(turns(snapshot)).toBe(turns(snapshot));
  const changed={...snapshot,conversations:[{member:"a",owner:"second"}],interactions:[]};
  expect(projection(changed).roles.get("a").owner).toBe("second");
  expect(projection(snapshot).roles.get("a").owner).toBe("first");
  expect(turns(changed)).toHaveLength(2);
});

test("layout indexing walks all tabs once and split edits preserve the source tree",()=>{
  const tree=[{axis:"row",a:"lead",b:{axis:"column",a:"dev",b:"qa"}},"docs"];
  expect([...tabIndex(tree)]).toEqual([["lead",0],["dev",0],["qa",0],["docs",1]]);
  const edited=withRatio(tree[0],"b",33);
  expect(leaves(edited)).toEqual(["lead","dev","qa"]);
  expect(tree[0]).not.toHaveProperty("b.ratio");
  expect(edited.b.ratio).toBe(33);
  expect(validLayout(tree,{tree:[edited,"docs"],names:["",""]})).toBeTrue();
  expect(validLayout(tree,{tree:[edited,"qa"],names:["",""]})).toBeFalse();
});

test("the team module graph is acyclic and every shipped module is reachable",()=>{
  const dir=new URL("../defaults/mods/herdr-team/",import.meta.url);
  const modules=readdirSync(dir).filter(file=>file.endsWith(".js"));
  const visited=new Set<string>();
  function visit(file:string,path:string[]) {
    if (path.includes(file)) throw Error("Cycle: "+[...path,file].join(" → "));
    if (visited.has(file)) return;
    const source=readFileSync(new URL(file,dir),"utf8");
    for (const [,dep] of source.matchAll(/\bfrom\s+["']\.\/([^"']+\.js)["']/g)) visit(dep,[...path,file]);
    visited.add(file);
  }
  visit("main.js",[]);
  expect([...visited].sort()).toEqual(modules.sort());
});
