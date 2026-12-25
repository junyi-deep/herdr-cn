import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { SearchProjection } from "../defaults/mods/cn-search/projection.js";

// Use the shipped Mod sources without an installed Core or cross-test mocks.
// Paths and terminal metadata in this file are synthetic.
function mod(files: string[], host: Record<string, unknown>, names: string) {
  const src = files.map(file => readFileSync(new URL("../defaults/mods/"+file+".js",import.meta.url),"utf8")
    .replace(/^import .*;\r?\n/gm,"").replace(/^export /gm,"")).join("\n");
  return new Function(...Object.keys(host),src+"\nreturn {"+names+"}")(...Object.values(host));
}

function fixture(n = 1) {
  const tabs = Array.from({length:n},(_,i)=>({id:"tab"+i,name:"Terminal "+i,named:true}));
  const local = {id:"w",name:"Demo",folder:"/demo",tabs,active:true};
  const remote = {id:"lab/w",name:"Demo",folder:"/demo",machine:"lab",tabs:[]};
  const panes = tabs.map((tab,i)=>({pane:"p"+i,tab:tab.id,terminal:"t"+i}));
  const role = {member:"dev",owner:"own",agent:"claude",terminal:"r",status:"idle",verified_terminal:true};
  const team = {id:"team",name:"Build",project:"/demo",space:"w",roles:[role]};
  const reads: Record<string, number> = {};
  const count = (name: string) => reads[name]=(reads[name]??0)+1;
  const state = {enabled:true,roles:1,navigation:"A",legacy:false,error:false,overlay:"jump",history:{}};
  const host = {
    props:()=>({overlay:state.overlay || undefined}), checking:()=>false,
    spaces:()=>{count("spaces");return [local,remote];},
    panes:()=>{count("panes");return panes;},
    terminals:()=>{
      count("terminals");
      return [...panes.map(p=>p.terminal),"r"].map(address=>({address,state:"live",argv:["private-argv"],labels:{token:"private-label"}}));
    },
    cn:({op,space,navigation,roles,text}:any)=>{
      count(op);
      switch (op) {
        case "team_enabled": return {enabled:state.enabled};
        case "revision": return state.legacy || !navigation || !roles ? state.roles : {roles:state.roles,navigation:state.navigation};
        case "teams":
          if (space!=="w") throw Error("Unexpected remote query");
          if (state.error) throw Error("Temporary read error");
          return {teams:[structuredClone(team)]};
        case "team_views": return [];
        case "workspace_folders": return state.history;
        case "translate": return text;
        default: throw Error("Unexpected operation "+op);
      }
    }
  };
  return {index:new SearchProjection(host,true),host,state,reads,local,role,panes};
}

test("search keeps live subscriptions but copies each unchanged host snapshot only once across 40 renders",()=>{
  const {index,reads} = fixture(350);
  for (let i=0;i<40;i++) {
    const {counts,list} = index.results("",i%2 ? "session" : "all");
    expect(counts).toEqual({all:354,space:2,team:1,role:1,session:351});
    expect(list.length).toBe(i%2 ? 351 : 354);
  }
  expect(reads).toMatchObject({revision:40,spaces:1,panes:1,terminals:1,teams:1,team_views:1});
  const matches = index.results("terminal 349","session").list;
  expect(matches[0].args.pane).toBe("p349");
  expect(index.results("terminal 349","session").list).toBe(matches);
  expect(reads.spaces).toBe(1);
  expect(JSON.stringify(index)).not.toContain("private-");
});

test("search refreshes titles on navigation, checks live targets on activation, and clears roles on disable",()=>{
  const {index,state,reads,local,role,panes} = fixture();
  const oldRole = index.results("dev","role").list[0];
  const oldPane = index.results("terminal","session").list[0];
  local.tabs[0].name = "Renamed";
  state.navigation = "B";
  expect(index.results("renamed","session").list[0].key).toBe(oldPane.key);
  expect(reads.teams).toBe(1);
  expect(index.resolve(oldRole.key,"dev","role").args.mod).toBe("herdr-team");
  role.owner = "replacement";
  panes[0].terminal = "another";
  // Even before the next revision arrives an old click cannot redirect.
  expect(index.resolve(oldRole.key,"dev","role")).toBeFalsy();
  expect(index.resolve(oldPane.key,"renamed","session")).toBeFalsy();
  state.enabled = false;
  const off = index.results("","role");
  expect(off.filter).toBe("all");
  expect(off.counts).toEqual({all:3,space:2,session:1,role:0,team:0});
  expect(index.groups.size).toBe(0);
  state.enabled = true;
  expect(index.results("dev","role").list[0].args.props.team_target.owner).toBe("replacement");
});

test("a temporary failure retries without a revision change; missing history and legacy revisions fail closed",()=>{
  const {index,state,local,reads,role} = fixture();
  state.error=true;
  expect(index.results("","team").failed).toBeTrue();
  state.error=false;
  expect(index.results("","team").counts.team).toBe(1);
  expect(reads.teams).toBe(2);
  state.roles++;
  role.status="exited";
  expect(index.results("dev","role").list[0].args.props.team_target).toBe("feed");
  expect(index.results("dev","session").list).toHaveLength(0);
  local.folder="/other";
  state.navigation="B";
  expect(index.results("","team").counts.team).toBe(0);
  state.history={w:["/demo"]};
  state.navigation="C";
  expect(index.results("","team").counts.team).toBe(1);
  state.overlay="";
  state.legacy=true;
  expect(index.results("","team").counts.team).toBe(0);
  local.tabs[0].name="Legacy";
  expect(index.results("Legacy","session").list).toHaveLength(1);
  expect(reads.workspace_folders).toBe(2);
});

test("lead lookup reads 500 panes once and preserves the first agent in a split",()=>{
  const {tabLeads,overflowTabs}=mod(["sheet-tabs/tab-navigation"],{},"tabLeads,overflowTabs");
  let reads=0;
  const panes=Array.from({length:500},(_,i)=>({get tab(){reads++;return i;}}));
  const leads=tabLeads(panes);
  expect(reads).toBe(500);
  expect(leads.get(321)).toBe(panes[321]);
  const first={tab:1,program:{agent:true}};
  expect(tabLeads([panes[1],first,{...first}]).get(1)).toBe(first);
  const menu={ids:[1,4,3]};
  const work=[{active:true,tabs:[{id:3},{id:1},{id:2}]}];
  expect(overflowTabs(menu,work)).toEqual([{id:3},{id:1}]);
  const saved=menu.ids;
  overflowTabs(menu,work);
  expect(menu.ids).toBe(saved);
});

test("team panel restores legacy and current layout IDs, preserving explicit hidden and alternate choices",()=>{
  let saved=JSON.stringify("herdr-cn");
  const commands:unknown[]=[];
  const {panelContext,teamId}=mod(["sheet-tabs/sidebar","sheet-tabs/team-panel"],{
    localStorage:{getItem:()=>saved},checking:()=>false,
    cn:({op}:any)=>op==="team_enabled"?{enabled:true}:[{page:"team",space:"w",tab:"t",active:true}],
  },"panelContext,teamId");
  const tabs={showPanel:(id:unknown)=>commands.push(id)};
  const draw=(id:string,controller=tabs)=>panelContext(controller,{id:"panel",children:[{id:"panel-body",children:[{id}]}]},
    {id:"w"},"t",["files","changes"],{},()=>"changes");
  for(const id of ["herdr-cn","herdr-team"]) {
    expect(teamId(id)).toBeTrue();
    expect(draw(id).extra.id).toBe(id);
  }
  saved=JSON.stringify("herdr-team");
  draw("herdr-cn");
  saved="null";
  draw("herdr-team");
  saved=JSON.stringify("files");
  draw("herdr-cn");
  expect(commands).toEqual(["herdr-cn","herdr-team","herdr-cn",null,"files"]);
  expect(teamId("third-party")).toBeFalse();
});

test("folded categories and filtered sessions do not fetch discarded role projections",()=>{
  const {host,state,reads,local} = fixture();
  const sharedData = new Map<string,unknown>();
  const {WorkspaceTree,roleLabel}=mod(["workspace-folders","teams","categories","workspace-tree"].map(f=>"sheet-side/"+f),
    {...host,shared:(key:string)=>sharedData.get(key),localStorage:{getItem:()=>null}},"WorkspaceTree,roleLabel");
  const tree=new WorkspaceTree(()=>{});
  tree.tabRow=()=>1;tree.teamRow=()=>2;tree.roleRow=()=>3;
  const draw=()=>tree.snapshot({},[local],host.panes())({w:local});
  sharedData.set("cn.workspace.categories",[{id:"group",name:"Group",members:[JSON.stringify([null,"w"])]}]);
  tree.categories.folded.add(JSON.stringify([null,"group"]));
  tree.snapshot({},[local],host.panes());
  expect(reads.teams).toBeUndefined();
  tree.categories.folded.clear();
  sharedData.set("cn.workspace.filter",["commands"]);
  expect(draw().children).toEqual([1]);
  expect(reads.teams).toBeUndefined();
  sharedData.delete("cn.workspace.filter");
  expect(draw().children).toEqual([1,2,3]);
  const translated=reads.translate;
  for(let i=0;i<500;i++) roleLabel("idle");
  expect(reads.translate-translated).toBe(1);
  tree.foldAll(true,[local]);
  expect(draw().children).toEqual([]);
  state.enabled=false;
  tree.foldAll(false,[local]);
  for (const name of ["herdr-cn","herdr-team"]) {
    const hidden=tree.snapshot({},[local],[{tab:"tab0",mod:name}])({w:local});
    expect(hidden.hasChildren).toBeFalse();
    expect(hidden.children).toEqual([]);
  }
  state.enabled=true;
  expect(draw().children).toEqual([1,2,3]);
  expect(reads.teams).toBe(2);
});

test("tab titles and the overflow menu expose full names to keyboard users and keep the exact target",()=>{
  const calls:unknown[]=[];
  const {tabCaption,overflowItem}=mod(["sheet-tabs/tab-navigation"],{
    run:(cmd:string,args:unknown)=>calls.push([cmd,args]),
  },"tabCaption,overflowItem");
  function el() {
    const attrs:Record<string,any>={};
    const proxy:any=new Proxy(attrs,{get:(record,key:string)=>key in record ? record[key] : (value:any)=>{
      record[key]=value;
      return proxy;
    }});
    return proxy;
  }
  const name="Long tab name ".repeat(30);
  const title=tabCaption(el(),{},{id:"stable",active:false},name);
  expect(title.tooltip).toBe(name);
  expect(title.accessibility_label).toBe(name);
  expect(title.tab_index).toBe(0);
  const cx={stop_propagation(){}};
  for (const key of ["escape","up","enter"]) title.on_key_down({key},cx);
  expect(calls).toEqual([["tab.select",{id:"stable"}]]);
  let focused=false;
  const menu={at:0,focus:{focus:()=>{focused=true;}}};
  const item=overflowItem(el(),{},menu,5,name);
  expect(item.tooltip).toBe(name);
  expect(item.accessibility_label).toBe(name);
  item.on_key_down({key:"down"});
  expect(menu.at).toBe(5);
  expect(focused).toBeTrue();
  expect(calls).toHaveLength(1);
});

test("fold-all captures only current group and helper identities while preserving newer unrelated settings",()=>{
  const {agentFolder}=mod(["sheet-side/team-agents"],{},"agentFolder");
  const view={persist:false,autoIdle:true,idleOpen:true,folded:new Set<string>()};
  const agent={roles:[{},{}],team:{id:"local"},workspace:{id:"w"}};
  const groups=[{id:"open",state:"working",members:[]},{id:"idle",state:"idle",members:[{agent}]}];
  const helpers=new Map([["one",[{}]],["other",[]]]);
  const store={one:false,other:false,unrelated:false};
  const toggle=agentFolder(view,groups,helpers,()=>store,()=>{throw Error("Unexpected persistence")});
  agent.team.id="replacement";
  helpers.clear();
  store.unrelated=true;
  toggle(true);
  expect([...view.folded]).toEqual(["open","agent-team-w-local"]);
  expect(view.idleOpen).toBeFalse();
  expect(store).toEqual({one:true,other:false,unrelated:true});
  toggle(false);
  expect(view.folded.size).toBe(0);
  expect(view.idleOpen).toBeTrue();
  expect(store).toEqual({one:false,other:false,unrelated:true});
});

test("persistent failures retry once then wait, while activation, expiry and revisions bypass the delay",()=>{
  const {index,state,reads}=fixture();
  state.error=true;
  const draw=()=>index.results("","all");
  const key=draw().list.find((row:any)=>row.kind==="space").key;
  draw();
  expect(reads.teams).toBe(2);
  for(let i=0;i<20;i++) draw();
  expect(reads.teams).toBe(2);
  index.retryAfter=0;
  draw();
  expect(reads.teams).toBe(3);
  expect(index.resolve(key,"","all").command).toBe("space.select");
  expect(reads.teams).toBe(4);
  draw();
  state.roles++;
  state.error=false;
  expect(draw().failed).toBeFalse();
  expect(reads.teams).toBe(6);
  state.legacy=true;
  draw();draw();
  expect(reads.teams).toBe(8);
});

test("a custom block reusing a team ID cannot redirect the role panel to another Mod",()=>{
  const requested:string[]=[];
  const {syncTeamPanel}=mod(["sheet-tabs/sidebar","sheet-tabs/team-panel"],{
    checking:()=>false,localStorage:{getItem:()=>JSON.stringify("herdr-team")},
    cn:({op}:any)=>op==="team_enabled"?{enabled:true}:[{page:"team",space:"w",tab:"t",active:true}],
  },"syncTeamPanel");
  const files={id:"herdr-team",content:{mod:"files"}};
  const docked={id:"herdr-cn",content:{mod:"herdr-team",props:{docked:true}}};
  const draw=(children:unknown[])=>{
    const tabs={showPanel:(id:string)=>requested.push(id)};
    const panel=syncTeamPanel(tabs,{children},"w","t","herdr-team",["herdr-team"],{});
    return {panel,tabs};
  };
  expect(draw([files,docked]).panel.id).toBe("herdr-cn");
  const custom=draw([files,{id:"stack",children:[docked]}]);
  expect(custom.panel).toBeNull();
  expect(custom.tabs).not.toHaveProperty("space");
  expect(requested).toEqual(["herdr-cn"]);
});
