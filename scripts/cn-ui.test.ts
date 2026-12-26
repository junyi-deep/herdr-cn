// Exercise actual mod click handlers using retained input state and a recording host.
// Run independently from other Bun files that replace the same native modules.
import { beforeEach, expect, mock, test } from "bun:test";
import { readFileSync } from "node:fs";
import "./cn-search.test.ts";
import "./sidebar-performance.test.ts";
import "./team-model.test.ts";
import { teamViewTests } from "./team-view-cases";

test("both platforms open enhanced search and keep a separate command palette binding", () => {
  const read = (path:string) => JSON.parse(readFileSync(new URL("../defaults/"+path,import.meta.url),"utf8"));
  for (const [file,shortcut] of [["keys.json","ctrl-shift-r"],["keys.macos.json","cmd-shift-p"]]) {
    const keys = read(file).global;
    expect(keys["ctrl-shift-p"]).toBe("mod.open:cn-search");
    expect(keys[shortcut]).toBe("app.palette");
  }
  expect(read("mods/cn-search/mod.json").palette).toContainEqual(expect.objectContaining({
    command:"mod.open", args:{name:"cn-search"}
  }));
});

const kit = readFileSync(new URL("../api/gpui-kit.d.ts",import.meta.url),"utf8");
const methods = new Set([...kit.matchAll(/^\s+(\w+)(?:<[^\n]+?>)?\(/gm)].map(m => m[1]));
type Node = { nodes:(Node|string)[], calls:Record<string,any> };
function element() {
  const node:Node = {nodes:[],calls:{}};
  const view:any = new Proxy(node,{get(target,key:string) {
    if (key in target) return (target as any)[key];
    return (...args:any[]) => {
      if (!methods.has(key)) throw new Error("Unknown GPUI method "+key);
      if (key === "when") { if (args[0]) args[1](view); }
      else if (key === "on_action") (target.calls.actions ??= {})[args[0]]=args[1];
      else if (key === "on_mouse_down" || key === "on_mouse_up" || key === "on_window_mouse_up") (target.calls[key] ??= {})[args[0]]=args[1];
      else if (key === "content") {target.calls.content=args[0];target.nodes.push(args[0]);}
      else if (key === "child") target.nodes.push(args[0]);
      else if (key === "children") target.nodes.push(...args[0]);
      else target.calls[key] = args[0];
      return view;
    };
  }});
  return view;
}
let rendering=false;
const state = {new:({value = ""}={}) => {
  if(rendering) throw Error("Native text state cannot be allocated during render");
  let text = value, selection = {start:0,end:0};
  return {masked:false, active:true, focus(){}, set_masked(on:boolean){this.masked=on}, release(){this.active=false},
    set_auto_grow(){},set_selected_range(range:typeof selection){selection=range},selected_range(){return selection},
    listeners:new Map<string,Function>(),on(key:string,fn:Function){this.listeners.set(key,fn)}, value(){if(!this.active)throw Error("released");return text},set_value(t:string){text=t;selection={start:0,end:0};this.listeners.get("change")?.({},cx)}};
}};
const cx = {focus_handle:()=>({focus(){},is_focused:()=>true}),spawn(){},notify(){},stop_propagation(){},timer:{after:()=>({cancel(){}})},
  bind_keys:(bindings:any[])=>calls.push({op:"bind_keys",bindings})};
const colors = Object.fromEntries("surface blocked muted done working foreground accent solid solid_foreground background input border hover selected dim".split(" ").map(name=>[name,"#667788"]));
Object.assign(colors,{done:"#23853c",working:"#2563eb",blocked:"#b91c1c"});
let options:any, views:any[], workspaces:any[];
const scope={space:"s1",project:"/tmp/demo"};
const calls:any[] = [];
const cache = new Map<string,string>();
const drafts=new Map<string,{owner:object,reply?:any}>();
let nextDraft=0;
let revision = 1;
let seenRevision = 0;
let prefs:any;
let data:any;
let proxy:any;
let failure = "";
function bridge(req:any) {
  // The host receives a snapshot. Later ticket polls must not mutate the
  // initial request in the trace.
  calls.push(req.op==="team_sources" ? structuredClone(req) : req);
  switch(req.op) {
    case "layout_draft.begin": {
      for (const [key,d] of drafts) if (d.owner===options) drafts.delete(key);
      const key="draft-"+(++nextDraft);
      drafts.set(key,{owner:options});
      return key;
    }
    case "layout_draft.apply": {
      const draft=drafts.get(options.draft.token);
      if (!draft || draft.reply) throw Error("Expired draft");
      draft.reply=structuredClone({tree:req.tree,names:req.names});
      return null;
    }
    case "layout_draft.take": {
      const draft=drafts.get(req.token);
      if (draft?.owner!==options || !draft?.reply) return null;
      drafts.delete(req.token);
      return draft.reply;
    }
    case "revision": return req.roles ? revision+seenRevision : revision;
    case "preferences": return {...prefs};
    case "preferences.save": return {...prefs,...req};
    case "team_views": return views;
    case "team_enabled": return data.mode ?? {enabled:data.teamsEnabled!==false};
    case "team_paste_image": return {path:"/tmp/fake-screenshot.png"};
    case "team_mode": return structuredClone(data.mode);
    case "team_batch_review": return structuredClone(data.batchReview);
    case "team_batch":
      if (failure) throw Error(failure);
      return structuredClone(data.batchResult);
    case "workspace_folders": return data.previous ?? {};
    case "team_shell": if(failure) throw Error(failure);return {terminal:"t9"};
    case "team_sources": if(req.peek) {
      if (failure) throw Error(failure);
      if (data.emptyPeek) return {};
      if (data.slowPeek && !req.ticket) return {ticket:"preview"};
      return {terminal:"t8"};
    }
    return data.slow && !req.ticket ? {ticket:"lookup"} :
      {sources:data.sources ?? [],truncated:!!data.truncated};
    case "teams": return {teams:data.teams ?? []};
    case "team_delete":
      if (failure) throw Error(failure);
      return structuredClone(data.deleteResult ?? {id:"m1"});
    case "templates":case "team_snapshot": return structuredClone(data);
    case "team_edit": if(failure) throw Error(failure);return {id:"m1",replaced:!!req.confirm_replace};
    case "team_permission": if(failure) throw Error(failure);return {id:"m1",permission:req.permission,
      replaced:req.roles.filter((r:any)=>r.permission!==req.permission).map((r:any)=>r.member)};
    case "artifact.read": return "preview body";
    case "proxy.get": return {...proxy};
    case "proxy.set": if(failure) throw Error(failure); return {...proxy,authenticated:!!req.password};
    case "proxy.test": proxy.testing=true;return proxy;
    default: if(failure) throw Error(failure);return {id:"m1"};
  }
}
mock.module("herdr",()=>({
  notify:(args:any)=>calls.push({op:"notify",...args}),
  exec:async()=>({code:0,stdout:""}),cn:bridge, settings:()=>({zoom:data?.zoom ?? 1}), theme:()=>colors,checking:()=>false,props:()=>options,focused:()=>({cwd:"/tmp/demo"}),
  nextCommand:()=>new Promise(()=>{}),shared:(key:string)=>cache.get("shared."+key) ?? "main",
  setShared:(key:string,value:string)=>cache.set("shared."+key,value),
  spaces:()=>workspaces,panes:()=>data.panes ?? [{terminal:"t3",cwd:"/tmp/demo"}],
  terminals:()=>data.terminals ?? [],
  layout:()=>null,window:()=>({platform:"windows"}),
  run:(op:string,args:any)=>calls.push({op,...args}),closeOverlay(id:string){calls.push({op:"closeOverlay",id})},
  openOverlay:(args:any)=>calls.push({op:"openOverlay",...args}),pickFiles:async()=>data.pickedFiles,pickFolder:async()=>data.pickedFolder,
}));
mock.module("gpui-kit",()=>({View:class{},div:element,image:element,svg:(path:string)=>{
  const icon=element();
  icon.calls.svg=path;
  return icon;
}}));
mock.module("gpui-base",()=>({
  h_flex:element,v_flex:element,InputState:state,TextareaState:state,Input:{new:element},Textarea:{new:element},
  Popup:{new:(id:string,trigger:Node)=>element().id(id).child(trigger)},
  ScrollHandle:{new:()=>({scroll_to_item(){},offset:()=>({y:0}),viewport_size:()=>({height:500}),content_size:()=>({height:500})})},
}));
// mod_store_path separates copies of the same mod when their props differ.
const storageKey=(key:string)=>JSON.stringify([options,key]);
Object.defineProperty(globalThis,"localStorage",{configurable:true,value:{
  getItem:(k:string)=>cache.get(storageKey(k)) ?? null,
  setItem:(k:string,v:string)=>cache.set(storageKey(k),v),
}});
const {default:Workbench} = await import("../defaults/mods/herdr-team/main.js");
test("custom layout block IDs do not hide the inline roles button",async()=>{
  const {rolePanel}=await import("../defaults/mods/herdr-team/identity.js");
  const children=[
    {id:"herdr-team",content:{mod:"files"}},
    {id:"herdr-cn",content:{mod:"herdr-team",props:{docked:true}}},
  ];
  const visible=(active:string)=>rolePanel({id:"panel-body",children,active});
  expect(visible("herdr-team")).toBeFalse();
  expect(visible("herdr-cn")).toBeTrue();
  expect(visible("missing")).toBeFalse();
});
const {WorkspaceTree} = await import("../defaults/mods/sheet-side/workspace-tree.js");
const {DeleteTeam} = await import("../defaults/mods/sheet-side/delete-team.js");
const {cnPage} = await import("../defaults/frame/settings/pages/cn.js");
const {ui} = await import("../defaults/frame/settings/ui.js");
let view:any;
const crew = {name:"Dev",id:"crew1",members:[
  {id:"dev",role:"Developer",agent:"codex",args:[]},{id:"qa",role:"Reviewer",agent:"claude",args:[]},
]};

function start(page="templates") {
  options=page==="roles"?{docked:true}:{...scope,page,team:page==="team"?"m1":undefined};
  views=[{...scope,id:page==="team"||page==="roles"?"m1":null,active:true,pane:"p1",tab:"tab1",page:page==="roles"?"team":page}];
  view=new Workbench();view.init({},cx);
}
function team(page="team") {
  data.team={id:"m1",name:"Demo",...scope,crew};
  data.conversations=[{member:"dev",terminal:"t7",status:"idle",owner:"dev-route"},{member:"qa",status:"failed",retryable:true,owner:"old",error:"No CLI"}];
  data.feed=[{id:"q",kind:"question",sender:"dev",recipient:"user",body:"请确认",state:"open",created:1000}];
  start(page);
}
beforeEach(()=>{
  seenRevision=0;
  workspaces=[{id:"s1",name:"测试工作区",active:true,folder:"/tmp/demo",tabs:[]}];
  cache.clear();
  drafts.clear();
  calls.length=0;
  prefs={locale:"zh-CN",claude:"",codex:"/usr/bin/codex"};
  proxy={address:"http://localhost:7890",mode:"http",username:"",system_supported:true};
  data={crews:[],feed:[]};
  failure="";
  start();
});

function draw() {
  const buttons = new Map<string,Function>(), labels:string[]=[];
  const slots = new Map<string,Node>();
  const actions = new Map<string,Function>(), sizes = new Map<string,Function>();
  function walk(node:Node|string) {
    if(typeof node==="string"){labels.push(node);return;}
    const {id,on_click,tooltip,accessibility_label,tab_index} = node.calls;
    if (node.calls.content) slots.set(id,node.calls.content);
    if (node.calls.on_size_change) sizes.set(id,node.calls.on_size_change);
    for (const key of Object.keys(node.calls.actions ?? {})) actions.set(key,node.calls.actions[key]);
    if(on_click) {
      expect(buttons.has(id)).toBeFalse();
      expect(tooltip).toBeTruthy();
      expect(accessibility_label).toBeTruthy();
      expect(tab_index).toBe(0);
      buttons.set(id,on_click);
    }
    for (const child of node.nodes) walk(child);
  }
  rendering=true;
  try {walk(view.render(cx));} finally {rendering=false;}
  return {buttons,labels,slots,actions,sizes};
}
function click(id:string) {
  const controls=draw().buttons;
  const fn=controls.get("cn-"+id);
  if(!fn) throw Error("Not found: "+id+" among "+[...controls.keys()]);
  fn({},cx);
}
const sent = (op:string) => calls.filter(r=>r.op===op);
teamViewTests(() => ({data,view,views,crew,start,team,draw,click,sent,cx}));

async function openMove(kind:string) {
  const {default:Move} = await import("../defaults/mods/cn-move/main.js");
  const tab = (id:string) => ({id, name:"同名", named:true});
  workspaces = [
    {id:"a",name:"项目",folder:"/one",tabs:[tab("origin"),tab("other")]},
    {id:"b",name:"项目",folder:"/two",tabs:[tab("t1"),tab("t2"),tab("team")]},
    {id:"remote",name:"项目",folder:"/two",machine:"server",tabs:[tab("remote/tab")]},
    {id:"outside",name:"项目",folder:"/three",tabs:[tab("outside/tab")]},
  ];
  data.panes = [
    {tab:"origin",pane:"p",terminal:"session",title:"原窗口",cwd:"/first pane"},
    {tab:"origin",pane:"active",terminal:"background",cwd:"/elsewhere",focused:true},
    {tab:"t1",pane:"p1",name:"调试",terminal:"editor"},
    {tab:"t2",pane:"p2",name:"联调",terminal:"shell"},
  ];
  options = {overlay:"move",kind,source:{space:"a",tab:"origin",...(kind === "pane" ? {pane:"p",terminal:"session"} : {})},
    folder:"/first pane",targets:[{space:"a",tabs:["origin","other"]},{space:"b",tabs:["t1","t2"]},{space:"remote",tabs:["remote/tab"]}]};
  view = new Move();
  view.init({}, cx);
}

test("tab move filters by machine and allowlist, applies one exact workspace and leaves dismissal to the host", async () => {
  await openMove("tab");
  const first = draw();
  for (const id of ["a","remote","outside"]) expect(first.buttons.has("move-choice-"+id)).toBeFalse();
  expect(first.labels).toContain("/two");
  first.buttons.get("move-choice-b")!({},cx);
  expect(sent("workspace_move")).toBeEmpty();
  const apply = draw().buttons.get("move-apply")!;
  apply({},cx); apply({},cx);
  expect(sent("workspace_move")).toEqual([{op:"workspace_move",destination:{space:"b"}}]);
  expect(sent("closeOverlay")).toBeEmpty();
});

test("pane move picks a workspace then one same-named tab and supports returning to the original workspace",async () => {
  await openMove("pane");
  const first = draw();
  first.buttons.get("move-choice-b")!({},cx);
  const second = draw();
  expect(second.buttons.has("move-choice-team")).toBeFalse();
  expect(second.labels).toContain("#2");
  second.buttons.get("move-back")!({},cx);
  draw().buttons.get("move-choice-a")!({},cx);
  const local = draw();
  expect(local.buttons.has("move-choice-origin")).toBeFalse();
  expect(local.buttons.has("move-choice-other")).toBeTrue();
  second.buttons.get("move-choice-t2")!({},cx); // stale callback from the first page
  expect(sent("workspace_move")).toBeEmpty();
  local.buttons.get("move-back")!({},cx);
  view.spaces.set_value("项目 /two"); draw();
  view.spaces.listeners.get("submit")({},cx);
  view.tabs.set_value("联调"); draw();
  view.tabs.listeners.get("submit")({},cx);
  expect(sent("workspace_move")).toEqual([{op:"workspace_move",destination:{space:"b",tab:"t2"}}]);
});

test("pane move uses live agent titles, keeps explicit names and allows cancelling an empty result",async () => {
  await openMove("pane");
  const agent = {name:"Claude Code",key:"claude",agent:true};
  Object.assign(workspaces[1].tabs[0],{named:false,name:"1"});
  Object.assign(data.panes[2],{title:"✳ 终端排查",program:agent});
  Object.assign(data.panes[3],{title:"保留自定义标题",program:agent});
  draw().buttons.get("move-choice-b")!({},cx);
  const list = draw();
  expect(list.labels).toContain("终端排查");
  expect(list.labels).toContain("同名");
  expect(list.labels).not.toContain("保留自定义标题");
  view.tabs.set_value("无匹配");
  const empty = draw();
  expect(empty.labels).toContain("没有匹配的结果");
  view.tabs.listeners.get("submit")({},cx);
  empty.buttons.get("move-apply")!({},cx);
  empty.actions.get("move_cn_escape")!({},cx);
  expect(sent("workspace_move")).toBeEmpty();
  expect(sent("closeOverlay")).toEqual([{op:"closeOverlay",id:"move"}]);
});

test("move keyboard navigation reaches long lists, cancel and stale source or target cannot redirect the action",async () => {
  await openMove("pane");
  for (let n=0;n<75;n++) {
    workspaces[1].tabs.push({id:"long-"+n,name:"测试".repeat(180),named:true});
    options.targets[1].tabs.push("long-"+n);
  }
  const host=globalThis as any, original=host.window;
  host.window={viewport_size:()=>({width:370,height:380})};
  try {
    draw().buttons.get("move-choice-b")!({},cx);
    const scroll:number[]=[];
    view.scroll.scroll_to_item = (index:number) => scroll.push(index);
    const down = draw().actions.get("move_cn_pagedown")!;
    for(let i=0;i<80;i++) down({},cx);
    expect(scroll.at(-1)).toBe(76);
    expect(view.selected).toBe("long-74");
    const clicked = draw().buttons.get("move-apply")!;
    workspaces[1].tabs.at(-1).id="replacement";
    clicked({},cx); draw(); view.tabs.listeners.get("submit")({},cx);
    expect(sent("workspace_move")).toBeEmpty();
    draw().buttons.get("move-choice-t1")!({},cx);
    const old = draw().buttons.get("move-apply")!;
    data.panes[0].terminal="replacement";
    old({},cx);
    draw().buttons.get("move-cancel")!({},cx);
    expect(sent("closeOverlay")).toEqual([{op:"closeOverlay",id:"move"}]);
    expect(sent("workspace_move")).toBeEmpty();
  } finally { host.window=original; }
});

test("move to a new workspace retains edited inputs on validation failure and only uses an explicit folder pick", async () => {
  prefs.locale="en";
  await openMove("new-space");
  expect(draw().labels).toContain("Move tab to a new workspace");
  expect(view.folder.value()).toBe("/first pane");
  view.folder.set_value(" "); draw().buttons.get("move-apply")!({},cx);
  expect(sent("workspace_move")).toBeEmpty();
  view.folder.set_value("/typed");
  view.name.set_value(" Name ");
  failure="Invalid workspace folder";
  draw().buttons.get("move-apply")!({},cx);
  expect(draw().labels).toContain(failure);
  expect(sent("closeOverlay")).toBeEmpty();
  failure="";
  const pick = async (path?:string) => {
    data.pickedFolder=path;
    let pending:Promise<any>|undefined;
    draw().buttons.get("move-browse")!({}, {...cx,spawn:(fn:Function) => { pending=fn(cx); }});
    await pending;
  };
  await pick();
  expect(view.folder.value()).toBe("/typed");
  await pick("/new project");
  draw().buttons.get("move-apply")!({},cx);
  expect(sent("workspace_move").map(c => c.destination)).toEqual([
    {folder:"/typed",name:"Name"},{folder:"/new project",name:"Name"},
  ]);
});

test("team settings review, cancel, keep, exit, enable and optional restore use exact snapshots",()=>{
  data.mode={enabled:true,suspended:false,teams:[{name:"Ops",project:"/p",id:"m1",roles:[
    {member:"dev",owner:"o1",terminal:"t7",agent:"claude",status:"working"}]}],shells:[]};
  view={...ui,...cnPage,render(){return this.languageAndAgents(colors)}};
  view.initCN();
  const choose=(action:string)=>draw().buttons.get("st-team-"+action)!({},cx);
  choose("toggle");
  expect(draw().labels.join(" ")).toContain("t7");
  choose("end");choose("cancel");expect(sent("team_mode_apply")).toHaveLength(0);
  choose("toggle");choose("keep");
  expect(sent("team_mode_apply")[0]).toEqual({op:"team_mode_apply",action:"keep",confirmed:true,expected:data.mode});
  choose("toggle");choose("end");choose("exit");
  expect(sent("team_mode_apply")[1].action).toBe("exit");
  data.mode.enabled=false;data.mode.suspended=true;data.mode.teams[0].suspended=true;
  choose("toggle");choose("enable");
  expect(sent("team_mode_apply")[2].action).toBe("enable");
  data.mode.enabled=true;
  choose("resume");choose("restore");
  expect(sent("team_mode_apply")[3].action).toBe("restore");
});

test("native commands require exact explicit targets plus a fresh click",()=>{
  team();draw();
  const ref=view.chat.body.ref;
  ref.set_value("/compact");click("team-send");
  expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  ref.set_value("@dev /compact");click("team-send");click("team-send");
  expect(sent("team_chat")).toHaveLength(0);
  click("cancel-send");click("team-send");
  view.data.conversations[0].terminal="t8";
  click("confirm-send");
  expect(sent("team_chat")).toHaveLength(0);
  click("team-send");click("confirm-send");
  expect(sent("team_chat")[0]).toMatchObject({native_command:"/compact",confirmed:true,recipients:["dev"],
    reviewed_routes:[{member:"dev",owner:"dev-route",terminal:"t8"}]});
  ref.set_value("@dev please explain /compact");click("team-send");
  expect(sent("team_chat")[1].native_command).toBeUndefined();
  click("commands");click("insert-status");
  expect(ref.value()).toBe("/status");
  expect(view.menu).toBe("recipients");
  expect(draw().buttons.has("cn-recipient-all")).toBeFalse();
});

test("file and screenshot drafts never broadcast, parse paths as mentions or run native commands",async()=>{
  team();draw();
  const ref=view.chat.body.ref,paste=ref.listeners.get("paste_other");
  paste({},cx);click("team-send");expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  ref.set_value("@dev file /tmp/@qa/notes");click("team-send");expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  ref.set_value("@dev contact user@qa");click("team-send");expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  ref.set_value("@dev /status");click("team-send");expect(sent("team_chat")).toHaveLength(0);
  click("detach-0");expect(sent("team_discard_image")[0].path).toBe("/tmp/fake-screenshot.png");
  data.pickedFiles=["/tmp/@qa sample.txt","/tmp/@qa sample.txt"];
  let task:Promise<void>|undefined;
  draw().buttons.get("cn-attach")!({},{...cx,spawn:(f:Function)=>task=f(cx)});
  await task;
  paste({},cx);ref.set_value("@dev ");click("team-send");click("confirm-send");
  expect(sent("team_chat")[0]).toMatchObject({recipients:["dev"],attachments:["/tmp/@qa sample.txt","/tmp/fake-screenshot.png"]});
  expect(view.files).toEqual([]);
});

test("review rejects unavailable targets and edits invalidate confirmations",()=>{
  team();draw();const ref=view.chat.body.ref;
  ref.set_value("@dev @qa /status");click("team-send");
  expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  ref.set_value("@dev /status");click("team-send");
  ref.set_value("@qa /status");expect(draw().buttons.has("cn-confirm-send")).toBe(false);
  expect(sent("team_chat")).toHaveLength(0);
});

async function openSearch() {
  const {default:Search}=await import("../defaults/mods/cn-search/main.js");
  options={overlay:"quick"};
  views=[];
  view=new Search();
  view.init({},cx);
}

test("enhanced search focuses the selected pane across workspaces with identical names",async()=>{
  workspaces.push({...workspaces[0],active:false,id:"s2",folder:"/other",tabs:[{id:"other",name:"shell"}]});
  data.panes=["pa","pb"].map(pane=>({tab:"other",pane,terminal:"t-"+pane,name:"构建"}));
  await openSearch();
  draw().buttons.get("jump-kind-session")!({},cx);
  view.input.set_value("构建");
  view.input.listeners.get("change")({},cx);
  draw().actions.get("search_cn_down")!({},cx);
  draw();
  view.input.listeners.get("submit")({},cx);
  expect(sent("pane.focus")).toEqual([{op:"pane.focus",pane:"pb"}]);
  expect(sent("closeOverlay")).toEqual([{op:"closeOverlay",id:"quick"}]);
});

test("an old search click and a repeated Enter never jump to a replacement role",async()=>{
  const role={member:"dev",display_name:"开发者",owner:"first",terminal:"t1",verified_terminal:true,status:"idle"};
  data.terminals=["t1","t2"].map(address=>({address,state:"live"}));
  data.teams=[{...scope,id:"tm",name:"开发小队",roles:[role]}];
  await openSearch();
  draw().buttons.get("jump-kind-role")!({},cx);
  const clickOld=draw().buttons.get("jump-result-0")!;
  role.owner="second";
  role.terminal="t2";
  clickOld({},cx);
  const fresh=draw();
  view.input.listeners.get("submit")({},cx);
  expect(sent("tab.new")).toHaveLength(0);
  expect(sent("closeOverlay")).toHaveLength(0);
  fresh.buttons.get("jump-result-0")!({},cx);
  expect(sent("tab.new")).toMatchObject([{space:"s1",props:{team:"tm",team_target:{
    member:"dev",owner:"second",terminal:"t2"
  }}}]);
});

test("search only reopens previous workspace projects still registered by the host",async()=>{
  data.teams=["/previous","/foreign"].map(project=>({...scope,project,id:project,name:"同名小队",roles:[]}));
  data.previous={s1:["/previous"]};
  await openSearch();
  draw().buttons.get("jump-kind-team")!({},cx);
  const results=draw().buttons;
  expect(results.has("jump-result-1")).toBeFalse();
  results.get("jump-result-0")!({},cx);
  expect(sent("tab.new")).toMatchObject([{space:"s1",props:{team:"/previous",project:"/previous"}}]);
});

test("enhanced search allows switching directly to commands without choosing a target",async()=>{
  await openSearch();
  draw().buttons.get("jump-commands")!({},cx);
  expect(calls.slice(-2)).toEqual([{op:"closeOverlay",id:"quick"},{op:"app.palette"}]);
});

test("only a live request can show approval controls and a changed route revokes them",()=>{
  team();
  const card={id:"r1",member:"dev",owner:"dev-route",kind:"approval",tool:"Bash",detail:"fixture",cwd:"/test",live:true,expires:1234};
  data.interactions=[card,{...card,id:"fake",live:false}];
  const ui=draw();
  expect(ui.labels).toContain("fixture");
  expect(ui.buttons.has("cn-allow-fake")).toBeFalse();
  ui.buttons.get("cn-allow-r1")!({},cx);
  expect(sent("team_respond")[0]).toMatchObject({id:"m1",owner:"dev-route",member:"dev",request:"r1",decision:"allow"});
  data.conversations[0].owner="replacement";
  revision++;draw();
  ui.buttons.get("cn-deny-r1")!({},cx);
  expect(sent("team_respond")).toHaveLength(1);
});

test("question cards combine multiple options with a custom answer and preserve a chat draft",()=>{
  team();
  data.interactions=[{id:"q",member:"dev",owner:"dev-route",kind:"question",
    questions:[{question:"喜欢什么？",options:["甲","乙","丙"],multi:true,custom:true}]}];
  view.chat.body.ref.set_value("draft");
  click("answer-q");
  expect(sent("team_answer")).toHaveLength(0);
  click("qa-q-0-2");click("qa-q-0-0");click("qa-q-0-custom");
  const input=view.answerDrafts.get("q")[0].custom.body.ref;
  input.set_value("另外一个");
  failure="offline";click("answer-q");
  expect(input.value()).toBe("另外一个");
  failure="";click("answer-q");
  expect(sent("team_answer")[1]).toEqual(sent("team_answer")[0]);
  expect(sent("team_answer")[1]).toMatchObject({owner:"dev-route",request:"q",answers:[{selected:[2,0],custom:"另外一个"}]});
  expect(view.chat.body.ref.value()).toBe("draft");
  expect(input.active).toBeFalse();
  expect(sent("team_chat")).toHaveLength(0);
});

test("free text questions open ready to type and the last expanded answer stays in view",()=>{
  team();
  const q={id:"write",member:"dev",owner:"dev-route",kind:"question",
    questions:[{question:"写代号",options:[],multi:false,custom:true}]};
  data.interactions=[q];
  const frame=draw();
  expect(frame.buttons.has("cn-qa-write-0-custom")).toBeFalse();
  const mount=frame.sizes.get("qa-write-0-mount")!;
  mount({},cx);
  const input=view.answerDrafts.get("write")[0].custom.body.ref;
  mount({},cx);
  expect(view.answerDrafts.get("write")[0].custom.body.ref).toBe(input);
  expect(draw().sizes.has("qa-write-0-mount")).toBeFalse();
  input.set_value("星河\n513"); draw(); click("answer-write");
  expect(sent("team_answer")[0].answers).toEqual([{selected:[],custom:"星河\n513"}]);
  data.interactions=[{...q,id:"pick",questions:[{...q.questions[0],options:["A"]}]}];
  const positions:number[]=[];
  view.scroll.scroll_to_item=(n:number)=>positions.push(n);
  click("qa-pick-0-custom");
  expect(positions.at(-1)).toBe(1);
});

test("a late layout event cannot create an answer field for an expired card",()=>{
  team();
  data.interactions=[{id:"gone",member:"dev",owner:"dev-route",kind:"question",
    questions:[{question:"补充",options:[],multi:false,custom:true}]}];
  const mount=draw().sizes.get("qa-gone-0-mount")!;
  const dropped=view.answerDrafts.get("gone")[0];
  data.interactions=[]; revision++; draw();
  mount({},cx);
  expect(dropped.custom).toBeNull();
  expect(view.answerDrafts.has("gone")).toBeFalse();
});

test("single choice overrides custom and an expired native question never dispatches a turn",()=>{
  team();
  data.interactions=[{id:"native",member:"dev",owner:"dev-route",live:true,expires:1234,kind:"question",
    questions:[{question:"选一个",options:["A","B"],multi:false,custom:true}]}];
  click("qa-native-0-custom");click("qa-native-0-0");click("qa-native-0-1");
  const stale=draw().buttons.get("cn-answer-native")!;
  click("answer-native");
  expect(sent("team_respond")[0].answers).toEqual([{selected:[1],custom:""}]);
  data.interactions=[];revision++;draw();stale({},cx);
  expect(sent("team_respond")).toHaveLength(1);
  expect(sent("team_answer")).toHaveLength(0);
});
test("startup review keeps input in the queue and offers the bound terminal",()=>{
  team();
  data.conversations[0].status="waiting_startup";revision++;
  expect(draw().labels.join(" ")).toContain("钩子审核");
  click("inspect-dev-route");
  expect(sent("terminal.show")[0]).toMatchObject({terminal:"t7",pane:"p1"});
  expect(sent("team_chat")).toHaveLength(0);
  expect(sent("team_respond")).toHaveLength(0);
});

test("unbridged requests offer a scoped native terminal jump",()=>{
  team();
  data.conversations[0].status="waiting_permission";
  click("inspect-dev-route");
  expect(sent("terminal.show")[0]).toMatchObject({terminal:"t7",pane:"p1"});
  expect(sent("team_respond")).toHaveLength(0);
});

test("team deletion requires explicit confirmation and cannot drift onto another team",()=>{
  const open = (project = scope.project) => {
    const dialog = new DeleteTeam({overlay:"o2",deleteTeam:{...scope,id:"m1",name:"测试组",project}},cx);
    view = {render:()=>dialog.render(colors)};
    expect(view.render().calls.rounded).toBe(16);
    expect(view.render().calls).not.toHaveProperty("h_full");
    expect(draw().labels).toContain("测试组");
    expect(draw().labels).toContain("测试工作区");
    return dialog;
  };
  open();
  draw().buttons.get("team-delete-cancel")!({},cx);
  open().render(colors).calls.on_key_down({key:"escape"},cx);
  expect(sent("team_delete")).toHaveLength(0);
  expect(sent("closeOverlay")).toHaveLength(2);
  const moved = open("/tmp/other");
  moved.confirm(cx);
  expect(sent("team_delete")).toHaveLength(0);
  expect(sent("closeOverlay")).toHaveLength(2);
  data.teams = [{...scope,id:"m2",name:"测试组"}];
  open().confirm(cx);
  expect(sent("team_delete")).toHaveLength(0);
  data.teams.push({...scope,id:"m1",name:"测试组",roles:[],tool_owners:[]});
  const dialog = open();
  failure = "transaction rolled back";
  draw().buttons.get("team-delete-confirm")!({},cx);
  expect(sent("closeOverlay")).toHaveLength(2);
  expect(draw().labels.join(" ")).toContain("Could not delete");
  failure = "";
  const confirm = draw().buttons.get("team-delete-confirm")!;
  confirm({},cx);
  confirm({},cx);
  expect(dialog.closed).toBeTrue();
  expect(sent("closeOverlay").at(-1)).toEqual({op:"closeOverlay",id:"o2"});
  const expected = {...scope,op:"team_delete",id:"m1",operation_id:"team-delete-m1"};
  expect(sent("team_delete")).toEqual([expected,expected]);
  expect(sent("tab.close")).toHaveLength(0);
});

test("release and delete only stops reviewed idle roles, with no retry or silent fallback",()=>{
  const role={owner:"one",member:"qa",status:"idle",terminal:"t1"};
  const offline={owner:"two",member:"dev",status:"offline",terminal:""};
  const team={...scope,id:"m1",name:"测试组",roles:[role,offline],tool_owners:[]};
  data.teams=[team];
  const open=()=>{
    const dialog=new DeleteTeam({overlay:"o",deleteTeam:{...scope,id:team.id,name:team.name}},cx);
    view={render:()=>dialog.render(colors)};
    return draw();
  };
  const release="team-delete-release";
  const stale=open().buttons.get(release)!;
  role.terminal="t2";
  stale({},cx);
  expect(sent("team_delete")).toHaveLength(0);
  role.status="working";
  expect(open().buttons.has(release)).toBeFalse();
  role.status="unreported";
  const manual=open();
  expect(manual.labels.join(" ")).toContain("Verified idle");
  expect(manual.labels.join(" ")).toContain("@qa");
  failure="exit unknown";
  const close=manual.buttons.get(release)!;
  close({},cx);close({},cx);
  expect(sent("team_delete")).toHaveLength(1);
  expect(sent("team_delete")[0].release).toEqual({name:team.name,roles:[role,offline],confirm_idle:true});
  expect(draw().buttons.has("team-delete-confirm")).toBeFalse();
  expect(sent("closeOverlay")).toHaveLength(0);
  failure="";role.status="idle";
  open().buttons.get(release)!({},cx);
  expect(sent("team_delete")[1]).toEqual({...scope,op:"team_delete",id:"m1",operation_id:"team-delete-m1",
    release:{name:team.name,roles:[role,offline],confirm_idle:false}});
  open().buttons.get("team-delete-confirm")!({},cx);
  expect(sent("team_delete")[2]).not.toHaveProperty("release");
  expect(sent("terminal.kill")).toHaveLength(0);
});

test("delete requires stopping roles with team tools and never silently includes inherited terminals",()=>{
  const tool={owner:"one",member:"dev",status:"idle",terminal:"t1"};
  const inherited={owner:"two",member:"qa",status:"working",terminal:"t2"};
  const team={...scope,id:"m1",name:"测试组",roles:[tool,inherited],tool_owners:["one"],prior_tools:true};
  data.teams=[team];
  const open=()=>{
    const dialog=new DeleteTeam({overlay:"o",deleteTeam:{...scope,id:team.id,name:team.name}},cx);
    view={render:()=>dialog.render(colors)};
    return dialog;
  };
  const dialog=open();
  const visible=draw();
  expect(visible.labels.join(" ")).toContain("MCP and hooks");
  expect(visible.labels.join(" ")).toContain("close them manually");
  expect(visible.buttons.has("team-delete-confirm")).toBeFalse();
  expect(visible.buttons.has("team-delete-release")).toBeFalse();
  dialog.confirm(cx);
  expect(sent("team_delete")).toHaveLength(0);
  const partial=visible.buttons.get("team-delete-tools")!;
  team.tool_owners=["two"];
  partial({},cx);
  expect(sent("team_delete")).toHaveLength(0);
  team.tool_owners=["one"];
  for (const status of ["disconnected","uncertain"]) {
    tool.status=status;
    open();
    expect(draw().labels.join(" ")).toContain("Check the original terminals and Core connection");
    expect(Array.from(draw().buttons.keys())).toEqual(["team-delete-cancel"]);
  }
  tool.status="waiting_permission";
  open();
  expect(Array.from(draw().buttons.keys())).toEqual(["team-delete-cancel"]);
  tool.status="unreported";
  open();
  draw().buttons.get("team-delete-tools")!({},cx);
  expect(sent("team_delete")[0].release).toEqual({name:team.name,roles:[tool,inherited],confirm_idle:true,
    tool_owners:["one"],tools_only:true});
  inherited.status="idle";
  tool.status="idle";
  open();
  draw().buttons.get("team-delete-release")!({},cx);
  expect(sent("team_delete")[1].release).toEqual({name:team.name,roles:[tool,inherited],confirm_idle:false,
    tool_owners:["one"],tools_only:false});
  team.roles=[tool];
  open();
  expect(draw().buttons.has("team-delete-tools")).toBeFalse();
  expect(draw().buttons.has("team-delete-confirm")).toBeFalse();
  expect(draw().buttons.has("team-delete-release")).toBeTrue();
  draw().buttons.get("team-delete-cancel")!({},cx);
  expect(sent("team_delete")).toHaveLength(2);
  data.teams=[{...team,tool_owners:undefined}];
  open();
  expect(Array.from(draw().buttons.keys())).toEqual(["team-delete-cancel"]);
});

function reviewConversion() {
  const tool={owner:"one",member:"dev",status:"unreported",terminal:"t1"};
  const inherited={owner:"two",member:"qa",status:"working",terminal:"t2"};
  const offline={owner:"three",member:"docs",status:"exited",terminal:""};
  const team={...scope,id:"m1",name:"测试组",roles:[tool,inherited,offline],tool_owners:["one"]};
  data.teams=[team];
  const open=()=>{
    const dialog=new DeleteTeam({overlay:"o",deleteTeam:{...scope,id:team.id,name:team.name}},cx);
    view={render:()=>dialog.render(colors)};
    return draw();
  };
  const preview=()=>{
    open().buttons.get("team-delete-convert")!({},cx);
    return draw();
  };
  return {team,tool,inherited,offline,open,preview};
}

test("conversion previews the affected terminals and only confirms the reviewed team tool owners",()=>{
  const {team,tool,inherited,offline,preview}=reviewConversion();
  const review=preview();
  for (const text of ["saved CLI history","unsent","@dev","t1","@qa","t2","Verified idle"])
    expect(review.labels.join(" ")).toContain(text);
  expect(review.labels.join(" ")).not.toContain("@docs");
  expect(review.buttons.has("team-delete-tools")).toBeFalse();
  expect(sent("team_delete")).toHaveLength(0);
  data.deleteResult={id:"m1",converted:[{member:"dev",terminal:"t7"}]};
  const confirm=review.buttons.get("team-delete-convert-confirm")!;
  confirm({},cx);confirm({},cx);
  expect(sent("team_delete")).toEqual([{op:"team_delete",...scope,id:team.id,operation_id:"team-delete-m1",
    release:{name:team.name,roles:[tool,inherited,offline],confirm_idle:true,tool_owners:["one"],tools_only:true,convert:true}}]);
  expect(sent("closeOverlay")).toHaveLength(1);
  expect(sent("terminal.kill")).toHaveLength(0);
  expect(sent("tab.new")).toHaveLength(0);
});

test("conversion refuses stale confirmations, cancelled reviews, missing owners and busy team tools",()=>{
  const {team,tool,open,preview}=reviewConversion();
  const cancelled=preview();
  cancelled.buttons.get("team-delete-cancel")!({},cx);
  cancelled.buttons.get("team-delete-convert-confirm")!({},cx);
  const initial=open();
  initial.buttons.get("team-delete-convert")!({},cx);
  initial.buttons.get("team-delete-tools")!({},cx);
  const review=draw();
  review.buttons.get("team-delete-back")!({},cx);
  review.buttons.get("team-delete-convert-confirm")!({},cx);
  expect(draw().buttons.has("team-delete-tools")).toBeTrue();
  const changed=preview().buttons.get("team-delete-convert-confirm")!;
  tool.terminal="t5";
  changed({},cx);
  const moved=preview().buttons.get("team-delete-convert-confirm")!;
  workspaces[0].folder="/elsewhere";
  moved({},cx);
  workspaces[0].folder=scope.project;
  const stale=preview().buttons.get("team-delete-convert-confirm")!;
  team.tool_owners=[];
  stale({},cx);
  expect(open().buttons.has("team-delete-convert")).toBeFalse();
  team.tool_owners=["one"];
  for (const status of ["working","uncertain","waiting_permission","disconnected","offline"]) {
    tool.status=status;
    expect(open().buttons.has("team-delete-convert")).toBeFalse();
  }
  expect(sent("team_delete")).toHaveLength(0);
});

test("conversion distinguishes a missing history from a partial stop and hides host details",()=>{
  const {preview}=reviewConversion();
  for (const [code,notice] of [["[CN_HISTORY]","original session’s saved CLI history"],
    ["[CN_PREFLIGHT]","role status and CLI settings"],["[CN_PARTIAL] [CN_HISTORY]","regular tabs"]]) {
    failure="Host error "+code+" private location";
    preview().buttons.get("team-delete-convert-confirm")!({},cx);
    const {labels,buttons}=draw();
    expect(labels.join(" ")).toContain(notice);
    expect(labels.join(" ")).not.toContain("private location");
    expect([...buttons.keys()]).toEqual(["team-delete-cancel"]);
  }
});

test("conversion handles partial or uncertain results without repeating stops or falling back to deletion",()=>{
  const {team,tool,preview}=reviewConversion();
  tool.status="idle";
  team.roles=[tool,{owner:"second",member:"audit",status:"done",terminal:"t3"}];
  team.tool_owners=["one","second"];
  for (const result of [null,[],[{member:"dev",terminal:"t8"}],
    [{member:"dev",terminal:"t8"},{member:"audit",terminal:"t8"}],
    [{member:"dev",terminal:"t8"},{member:"other",terminal:"t9"}]]) {
    failure=result?"":"unexpected private location";
    data.deleteResult={id:team.id,converted:result};
    const count=sent("team_delete").length;
    const confirm=preview().buttons.get("team-delete-convert-confirm")!;
    confirm({},cx);confirm({},cx);
    expect(sent("team_delete")).toHaveLength(count+1);
    const failed=draw();
    expect(failed.labels.join(" ")).toContain("regular tabs");
    expect(failed.labels.join(" ")).not.toContain("private location");
    expect([...failed.buttons.keys()]).toEqual(["team-delete-cancel"]);
  }
  expect(sent("closeOverlay")).toHaveLength(0);
  expect(sent("team_delete").every(req=>req.release.convert && req.release.tools_only && !req.release.confirm_idle)).toBeTrue();
});

test("proxy editor submits a masked credential only to the host and scrubs failed attempts",()=>{
  const settings:any={...cnPage};
  settings.loadProxy(cx);
  const n=settings.network;
  n.password.set_value("a-secret");n.username.set_value("me");
  expect(n.password.masked).toBeTrue();
  failure="bad a-secret input";
  settings.saveProxy(cx,"test");
  expect(settings.proxyError).not.toContain("a-secret");
  expect(sent("proxy.test")).toHaveLength(0);
  expect(n.password.value()).toBe("");
  failure="";
  n.password.set_value("new-secret");
  settings.saveProxy(cx,"test");
  expect(sent("proxy.set").at(-1)).toMatchObject({username:"me",password:"new-secret",mode:"http"});
  expect(sent("proxy.test")).toHaveLength(1);
  expect(n.password.value()).toBe("");
  expect(cache.size).toBe(0);
  settings.leaveProxy();
  expect(n.password.active).toBeFalse();
});

test("proxy edits keep one input state across redraws and policy switches",()=>{
  let select:Function=()=>{};
  const s:any={...cnPage,segmented(_t:any,_id:string,items:any,_selected:string,choose:Function){
    expect(items.map((x:any)=>x[0])).toEqual(["direct","system","http"]);select=choose;return element();
  },group:element,row:element,notice:element,caption:element,button:element,primaryButton:element};
  s.loadProxy(cx);
  const n=s.network;
  expect(n.ca_file).toBeUndefined();
  n.address.listeners.get("focus")({},cx);
  n.address.set_value("http://测试:8080");
  n.address.set_selected_range({start:7,end:9});
  s.proxySettings(colors);s.proxySettings(colors);
  expect(s.network.address).toBe(n.address);
  expect(s.proxyFocus).toBe(n.address);
  expect(n.address.selected_range()).toEqual({start:7,end:9});
  n.address.listeners.get("blur")({},cx);
  n.password.set_value("temporary");select("system",cx);s.saveProxy(cx,"save");
  expect(sent("proxy.set").at(-1)).toEqual({op:"proxy.set",mode:"system"});
  expect(n.password.value()).toBe("");
  select("http",cx);
  expect(n.address.value()).toBe("http://测试:8080");
  n.address.set_value("http://localhost:1080");
  s.saveProxy(cx,"save");
  expect(sent("proxy.set").at(-1)).toMatchObject({address:"http://localhost:1080",mode:"http"});
  expect(sent("proxy.set").at(-1).ca_file).toBeUndefined();
  s.leaveProxy();
});

test("app network modes show their scope and test only the update download",()=>{
  const zh=JSON.parse(readFileSync(new URL("../defaults/zh-CN.json",import.meta.url),"utf8"));
  view={...ui,...cnPage,render(){return this.proxySettings(colors)}};
  proxy.test="ok";
  view.loadProxy(cx);
  const labels=()=>draw().labels.map(label=>zh[label]).join(" ");
  const press=(id:string)=>draw().buttons.get("st-"+id)!({},cx);
  const initial=labels();
  for(const text of ["应用网络设置","新开的本地终端和小队 CLI","代理地址和绕过列表","不传递用户名或密码",
    "标准代理环境变量","系统 TLS 验证证书和主机名","更新清单和更新包验证通过"]) expect(initial).toContain(text);
  press("policy-Use system proxy");
  const system=labels();
  expect(system).toContain("系统和环境变量");
  expect(system).toContain("HTTP 和 HTTPS");
  expect(system).toContain("PAC、WPAD");
  expect(system).not.toContain("验证通过");
  expect(system).not.toContain("代理密码");
  press("policy-No proxy");
  const direct=labels();
  expect(direct).not.toContain("PAC");
  expect(direct).not.toContain("代理密码");
  press("proxy-save");
  expect(sent("proxy.set").at(-1)).toEqual({op:"proxy.set",mode:"direct"});
  expect(sent("proxy.test")).toHaveLength(0);
  press("policy-Manual HTTP");
  const manual=labels();
  expect(manual).toContain("代理密码");
  expect(manual).toContain("验证签名清单、校验表和完整更新包");
  press("proxy-test");
  expect(sent("proxy.test")).toEqual([{op:"proxy.test"}]);
  expect(labels()).toContain("正在测试");
  expect(draw().buttons.has("st-proxy-test")).toBeFalse();
  view.proxy = {...view.proxy,testing:false,test:"无法确认吊销状态 (0x80092012)"};
  expect(draw().labels.join(" ")).toContain("0x80092012");
  expect(labels()).not.toContain("验证通过");
  expect(labels()).not.toContain("设置已保存");
  view.leaveProxy();
  proxy.system_supported=false;
  view.loadProxy(cx);
  expect(draw().buttons.has("st-policy-Use system proxy")).toBeFalse();
  view.leaveProxy();
});

test("role menu, agent defaults, inherited paths and member-specific text",()=>{
  click("new-crew");
  const f=view.form, n=f.rows[0].input;
  expect(f.rows.map((row:any)=>row.agent)).toEqual(["claude","claude"]);
  click("member-1-agent-codex");
  f.input.name.ref.set_value("Demo");
  expect(draw().labels).not.toContain("职责");
  expect(n.duty).toBeUndefined();
  expect(n.id.ref.value()).toBe("开发者");
  expect(n.display_name.ref.value()).toBe("开发者");
  expect(n.prompt.ref.value()).toContain("实现并测试");
  n.id.ref.set_value("前端");
  n.display_name.ref.set_value("界面设计");
  n.prompt.ref.set_value("  保留自定义\n内容  ");
  expect(n.cli.ref.value()).toBe(prefs.codex);
  expect(n.args.ref.value()).toBe("--no-daemon");
  click("member-1-roles"); n.role.ref.set_value("设计师");click("member-1-add-role");
  expect(n.role.ref.value()).toBe("设计师");
  click("member-1-agent-claude");expect(n.cli.ref.value()).toBe("");
  n.cli.ref.set_value("/opt/custom");
  click("member-1-agent-codex");click("member-1-agent-claude");
  expect(n.cli.ref.value()).toBe("/opt/custom");
  click("member-1-agent-codex");click("member-1-advanced");
  click("member-1-cwd-list");click("member-1-cwd-0");
  expect(n.cwd.ref.value()).toBe("/tmp/demo");
  click("form-save");
  const saved=sent("save_crew")[0].crew.members[0];
  expect(saved).toMatchObject({role:"设计师",id:"前端",display_name:"界面设计",prompt:"  保留自定义\n内容  "});
  expect(saved).not.toHaveProperty("duty");
  expect(saved.cli).toBeUndefined();
  expect(saved.args).toEqual([]);
});

test("a preset fills empty names and prompt, disambiguates names and keeps manual overrides",()=>{
  click("new-crew");
  const n=view.form.rows[0].input;
  for (const key of ["id","display_name","prompt"]) n[key].ref.set_value("  ");
  click("member-1-roles");
  const popup=draw().slots.get("cn-popup-member-1-roles")!;
  const options=(popup.nodes[0] as Node).nodes as Node[];
  expect(options.map(o=>o.calls.aria_selected)).toEqual([false,true,false]);
  for (const option of options) {
    expect(option.nodes).toHaveLength(1); // Text only, including the selected role.
    expect(option.calls.text_color).toBe(colors.foreground);
  }
  click("member-1-role-2");
  expect(n.id.ref.value()).toBe("审阅者-2");
  expect(n.display_name.ref.value()).toBe("审阅者 2");
  expect(n.prompt.ref.value()).toContain("回归");
  click("member-1-roles"); click("member-1-role-0");
  expect(n.prompt.ref.value()).toContain("分工");
  expect(n.id.ref.value()).toBe("协调者");
  n.prompt.ref.set_value("只检查接口");n.id.ref.set_value("api");n.display_name.ref.set_value("接口检查");
  click("member-1-roles");click("member-1-role-1");
  expect(n.prompt.ref.value()).toBe("只检查接口");
  expect(n.id.ref.value()).toBe("api");
  expect(n.display_name.ref.value()).toBe("接口检查");
});

test("typed roles get valid handles on Enter or Save without copying a previous preset's prompt",()=>{
  prefs.locale="en";start();
  click("new-crew");
  const f=view.form, n=f.rows[0].input;
  expect(n.id.ref.value()).toBe("Developer");
  expect(n.prompt.ref.value()).toContain("Develop");
  n.role.ref.set_value("user");
  n.role.ref.listeners.get("submit")({},cx);
  expect(n.id.ref.value()).toBe("user-2");
  expect(n.prompt.ref.value()).toBe("");
  n.role.ref.set_value("UI / QA");
  f.input.name.ref.set_value("Demo");
  click("form-save");
  expect(sent("save_crew")[0].crew.members[0]).toMatchObject({id:"UI-QA",role:"UI / QA",display_name:"UI / QA",prompt:""});
});

test("Git output preserves spaces and Unicode and excludes main, current and stale worktrees",async()=>{
  const {linkedTrees}=await import("../defaults/mods/herdr-team/members.js");
  const trees=["worktree D:/root","worktree D:/topic","worktree D:/目录 2","worktree D:/gone\0prunable removed"];
  expect(linkedTrees(trees.join("\0\0"),"D:\\topic")).toEqual(["D:/目录 2"]);
});

test("role and folder options use native popup slots outside the measured form",()=>{
  click("new-crew");
  const f=view.form;
  expect(draw().slots.size).toBe(0);
  click("member-1-roles");
  const menu=draw().slots.get("cn-popup-member-1-roles");
  expect(menu?.calls.id).toBe("cn-options-member-1-roles");
  click("member-1-role-2");
  expect(f.rows[0].input.role.ref.value()).toBe("审阅者");
  expect(draw().slots.size).toBe(0);
  click("member-1-advanced");
  for (const id of ["cwd","worktree"]) {
    click("member-1-"+id+"-list");
    expect([...draw().slots.keys()]).toEqual(["cn-popup-member-1-"+id]);
    view.back();
    expect(draw().slots.size).toBe(0);
    expect(view.form).toBe(f);
  }
});


function layoutNode(id:string,node=view.render()):any {
  if (node.calls?.id==="cn-layout-"+id) return node.calls;
  for (const child of node.nodes ?? []) {
    const found=layoutNode(id,child);
    if (found) return found;
  }
}

function layoutDialog(trigger="layout-preview") {
  const parent=view, original=options;
  click(trigger);
  const overlay=sent("openOverlay").at(-1);
  expect(overlay).toMatchObject({kind:"dialog",modal:true,mod:"herdr-team",props:{page:"layout-edit"}});
  options={...structuredClone(overlay.props),overlay:"layout-overlay"};
  view=new Workbench();view.init({},cx);
  draw().sizes.get("cn-root")!({width:900},cx);
  return (action="layout-save")=>{
    click(action);
    expect(sent("closeOverlay").at(-1)).toMatchObject({id:"layout-overlay"});
    options=original;view=parent;
    draw();
  };
}

test("the layout dialog resizes on either edge or the corner, independent of splits and Apply",()=>{
  team("roles");
  const tree={axis:"row",a:"dev",b:"qa",ratio:40};
  data.team.layout=[tree];
  const cancel=layoutDialog("layout-edit");
  expect(sent("openOverlay").at(-1)).toMatchObject({frame:"none",modal:true,width:1,height:1});
  const room=(width:number,height:number)=>layoutNode("stage").on_size_change({width,height},cx);
  const dimensions=()=>{const root=findControl(view.render(),"cn-root");return [root.w,root.h];};
  const grip=(axis:string)=>layoutNode("window-"+axis);
  const begin=(axis:string)=>{
    const handle=grip(axis);
    expect(handle).toMatchObject({role:"splitter",tab_index:0,tooltip:expect.any(String),accessibility_label:expect.any(String)});
    handle.on_mouse_down.left({position:{x:500,y:400}},cx);
  };
  const move=(dx:number,dy:number)=>layoutNode("stage").on_window_mouse_move(
    {pressed_button:"left",position:{x:500+dx,y:400+dy}},cx);
  const end=()=>layoutNode("stage").on_window_mouse_up.left({},cx);
  room(1200,800);
  expect(dimensions()).toEqual([1000,664]);
  layoutNode("cell-dev").on_mouse_down.left({},cx);
  begin("width");move(-120,25);end();
  expect(dimensions()).toEqual([760,664]);
  expect(view.layoutEdit.drag).toBeFalsy();
  layoutNode("branch-0-").on_size_change({width:510,height:410},cx);
  layoutNode("resize-0-").on_mouse_down.left({position:{x:50,y:50}},cx);
  begin("height");move(40,-52);end();
  expect(dimensions()).toEqual([760,560]);
  expect(view.layoutEdit.resize).toBeFalsy();
  begin("corner");move(20,20);end();
  expect(dimensions()).toEqual([800,600]);
  move(5000,5000);
  expect(dimensions()).toEqual([800,600]);
  grip("corner").on_key_down({key:"right"},cx);
  grip("height").on_key_down({key:"up"},cx);
  expect(dimensions()).toEqual([824,576]);
  room(300,240);
  const [w,h]=dimensions();
  expect(w).toBeLessThanOrEqual(300);
  expect(h).toBeLessThanOrEqual(240);
  room(1200,800);
  expect(dimensions()).toEqual([824,576]);
  begin("corner");move(-3000,-3000);end();
  expect(dimensions()[0]).toBeGreaterThanOrEqual(340);
  expect(dimensions()[1]).toBeGreaterThanOrEqual(300);
  begin("corner");move(3000,3000);end();
  expect(dimensions()[0]).toBeLessThan(1200);
  expect(dimensions()[1]).toBeLessThan(800);
  grip("corner").on_mouse_down.left({click_count:2},cx);
  expect(dimensions()).toEqual([1000,664]);
  expect(view.layoutEdit.tree).toEqual([tree]);
  expect(sent("team_layout")).toHaveLength(0);
  cancel("layout-back");
  expect(sent("team_layout")).toHaveLength(0);
});

test("zoomed layout resizing keeps the tab editor and applies only the tab changes",()=>{
  data.zoom=1.25;
  team("roles");
  const apply=layoutDialog("layout-edit");
  const root=()=>findControl(view.render(),"cn-root");
  layoutNode("stage").on_size_change({width:1500,height:1000},cx);
  layoutNode("tab-0").on_click({click_count:2},cx);
  const name=view.layoutEdit.rename.input.name.ref;
  name.set_value("结对开发");
  layoutNode("window-corner").on_mouse_down.left({position:{x:200,y:300}},cx);
  layoutNode("stage").on_window_mouse_up.left({position:{x:260,y:265}},cx);
  expect(root()).toMatchObject({w:1096,h:608});
  layoutNode("window-width").on_key_down({key:"enter"},cx);
  expect(root()).toMatchObject({w:1000,h:608});
  expect(view.layoutEdit.rename.input.name.ref).toBe(name);
  expect(sent("team_layout")).toHaveLength(0);
  apply();
  const change=sent("team_layout")[0];
  expect(change).toMatchObject({layout:["dev","qa"],tab_names:["结对开发",""]});
  expect(change).not.toHaveProperty("layoutSize");
});

test("layout dialog drags split by edge and release outside cancels before creation",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  const apply=layoutDialog();
  layoutNode("window-corner").on_key_down({key:"down"},cx);
  const drop=(x:number,y:number,endX=x)=>{
    layoutNode("source-qa").on_mouse_down.left({},cx);
    layoutNode("cell-dev").on_mouse_move({local_position:{x,y},pressed_button:"left",
      bounds:{x:10,y:5,width:100,height:60}},cx);
    layoutNode("preview").on_window_mouse_up.left({position:{x:endX+10,y:y+5}},cx);
  };
  drop(1,20,103);
  expect(view.layoutEdit.tree).toEqual(["dev","qa"]);
  drop(1,20);
  expect(view.layoutEdit.tree).toEqual([{axis:"row",a:"qa",b:"dev"}]);
  click("layout-reset");
  drop(50,59);
  expect(sent("team_create")).toHaveLength(0);
  apply();
  click("create");
  expect(sent("team_create")[0].layout).toEqual([{axis:"column",a:"dev",b:"qa"}]);
  expect(sent("team_create")[0].tab_names).toEqual([""]);
});

test("independent row and column dividers preview live percentages and save only on Apply",()=>{
  team("roles");
  const shell="@shell-"+"f".repeat(32);
  const tree={axis:"row",a:"dev",b:{axis:"column",a:"qa",b:shell}};
  data.team.layout=[tree];
  layoutDialog("layout-edit");
  for (const side of ["top","bottom","left","right"]) expect(draw().buttons.has("cn-layout-"+side)).toBeFalse();
  const split=layoutNode("resize-0-");
  expect(split.role).toBe("splitter");
  expect(split.tab_index).toBe(0);
  expect(split.tooltip).toContain("50%");
  expect(split.accessibility_label).toContain("宽度");
  const resize=(path:string,dx:number,dy:number)=>{
    layoutNode("branch-0-"+path).on_size_change({width:810,height:510},cx);
    const position={x:300,y:230};
    layoutNode("resize-0-"+path).on_mouse_down.left({position},cx);
    const next={x:position.x+dx,y:position.y+dy};
    layoutNode("preview").on_window_mouse_move({position:next,pressed_button:"left"},cx);
    expect(view.layoutEdit.drag).toBeFalsy();
    layoutNode("preview").on_window_mouse_up.left({position:next},cx);
  };
  resize("",120,100);
  expect(layoutNode("part-0-a").flex_grow).toBe(65);
  resize("b",90,-100);
  expect(layoutNode("part-0-ba").flex_grow).toBe(30);
  expect(layoutNode("part-0-bb").flex_grow).toBe(70);
  expect(sent("team_layout")).toHaveLength(0);
  expect(data.team.layout).toEqual([{axis:"row",a:"dev",b:{axis:"column",a:"qa",b:shell}}]);
  click("layout-reset");
  expect(view.layoutEdit.tree).toEqual([tree]);
  resize("",120,0);
  resize("b",0,-100);
  layoutNode("resize-0-b").on_key_down({key:"down"},cx);
  expect(layoutNode("part-0-ba").flex_grow).toBe(31);
  layoutNode("resize-0-b").on_mouse_down.left({click_count:2},cx);
  expect(layoutNode("part-0-ba").flex_grow).toBe(50);
  resize("b",0,-100);
  click("layout-save");
  expect(sent("team_layout")[0]).toMatchObject({expected_layout:[tree],
    layout:[{...tree,ratio:65,b:{...tree.b,ratio:30}}]});
  expect(sent("team_retry")).toHaveLength(0);
});

test("divider release outside the canvas is bounded and cancellation discards the draft",()=>{
  team("roles");
  const initial=[{axis:"row",ratio:60,a:"dev",b:"qa"}];
  data.team.layout=initial;
  const cancel=layoutDialog("layout-edit");
  layoutNode("branch-0-").on_size_change({width:1610,height:510},cx);
  layoutNode("resize-0-").on_mouse_down.left({position:{x:300,y:0}},cx);
  layoutNode("preview").on_window_mouse_move({position:{x:-3000,y:50},pressed_button:"left"},cx);
  expect(view.layoutEdit.tree[0].ratio).toBe(10);
  layoutNode("preview").on_window_mouse_move({position:{x:800,y:0}},cx);
  expect(view.layoutEdit.resize).toBeFalsy();
  cancel("layout-back");
  expect(sent("team_layout")).toHaveLength(0);
  expect(data.team.layout[0].ratio).toBe(60);
});

test("layout changes keep scoped routes, collapse old splits and refuse a stale save",()=>{
  team("roles");
  const prev=[{axis:"row",a:"dev",b:"qa"}];
  data.team.layout=prev;
  data.team.tab_names=["原标签"];
  const cancel=layoutDialog("layout-edit");
  click("layout-cell-dev");click("layout-separate");
  expect(view.layoutEdit.tree).toEqual(["qa","dev"]);
  click("layout-cell-dev");click("layout-before-0");
  expect(view.layoutEdit.tree).toEqual(["dev","qa"]);
  expect(view.layoutEdit.names).toEqual(["","原标签"]);
  cancel("layout-back");expect(sent("team_layout")).toHaveLength(0);
  layoutDialog("layout-edit");click("layout-cell-qa");
  layoutNode("cell-dev").on_key_down({key:"up"},cx);
  layoutNode("tab-0").on_click({click_count:2},cx);
  view.layoutEdit.rename.input.name.ref.set_value("前后端");
  expect(draw().labels).toContain("应用布局");
  const stale=draw().buttons.get("cn-layout-save")!;
  views[0].active=false;
  stale({},cx);
  expect(sent("team_layout")).toHaveLength(0);
  views[0].active=true;
  failure="stale layout";click("layout-save");
  expect(view.layoutEdit).toBeTruthy();
  expect(view.error).toContain("stale layout");
  failure="";click("layout-save");
  expect(sent("team_layout")[1]).toMatchObject({...scope,id:"m1",expected_crew:crew,expected_layout:prev,
    expected_tab_names:["原标签"],tab_names:["前后端"],layout:[{axis:"column",a:"qa",b:"dev"}]});
  expect(sent("team_layout")[0].operation_id).toBe(sent("team_layout")[1].operation_id);
  expect(sent("team_add")).toHaveLength(0);
  expect(sent("team_retry")).toHaveLength(0);
});

test("role addition resolves the draft cell to its final ID in one request",()=>{
  team("roles");click("live-add");
  const apply=layoutDialog();
  click("layout-tab-0");
  layoutNode("cell-dev").on_mouse_down.left({local_position:{x:50,y:59},bounds:{width:100,height:60}},cx);
  layoutNode("preview").on_window_mouse_up.left({position:{x:50,y:59}},cx);
  click("layout-cell-dev");
  layoutNode("resize-0-").on_key_down({key:"down"},cx);
  apply();
  view.form.rows[0].input.id.ref.set_value("audit");
  click("form-save");
  expect(sent("team_add")[0]).toMatchObject({member:{id:"audit"},expected_layout:["dev","qa"],
    expected_tab_names:["",""],tab_names:["",""],layout:[{axis:"column",a:"dev",b:"audit",ratio:51},"qa"]});
  expect(sent("team_layout")).toHaveLength(0);
});

test("dropping on a tab joins it, while a gap detaches a session without stealing a tab title",()=>{
  team("roles");
  data.team.tab_names=["界面","验收"];
  layoutDialog("layout-edit");
  const drop=(from:string,to:string)=>{
    layoutNode("cell-"+from).on_mouse_down.left({},cx);
    layoutNode(to).on_mouse_move({pressed_button:"left",bounds:{x:10,y:20,width:100,height:30}},cx);
    layoutNode("preview").on_window_mouse_up.left({position:{x:22,y:24}},cx);
  };
  drop("dev","tab-1");
  expect(view.layoutEdit.tree).toEqual([{axis:"row",a:"qa",b:"dev"}]);
  expect(view.layoutEdit.names).toEqual(["验收"]);
  drop("dev","before-0");
  expect(view.layoutEdit.tree).toEqual(["dev","qa"]);
  expect(view.layoutEdit.names).toEqual(["","验收"]);
  click("layout-rename");
  view.layoutEdit.rename.input.name.ref.set_value("长".repeat(65));
  click("layout-save");
  expect(sent("team_layout")).toHaveLength(0);
  view.back();
  expect(view.layoutEdit.rename).toBeNull();
  expect(sent("closeOverlay")).toHaveLength(0);
});

test("template layouts retain edits by stable row, survive a renamed ID, and initialize team creation",()=>{
  data.crews=[{...crew,layout:["qa","dev"],tab_names:["验证",""]}];
  click("edit-crew1");
  const apply=layoutDialog();
  click("layout-source-@row-1");
  click("layout-cell-@row-2");
  layoutNode("resize-0-").on_key_down({key:"left"},cx);
  apply();
  expect(sent("save_crew")).toHaveLength(0);
  view.form.rows[0].input.id.ref.set_value("web");
  click("form-save");
  const saved=sent("save_crew")[0].crew;
  expect(saved).toMatchObject({layout:[{axis:"row",a:"qa",b:"web",ratio:49}],tab_names:["验证"]});
  data.crews=[saved];start("create");click("choose-crew1");
  const cancel=layoutDialog();
  click("layout-cell-qa");click("layout-separate");
  cancel("layout-back");click("create");
  expect(sent("team_create")[0]).toMatchObject({layout:saved.layout,tab_names:["验证"]});
});

test("Apply updates only the template draft, cancel preserves it, and the nearby save commits it once",()=>{
  data.crews=[crew,{...crew,id:"crew2"}];
  click("edit-crew1");
  const apply=layoutDialog();
  expect(draw().labels).toContain("应用到草稿");
  click("layout-source-@row-2");click("layout-cell-@row-1");
  click("layout-rename");
  view.layoutEdit.rename.input.name.ref.set_value("联调");
  apply();
  expect(draw().labels).toContain("布局草稿");
  expect(draw().labels).toContain("1 页");
  expect(sent("save_crew")).toHaveLength(0);
  expect([...cache.entries()].flat().join(" ")).not.toContain("联调");
  const cancel=layoutDialog();
  expect(view.layoutEdit.names).toEqual(["联调"]);
  click("layout-cell-@row-2");click("layout-separate");
  expect(view.layoutEdit.tree).toHaveLength(2);
  cancel("layout-back");
  expect(draw().labels).toContain("1 页");
  expect(sent("save_crew")).toHaveLength(0);
  click("layout-save-template");
  expect(sent("save_crew")).toHaveLength(1);
  expect(sent("save_crew")[0].crew).toMatchObject({id:"crew1",tab_names:["联调"],
    layout:[{axis:"row",a:"dev",b:"qa"}]});
  click("edit-crew2");
  expect(draw().labels).toContain("2 页");
  expect(draw().buttons.has("cn-layout-save-template")).toBeFalse();
});

test("back from a template after applying a layout discards the whole unsaved draft",()=>{
  data.crews=[crew];click("edit-crew1");
  const apply=layoutDialog();
  click("layout-source-@row-2");click("layout-cell-@row-1");apply();
  expect(draw().labels).toContain("1 页");
  view.back();
  click("edit-crew1");
  expect(draw().labels).toContain("2 页");
  expect(sent("save_crew")).toHaveLength(0);
  expect(sent("team_layout")).toHaveLength(0);
});

test("template copies strip live shell seats, keep role splits and omit shell-only tab names",()=>{
  team("roles");
  data.team.layout=["@shell-"+"a".repeat(32),{axis:"column",a:"dev",b:"qa"}];
  data.team.tab_names=["工具","验收"];
  openDialog("save-as-template","template-copy");
  click("form-save");
  expect(sent("save_crew")[0].crew).toMatchObject({
    layout:[{axis:"column",a:"dev",b:"qa"}],tab_names:["验收"]});
});

test("layout shows wrapped role names, preserves full tips and can reposition a plain terminal",()=>{
  team("roles");
  const long="界面工程师".repeat(10);
  const shell="@shell-"+"f".repeat(32);
  data.team.crew=structuredClone(crew);
  data.team.crew.members[0].display_name=long;
  data.team.layout=["dev","qa",shell];data.team.tab_names=["","接口","工具"];
  layoutDialog("layout-edit");
  draw().sizes.get("cn-root")!({width:382},cx);
  layoutNode("cell-dev").on_size_change({width:132},cx);
  expect(layoutNode("cell-dev").tooltip).toContain(long);
  expect(draw().labels).toContain(long.slice(0,8));
  click("layout-tab-2");click("layout-cell-"+shell);click("layout-tab-1");
  click("layout-cell-qa");click("layout-save");
  expect(sent("team_layout")[0]).toMatchObject({
    layout:["dev",{axis:"row",a:"qa",b:shell}],tab_names:["","接口"]});
  expect(sent("terminal.close")).toHaveLength(0);
});

test("one tab opens the ready seat in a split and hiding the group never closes a terminal",()=>{
  team();data.team.layout=[{axis:"row",a:"qa",b:"dev"}];
  data.team.tab_names=["集成测试"];
  expect(draw().labels).toContain("集成测试");
  expect(draw().buttons.has("cn-role-dev")).toBeFalse();
  click("role-qa");
  expect(sent("terminal.show")[0]).toMatchObject({pane:"p1",terminal:"t7"});
  views[0].terminal="t7";draw();click("hide-qa");
  delete views[0].terminal;
  expect(draw().buttons.has("cn-role-qa")).toBeFalse();
  expect(sent("terminal.close")).toHaveLength(0);
  views[0].terminal="t7";
  expect(draw().buttons.has("cn-role-qa")).toBeTrue();
});

test("workspace picker searches roles and turns its own pane into a team on Enter",()=>{
  data.crews=[crew];start("create");
  view.entry.query.ref.set_value("review");
  expect(draw().buttons.has("cn-choose-crew1")).toBeTrue();
  view.entry.query.ref.listeners.get("submit")({},cx);
  expect(view.choice).toEqual(crew);
  expect(bindingNode("board")).toBeDefined();
  expect(sent("team_sources")).toHaveLength(1);
  view.entry.name.ref.set_value("接口设计");
  view.entry.name.ref.listeners.get("submit")({},cx);
  expect(sent("team_create")[0]).toMatchObject({...scope,name:"接口设计",template:crew,permission:"collaboration"});
  expect(sent("team_create")[0]).not.toHaveProperty("confirm_full");
  expect(sent("tab.new")[0]).toMatchObject({space:"s1",name:"接口设计",props:{...scope,page:"team",origin:"p1",team:"m1"}});
  expect(sent("team_chat")).toHaveLength(0);
});
test("a stale creation pane cannot start roles after moving or losing its local workspace",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  const submit=view.entry.name.ref.listeners.get("submit");
  const original=views[0];
  for (const changed of [[],[{...original,active:false}],[{...original,pane:"p2"}],
                         [{...original,space:"another"}],[{...original,project:"/elsewhere"}]]) {
    views=changed;
    submit({},cx);
  }
  expect(sent("team_create")).toHaveLength(0);
  expect(sent("tab.new")).toHaveLength(0);
});
test("native session choices are explicit per role, and a busy session can only fork",()=>{
  const busy={id:"99b7271d-e8e7-49f7-b9b1-7c10652d6ab6",busy:true,updated:10};
  const free={id:"33b7271d-e8e7-49f7-b9b1-7c10652d6abc",busy:false,updated:20};
  data.sources=[busy,free]; data.crews=[crew]; start("create");
  expect(sent("team_sources")).toHaveLength(0);
  click("choose-crew1");draw();draw();
  expect(sent("team_sources")).toHaveLength(1);
  expect(draw().buttons.has("cn-batch-resume-0")).toBeFalse();
  expect(sent("team_sources")[0]).toMatchObject({...scope,member:{agent:"codex"}});
  click("batch-resume-1");click("batch-target-0");click("batch-agent-claude");
  expect(sent("team_sources")[1]).toMatchObject({...scope,member:{agent:"claude"}});
  click("batch-fork-0");click("batch-target-1");click("create");
  expect(sent("team_create")[0]).toMatchObject({template:crew,
    sources:{dev:{mode:"resume",id:free.id},qa:{mode:"fork",id:busy.id}}});
  expect(sent("team_create")[0].template).not.toHaveProperty("sources");
  expect(sent("team_sources")).toHaveLength(2);
});

test("retained sessions require a fresh host check before preview and stay locked until the CLI exits",()=>{
  const id="99b7271d-e8e7-49f7-b9b1-7c10652d6ab6";
  data.sources=[{id,updated:10,busy:true,busyReason:"terminal",retained:"old-team-key"}];
  team("roles");click("live-add");click("source-0");
  const stale=draw().buttons.get("cn-source-0-peek-0")!;
  expect(draw().buttons.has("cn-source-0-resume-0")).toBeFalse();
  failure="terminal changed";
  stale({},cx);
  expect(draw().labels).toContain("terminal changed");
  expect(sent("terminal.peek")).toHaveLength(0);
  failure="";
  let late:Function=()=>{};
  data.emptyPeek=true;
  stale({},cx);
  expect(draw().labels.join(" ")).toMatch(/请重新打开会话列表|Reopen the session list/);
  data.emptyPeek=false;
  data.slowPeek=true;
  stale({},{...cx,timer:{after:(_:number,f:Function)=>late=f}});
  view.filter.ref.set_value("other");
  view.filter.ref.set_value("");
  late(cx);
  expect(sent("terminal.peek")).toHaveLength(0);
  data.slowPeek=false;
  click("source-0-peek-0");
  expect(sent("team_sources").at(-1)).toMatchObject({...scope,member:{agent:"claude"},peek:{id,key:"old-team-key"}});
  expect(sent("terminal.peek")).toEqual([{op:"terminal.peek",terminal:"t8"}]);
  expect(sent("terminal.kill")).toHaveLength(0);
  data.sources=[{id,updated:10,busy:false}];click("source-0");
  stale({},cx);expect(sent("terminal.peek")).toHaveLength(1);
  click("source-0-resume-0");
  view.form.rows[0].input.id.ref.set_value("qa2");click("form-save");
  expect(sent("team_add")[0].sources).toEqual({qa2:{id,mode:"resume"}});
});

test("a team cannot resume the same native session twice and choosing new clears its reservation",()=>{
  data.crews=[{...crew,members:crew.members.map(m=>({...m,agent:"codex"}))}];
  data.sources=[{id:"99b7271d-e8e7-49f7-b9b1-7c10652d6ab6",updated:10}];
  start("create");click("choose-crew1");
  click("batch-resume-0");click("batch-target-0");
  expect(draw().buttons.has("cn-batch-resume-0")).toBeFalse();
  click("batch-clear-0");
  expect(draw().buttons.has("cn-batch-resume-0")).toBeTrue();
  click("create");
  expect(sent("team_create")[0]).not.toHaveProperty("sources");
});

test("an asynchronous native lookup only updates the active agent on the board",()=>{
  data.crews=[crew];data.slow=true;
  data.sources=[{id:"99b7271d-e8e7-49f7-b9b1-7c10652d6ab6",busy:false,updated:10}];
  start("create");
  const later:Function[]=[];
  const delayed={...cx,timer:{after:(_ms:number,fn:Function)=>later.push(fn)}};
  draw().buttons.get("cn-choose-crew1")!({},delayed);
  expect(draw().labels).toContain("正在读取…");
  draw().buttons.get("cn-batch-agent-claude")!({},delayed);
  later[0](delayed);
  expect(sent("team_sources")).toHaveLength(2);
  later[1](delayed);
  expect(sent("team_sources").at(-1)).toMatchObject({...scope,ticket:"lookup",member:{agent:"claude"}});
  expect(draw().buttons.has("cn-batch-resume-0")).toBeTrue();
  expect(sent("team_create")).toHaveLength(0);
});

test("adding a role rechecks source context and keeps it out of member preferences",()=>{
  const id="99b7271d-e8e7-49f7-b9b1-7c10652d6ab6";
  data.sources=[{id,updated:10}];team("roles");
  click("live-add");
  const m=view.form.rows[0];
  expect(m.agent).toBe("claude");
  click("member-"+m.key+"-agent-codex");click("source-0");click("source-0-resume-0");
  click("member-"+m.key+"-agent-claude");click("form-save");
  expect(sent("team_add")).toHaveLength(0);
  expect(draw().labels.join(" ")).toContain("请重新选择会话");
  click("source-0");click("source-0-fork-0");
  m.input.id.ref.set_value("审核");click("form-save");
  const req=sent("team_add")[0];
  expect(req).toMatchObject({member:{id:"审核",agent:"claude"},sources:{"审核":{mode:"fork",id}}});
  expect(req.member).not.toHaveProperty("source");
});

test("template search uses display names and retains stable mention addresses",()=>{
  const template={...crew,members:[{...crew.members[0],display_name:"界面"}]};
  data.crews=[template];start("create");
  view.entry.query.ref.set_value("界面");
  click("choose-crew1");
  expect(draw().labels).toContain("界面");
  click("create");
  expect(sent("team_create")[0].template.members[0]).toMatchObject({id:"dev",display_name:"界面"});
});
test("double-clicking Create and pressing Enter before the pane changes creates one team",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  const create=draw().buttons.get("cn-create")!;
  create({},cx);
  create({},cx);
  view.entry.name.ref.listeners.get("submit")({},cx);
  expect(sent("team_create")).toHaveLength(1);
  expect(sent("team_create")[0]).toMatchObject({...scope,name:crew.name,template:crew});
  expect(sent("tab.new")).toHaveLength(1);
  expect(sent("tab.new")[0].props).toMatchObject({...scope,page:"team",team:"m1",origin:"p1"});
});
test("empty team and single-click back, close, remove and delete",()=>{
  start("create");click("empty");click("create");expect(sent("team_create")).toHaveLength(0);
  view.entry.name.ref.set_value("demo");click("create");
  expect(sent("team_create")[0].template).toBeUndefined();
  expect(sent("team_create")[0].permission).toBe("collaboration");
  data.crews=[crew];start();
  click("new-crew");click("member-2-remove");expect(view.form.rows).toHaveLength(1);
  click("form-back");expect(view.form).toBeNull();
  click("delete-crew1");expect(sent("delete_crew")).toHaveLength(1);
  view.back();expect(sent("tab.close")).toEqual([{op:"tab.close",id:"tab1"}]);
});
test("both team types offer the same three permission levels and allow explicit inheritance",()=>{
  data.crews=[crew];
  for (const choice of ["empty","choose-crew1"]) {
    start("create");click(choice);
    view.render().calls.on_size_change({width:300},cx);
    expect(draw().buttons.has("cn-permission-full")).toBeFalse();
    expect(draw().labels).toContain("创建小队");
    click("permission");
    expect(draw().slots.has("cn-popup-permission")).toBeTrue();
    const {buttons,labels}=draw();
    for (const level of ["inherit","collaboration","full"])
      expect(buttons.has("cn-permission-"+level)).toBeTrue();
    for (const caption of ["继承智能体","协作授权","完全授权"]) expect(labels).toContain(caption);
    expect(labels.join(" ")).toContain("直接修改本队角色名称、职责和提示词");
    click("permission-inherit");
    view.entry.name.ref.set_value("继承");
    view.entry.name.ref.listeners.get("submit")({},cx);
    const created=sent("team_create").at(-1);
    expect(created.permission).toBe("inherit");
    expect(created).not.toHaveProperty("confirm_full");
  }
  expect(sent("team_create")).toHaveLength(2);
});
test("full access requires one explicit confirmation for the current team, even on repeated Enter",()=>{
  data.crews=[crew];start("create");click("choose-crew1");click("permission");click("permission-full");
  const submit=view.entry.name.ref.listeners.get("submit");
  expect(draw().labels.join(" ")).toContain("沙盒外运行");
  submit({},cx);submit({},cx);
  expect(sent("team_create")).toHaveLength(0);
  const stale=draw().buttons.get("cn-full-confirm")!;
  view.entry.name.ref.set_value("新名称");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  stale({},cx);
  click("create");click("permission");click("permission-inherit");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  click("permission");click("permission-full");click("create");click("change");click("empty");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  expect(draw().labels.join(" ")).toContain("直接修改本队角色名称、职责和提示词");
  click("permission");click("permission-full");click("create");click("full-cancel");
  expect(sent("team_create")).toHaveLength(0);
  click("create");view.back();
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  expect(view.entry.name.ref.value()).toBe("新名称");
  click("create");
  const confirm=draw().buttons.get("cn-full-confirm")!;
  confirm({},cx);confirm({},cx);
  expect(sent("team_create")).toHaveLength(1);
  expect(sent("team_create")[0]).toMatchObject({...scope,name:"新名称",permission:"full",confirm_full:true,workspace_choice:""});
  expect(sent("tab.new")).toHaveLength(1);
});
test("remembered access follows this workspace on create and add, never on a retry or a custom folder",()=>{
  data.crews=[crew];
  data.workspace_permission={permission:"full",revision:"saved-a"};
  start("create");click("choose-crew1");
  expect(sent("templates").at(-1)).toMatchObject(scope);
  expect(draw().labels).toContain("完全授权");
  click("create");
  expect(sent("team_create")[0]).toMatchObject({permission:"full",workspace_choice:"saved-a"});
  expect(sent("team_create")[0]).not.toHaveProperty("confirm_full");
  team("roles");data.team.permission="collaboration";
  click("live-add");click("form-save");
  expect(sent("team_add")[0]).toMatchObject({permission:"full",workspace_choice:"saved-a"});
  expect(sent("team_add")[0]).not.toHaveProperty("confirm_full");
  click("live-add");view.form.rows[0].input.cwd.ref.set_value("/tmp/elsewhere");
  click("form-save");
  expect(sent("team_add")).toHaveLength(1);
  expect(draw().buttons.has("cn-full-confirm")).toBeTrue();
  click("full-cancel");click("form-back");
  data.team.permission="full";revision++;click("retry-qa");
  expect(draw().buttons.has("cn-full-confirm")).toBeTrue();
  expect(sent("team_retry")).toHaveLength(0);
});

test("only a successful explicit choice changes the default, and forgetting it does not launch a team",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  click("permission");click("permission-inherit");
  expect(sent("team_create")).toHaveLength(0);
  click("create");
  expect(sent("team_create")[0]).toMatchObject({permission:"inherit",workspace_choice:""});
  data.workspace_permission={permission:"full",revision:"approved"};
  team("roles");click("live-add");click("permission");click("permission-collaboration");click("form-save");
  expect(sent("team_add")[0]).toMatchObject({permission:"collaboration",workspace_choice:"approved"});
  start("create");click("empty");click("permission-forget");
  expect(sent("workspace_permission_reset")[0]).toMatchObject({...scope,origin:"p1",workspace_choice:"approved"});
  expect(sent("team_create")).toHaveLength(1);
});
test("changing a saved template invalidates the pending full access confirmation",()=>{
  data.crews=[crew];start("create");click("choose-crew1");click("permission");click("permission-full");click("create");
  const stale=draw().buttons.get("cn-full-confirm")!;
  const changed={...crew,members:crew.members.slice(0,1)};
  data.crews=[changed];revision++;
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  stale({},cx);
  expect(sent("team_create")).toHaveLength(0);
  click("change");click("choose-crew1");click("permission");click("permission-full");click("create");click("full-confirm");
  expect(sent("team_create")).toHaveLength(1);
  expect(sent("team_create")[0]).toMatchObject({...scope,template:changed,permission:"full",confirm_full:true});
});
test("old and collaboration teams keep their default when adding or retrying roles",()=>{
  for (const permission of [undefined,"collaboration"]) {
    team("roles");data.team.permission=permission;
    expect(draw().labels).toContain(permission ? "协作授权":"继承智能体");
    expect(draw().buttons.has("cn-permission-full")).toBeFalse();
    click("retry-qa");click("live-add");
    expect(draw().labels.join(" ")).toContain("新增角色使用此权限");
    click("form-save");
    for (const op of ["team_retry","team_add"]) {
      const action=sent(op).at(-1);
      expect(action).not.toHaveProperty("confirm_full");
      expect(action).not.toHaveProperty("permission");
    }
  }
  expect(sent("team_retry")).toHaveLength(2);
  expect(sent("team_add")).toHaveLength(2);
});
test("full access to add a role is scoped to the current member draft and expires on failure",()=>{
  team("roles");data.team.permission="full";
  click("live-add");click("form-save");
  const stale=draw().buttons.get("cn-full-confirm")!;
  view.form.rows[0].input.id.ref.set_value("前端");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  stale({},cx);
  click("form-save");click("full-cancel");
  expect(sent("team_add")).toHaveLength(0);
  click("form-save");failure="offline";click("full-confirm");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  failure="";click("form-save");
  expect(sent("team_add")).toHaveLength(1);
  click("full-confirm");
  const attempts=sent("team_add");
  expect(attempts[0]).toMatchObject({...scope,id:"m1",member:{id:"前端"},confirm_full:true});
  expect(attempts[0]).not.toHaveProperty("permission");
  expect(attempts[1]).toEqual(attempts[0]);
});
test("full access retry is tied to the failed role owner and the active dock",()=>{
  prefs.locale="en";team("roles");data.team.permission="full";
  click("retry-qa");
  expect(draw().labels.join(" ")).toContain("outside its sandbox");
  const stale=draw().buttons.get("cn-full-confirm")!;
  data.conversations[1].owner="replacement";revision++;
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  stale({},cx);
  click("retry-qa");
  const moved=draw().buttons.get("cn-full-confirm")!;
  views[0].id="elsewhere";moved({},cx);
  expect(sent("team_retry")).toHaveLength(0);
  views[0].id="m1";
  click("retry-qa");click("full-confirm");
  expect(sent("team_retry")).toHaveLength(1);
  expect(sent("team_retry")[0]).toMatchObject({...scope,id:"m1",member:"qa",owner:"replacement",confirm_full:true});
  expect(sent("team_retry")[0]).not.toHaveProperty("permission");
});
test("role tabs mount the existing terminal, hide it and leave the CLI alive",()=>{
  team();
  click("role-dev");expect(sent("terminal.show")[0]).toMatchObject({pane:"p1",terminal:"t7"});
  views[0].terminal="t7";
  expect(draw().buttons.has("cn-team-send")).toBeFalse();
  click("hide-dev");expect(sent("terminal.show")[1]).toEqual({op:"terminal.show",pane:"p1"});
  views[0].terminal=null;
  expect(draw().buttons.has("cn-role-dev")).toBeFalse();
  // Reopening from the separate dock updates the host's terminal selection.
  views[0].terminal="t7"; draw();
  views[0].terminal=null;
  expect(draw().buttons.has("cn-role-dev")).toBeTrue();
  click("hide-dev");
  click("people");click("open-dev");expect(draw().buttons.has("cn-role-dev")).toBeTrue();
  expect(sent("terminal.kill")).toHaveLength(0);
});

test("team-wide changes confirm once and cover each role and the default in one operation",()=>{
  team("roles");data.team.permission="collaboration";
  views[0].terminal="t7";
  data.conversations[0].status="unreported";
  click("team-permission");click("team-permission-full");
  expect(draw().labels.join(" ")).toContain("沙盒外运行");
  expect(draw().labels.join(" ")).toContain("请先确认以下终端空闲");
  click("team-cancel");
  expect(sent("team_permission")).toHaveLength(0);
  click("team-permission");click("team-permission-full");
  const confirm=draw().buttons.get("cn-team-confirm")!;
  confirm({},cx);confirm({},cx);
  expect(sent("team_permission")).toHaveLength(1);
  const req=sent("team_permission")[0];
  expect(req).toMatchObject({...scope,id:"m1",permission:"full",expected_permission:"collaboration",
    confirm_replace:true,confirm_full:true,expected_crew:crew});
  expect(req.roles).toEqual([
    {member:"dev",owner:"dev-route",expected_status:"unreported",permission:"collaboration",confirm_idle:true},
    {member:"qa",owner:"old",expected_status:"failed",permission:"collaboration"},
  ]);
  expect(req.operation_id).toBeTruthy();
  expect(sent("team_edit")).toHaveLength(0);
  expect(sent("terminal.kill")).toHaveLength(0);
  expect(sent("terminal.show")).toEqual([{op:"terminal.show",pane:"p1"}]);
});
test("mixed permissions allow selecting the current team default to remove role overrides",()=>{
  team("roles");data.team.permission="collaboration";
  views[0].terminal="t7";
  data.conversations[0].status="working";data.conversations[1].permission="inherit";
  expect(draw().labels).toContain("分别设置");
  click("team-permission");click("team-permission-collaboration");click("team-confirm");
  expect(sent("team_permission")[0].permission).toBe("collaboration");
  expect(sent("team_permission")[0]).not.toHaveProperty("confirm_full");
  expect(sent("terminal.show")).toHaveLength(0);
  click("team-permission");click("team-permission-inherit");
  expect(draw().labels.join(" ")).toContain("等待角色空闲");
  expect(draw().buttons.has("cn-team-confirm")).toBeFalse();
});
test("a stale team-wide review cannot be accepted after the roster or pane changes",()=>{
  team("roles");data.team.permission="inherit";
  click("team-permission");click("team-permission-collaboration");
  const confirm=draw().buttons.get("cn-team-confirm")!;
  data.conversations[0].owner="new";revision++;
  expect(draw().buttons.has("cn-team-confirm")).toBeFalse();
  confirm({},cx);
  click("team-permission");click("team-permission-full");
  const stale=draw().buttons.get("cn-team-confirm")!;
  views[0].pane="other";stale({},cx);
  expect(sent("team_permission")).toHaveLength(0);
});
test("empty teams can update their default without making a session",()=>{
  team("roles");data.team.crew={...crew,members:[]};data.conversations=[];
  click("team-permission");click("team-permission-collaboration");click("team-confirm");
  expect(sent("team_permission")[0]).toMatchObject({roles:[],permission:"collaboration"});
  expect(sent("terminal.show")).toHaveLength(0);
});
test("Claude confirmation distinguishes restart from Codex replacement and expires with the original session",()=>{
  team("roles");data.team.permission="collaboration";
  const qa=data.conversations[1];
  Object.assign(qa,{status:"idle",terminal:"t8",session:"original"});
  click("team-permission");click("team-permission-full");
  const review=draw();
  expect(review.labels).toContain("继续原 Claude 会话 · @qa");
  expect(review.labels).toContain("将新建会话 · @dev");
  expect(review.labels.join(" ")).toContain("沿用原会话 ID");
  qa.session="changed"; revision++;draw();
  review.buttons.get("cn-team-confirm")!({},cx);
  expect(sent("team_permission")).toHaveLength(0);
  click("team-permission");click("team-permission-full");click("team-confirm");
  expect(sent("team_permission")[0]).toMatchObject({confirm_resume:true,confirm_full:true,confirm_replace:true});
  expect(sent("team_permission")[0].roles[1]).not.toHaveProperty("session");
  click("permission-qa");click("permission-qa-full");
  expect(draw().labels).toContain("完全授权并继续原会话");
  click("replace-confirm");
  expect(sent("team_edit")[0]).toMatchObject({member:"qa",owner:"old",confirm_resume:true,confirm_full:true});
  expect(sent("terminal.kill")).toHaveLength(0);
});

test("offline and uninitialized Claude roles only save permissions and require no restart consent",()=>{
  team("roles");data.team.permission="collaboration";
  data.conversations[0].status="offline";data.conversations[0].terminal="";
  click("team-permission");click("team-permission-full");
  expect(draw().labels).toContain("仅保存权限，不启动角色 · @dev, @qa");
  click("team-confirm");
  expect(sent("team_permission")[0]).not.toHaveProperty("confirm_resume");
  click("permission-qa");click("permission-qa-full");click("replace-confirm");
  expect(sent("team_edit")[0]).not.toHaveProperty("confirm_resume");
  expect(sent("team_edit")[0].confirm_full).toBeTrue();
});

test("Codex permissions require a confirmed new session and never terminate the existing one",()=>{
  team("roles");data.team.permission="collaboration";
  views[0].terminal="t7";
  click("permission-dev");
  expect([...draw().slots.keys()]).toEqual(["cn-popup-permission-dev"]);
  click("permission-dev-full");
  expect(draw().labels.join(" ")).toContain("原终端和历史记录保留");
  expect(draw().labels.join(" ")).toContain("沙盒外运行");
  click("replace-cancel");
  expect(sent("team_edit")).toHaveLength(0);
  click("permission-dev");click("permission-dev-full");
  const confirm=draw().buttons.get("cn-replace-confirm")!;
  confirm({},cx);confirm({},cx);
  expect(sent("team_edit")).toHaveLength(1);
  expect(sent("team_edit")[0]).toMatchObject({...scope,id:"m1",member:"dev",owner:"dev-route",
    permission:"full",confirm_replace:true,confirm_full:true,expected_crew:crew});
  expect(sent("terminal.show")).toEqual([{op:"terminal.show",pane:"p1"}]);
  views[0].terminal=null;
  data.conversations[0].permission="full";revision++;
  click("permission-dev");click("permission-dev-inherit");click("replace-confirm");
  expect(sent("team_edit")[1]).toMatchObject({permission:"inherit",confirm_replace:true});
  expect(sent("team_edit")[1]).not.toHaveProperty("confirm_full");
  expect(sent("terminal.kill")).toHaveLength(0);
  expect(sent("team_add")).toHaveLength(0);
  expect(sent("team_retry")).toHaveLength(0);
});
test("completed turns allow replacement only while the same status is still confirmed",()=>{
  team("roles");data.team.permission="collaboration";
  data.conversations[0].status="done";revision++;
  click("permission-dev");click("permission-dev-inherit");
  const stale=draw().buttons.get("cn-replace-confirm")!;
  data.conversations[0].status="idle";revision++;
  expect(draw().buttons.has("cn-replace-confirm")).toBeFalse();
  stale({},cx);
  expect(sent("team_edit")).toHaveLength(0);
  data.conversations[0].status="done";revision++;
  click("permission-dev");click("permission-dev-inherit");click("replace-confirm");
  expect(sent("team_edit")[0]).toMatchObject({permission:"inherit",confirm_replace:true,expected_status:"done"});
  expect(sent("team_edit")[0]).not.toHaveProperty("confirm_idle");
  expect(sent("terminal.kill")).toHaveLength(0);
});
test("a launcher without a busy signal requires explicit manual idle verification",()=>{
  team("roles"); data.team.permission="collaboration";
  data.conversations[0].status="unreported";revision++;
  click("permission-dev");click("permission-dev-inherit");
  expect(draw().labels.join(" ")).toContain("请先查看角色终端");
  const stale=draw().buttons.get("cn-replace-confirm")!;
  data.conversations[0].status="working";revision++;
  draw();stale({},cx);
  expect(sent("team_edit")).toHaveLength(0);
  data.conversations[0].status="unreported";revision++;
  click("permission-dev");click("permission-dev-inherit");click("replace-confirm");
  expect(sent("team_edit")[0]).toMatchObject({permission:"inherit",confirm_replace:true,confirm_idle:true});
});
test("role permission confirmation cannot move to a new owner, busy role, or different pane",()=>{
  team("roles");
  click("permission-dev");click("permission-dev-full");
  const stale=draw().buttons.get("cn-replace-confirm")!;
  data.conversations[0].owner="replaced";revision++;
  expect(draw().buttons.has("cn-replace-confirm")).toBeFalse();
  stale({},cx);
  data.conversations[0].status="working";revision++;
  click("permission-dev");click("permission-dev-full");
  expect(draw().labels.join(" ")).toContain("等待角色空闲");
  expect(draw().buttons.has("cn-replace-confirm")).toBeFalse();
  click("permission-qa");click("permission-qa-collaboration");
  const moved=draw().buttons.get("cn-replace-confirm")!;
  views[0].pane="new-pane";moved({},cx);
  expect(sent("team_edit")).toHaveLength(0);
});
test("retry follows the role's actual permission independently of the team default",()=>{
  team("roles");data.team.permission="inherit";data.conversations[1].permission="full";
  click("retry-qa");
  expect(sent("team_retry")).toHaveLength(0);
  click("full-confirm");
  expect(sent("team_retry")[0].confirm_full).toBeTrue();
  data.team.permission="full";data.conversations[1].permission="collaboration";revision++;
  click("retry-qa");
  expect(sent("team_retry")).toHaveLength(2);
  expect(sent("team_retry")[1]).not.toHaveProperty("confirm_full");
});
function openDialog(button:string,page:string) {
  click(button);
  const dialog=sent("openOverlay").at(-1);
  expect(dialog).toMatchObject({kind:"dialog",frame:"none",mod:"herdr-team",modal:true,props:{...scope,page,team:"m1",pane:"p1"}});
  expect(dialog).not.toHaveProperty("height");
  expect(dialog.props).not.toHaveProperty("crew");
  options={...dialog.props,overlay:"team-dialog"};
  view=new Workbench();view.init({},cx);draw();
}
test("compact role header keeps avatars, permissions, session actions and the small sidebar usable",()=>{
  team("roles");
  data.conversations[0].session="test-session";
  data.team.permission="collaboration";
  for (const width of [418,310,250,425]) {
    view.render().calls.on_size_change({width},cx);
    const panel=draw();
    for (const op of ["avatar-dev","show-dev","copy-dev","open-dev","edit-role-dev","permission-dev","retry-qa"])
      expect(panel.buttons.has("cn-"+op)).toBeTrue();
    expect(panel.labels).not.toContain("新增角色使用此权限，重试沿用角色当前权限。");
    expect(panel.labels.includes("Codex CLI")).toBe(width>=340);
  }
});
function find(node:any,id:string):any {
  if(node.calls?.id===id)return node;
  for(const v of node.nodes??[]) {const item=find(v,id);if(item)return item;}
}
test("seen-only updates refresh role cards while confirmed actions retain the original CLI status",()=>{
  team("roles");
  const role=data.conversations[0];
  Object.assign(role,{status:"done",display_status:"done"});
  expect(draw().labels).toContain("已完成");
  role.display_status="idle";
  seenRevision++;
  expect(draw().labels).toContain("空闲");
  expect(draw().labels).not.toContain("已完成");
  expect(find(view.render(),"cn-show-dev").calls.tooltip).toBe("@dev · 空闲");
  expect(sent("team_snapshot")).toHaveLength(2);
  expect(view.role("dev").status).toBe("done");
  openRoleControl("offline");
  click("role-confirm");
  expect(sent("team_offline")[0]).toMatchObject({member:"dev",owner:"dev-route",expected_status:"done"});
});
test("split tab shows the most urgent role without changing the focused terminal or hiding blockers",()=>{
  team();
  data.team.layout=[{axis:"row",a:"dev",b:"qa"}];
  views[0].terminal="t7";
  data.conversations=[
    {member:"dev",terminal:"t7",owner:"dev-route",status:"done",display_status:"idle"},
    {member:"qa",terminal:"t8",owner:"qa-route",status:"idle",display_status:"done"},
  ];
  const check=(label:string,color:string)=>{
    const tab=find(view.render(),"cn-role-dev");
    expect(tab.calls.tooltip).toBe("@dev · 空闲  /  @qa · "+label);
    expect(tab.nodes.at(-1).calls.bg).toBe(color);
  };
  check("已完成",colors.done);
  click("role-dev");
  expect(sent("terminal.show").at(-1)).toMatchObject({pane:"p1",terminal:"t7"});
  const qa=data.conversations[1];
  qa.display_status="idle";seenRevision++;
  check("空闲",colors.muted);
  qa.status="working";revision++;
  check("工作中",colors.working);
  qa.status="waiting_permission";revision++;
  check("等待授权",colors.blocked);
  qa.status="exited";revision++;
  check("离线",colors.muted);
  qa.status="done";delete qa.display_status;revision++;
  check("已完成",colors.done);
});
test("overflow moves only the role name, and all three rows keep their places",()=>{
  team("roles");
  data.team.crew=structuredClone(crew);
  data.team.crew.members[0].display_name="长名称".repeat(10);
  const label=()=>find(view.render(),"role-name-m1-dev");
  draw().sizes.get("role-view-m1-dev")!({width:120},cx);
  draw().sizes.get("role-name-m1-dev")!({width:185},cx);
  expect(label().calls.loop).toBe("left");
  const root=view.render();
  expect(find(root,"cn-identity-dev")).toBeTruthy();
  expect(find(root,"cn-role-status-dev")).toBeTruthy();
  expect(find(find(root,"cn-role-access-dev"),"cn-permission-dev")).toBeTruthy();
  data.team.crew.members[0].display_name="改名后的长名称".repeat(6);
  revision++;
  draw().sizes.get("role-name-m1-dev")!({width:212},cx);
  expect(label().calls.loop).toBe("left");
  prefs.reduce_motion=true;
  expect(label().calls.loop).toBeUndefined();
  prefs.reduce_motion=false;
  draw().sizes.get("role-view-m1-dev")!({width:260},cx);
  expect(label().calls.loop).toBeUndefined();
});
test("isolated sidebar and team mod roots render the same automatic and custom avatars",()=>{
  const source=(mod:string)=>readFileSync(new URL("../defaults/mods/"+mod+"/portraits.js",import.meta.url),"utf8");
  expect(source("herdr-team")).toBe(source("sheet-side"));
});
test("avatar picker offers all twelve local presets, automatic selection and validated custom text",()=>{
  team("roles");
  openDialog("avatar-dev","role-edit");
  for(const id of ["fox","cat","penguin","owl","dog","raccoon","lion","tiger","rabbit","panda","koala","frog"]){
    click("edit-avatar"); click("edit-avatar-"+id);
    expect(view.edit.avatar).toBe("preset:"+id);
  }
  click("edit-avatar"); click("edit-avatar-auto");
  expect(view.edit.avatar).toBe("");
  click("edit-avatar");
  const ref=view.edit.avatarInput.body.ref;
  ref.set_value("bad/path");click("edit-avatar-apply");
  expect(view.edit.avatar).toBe("");
  view.back();expect(sent("closeOverlay")).toHaveLength(0);
  click("edit-avatar");ref.set_value("🐱");
  ref.listeners.get("submit")({},cx);
  expect(view.edit.avatar).toBe("text:🐱");
  click("edit-save");expect(ref.active).toBeFalse();
  const req=sent("team_edit")[0];
  expect(req).toMatchObject({member:"dev",owner:"dev-route",avatar:"text:🐱"});
  expect(req).not.toHaveProperty("confirm_replace");
});
test("editing a role name and prompt preserves its address and running session",()=>{
  team("roles");data.conversations[0].permission="full";
  openDialog("edit-role-dev","role-edit");
  const n=view.edit.input;
  expect(n.role.ref.value()).toBe("Developer");
  n.display_name.ref.set_value("前端");n.role.ref.set_value("开发者");
  expect(draw().labels).not.toContain("职责");
  expect(n.duty).toBeUndefined();
  n.prompt.ref.set_value("按规范修改");
  failure="offline";click("edit-save");
  expect(sent("closeOverlay")).toHaveLength(0);expect(n.prompt.ref.value()).toBe("按规范修改");
  failure="";
  const save=draw().buttons.get("cn-edit-save")!;
  save({},cx);save({},cx);
  expect(sent("team_edit")).toHaveLength(2);
  const [attempt,success]=sent("team_edit");
  expect(attempt).toEqual(success);
  expect(success).toMatchObject({...scope,id:"m1",member:"dev",owner:"dev-route",expected_crew:crew,permission:"full",
    display_name:"前端",role:"开发者",prompt:"按规范修改"});
  expect(success).not.toHaveProperty("duty");
  expect(success).not.toHaveProperty("confirm_full");
  expect(success).not.toHaveProperty("confirm_replace");
  expect(sent("closeOverlay")).toEqual([{op:"closeOverlay",id:"team-dialog"}]);
});
test("role edit uses the preset picker without touching the live handle or legacy instructions",()=>{
  team("roles");
  data.team.crew={...crew,members:[{...crew.members[0],duty:"旧补充说明"},crew.members[1]]};
  openDialog("edit-role-dev","role-edit");
  click("edit-roles");click("edit-role-2");
  expect(view.edit.input.prompt.ref.value()).toContain("回归");
  expect(view.edit.input.display_name.ref.value()).toBe("");
  click("edit-save");
  const req=sent("team_edit")[0];
  expect(req).toMatchObject({member:"dev",role:"审阅者",owner:"dev-route",display_name:""});
  expect(req.expected_crew.members[0].duty).toBe("旧补充说明");
  expect(req).not.toHaveProperty("duty");
});
test("role edit checks the session route on save and a single close abandons the draft",()=>{
  team("roles");openDialog("edit-role-dev","role-edit");
  view.edit.input.display_name.ref.set_value("名字");
  data.conversations[0].owner="different";click("edit-save");
  expect(draw().labels.join(" ")).toContain("角色已变更");
  click("dialog-close");
  expect(sent("team_edit")).toHaveLength(0);
  expect(sent("closeOverlay")).toHaveLength(1);
});
test("save as template pre-fills all roles and creates a copy without team permissions or template id",()=>{
  team("roles");data.team.permission="full";
  data.team.crew={...crew,members:[{...crew.members[0],display_name:"前端",prompt:"修复界面",duty:"旧版补充",args:["--a"]},crew.members[1]]};
  openDialog("save-as-template","template-copy");
  expect(draw().labels).toContain("新建模板");
  expect(view.form.input.name.ref.value()).toBe("Demo");
  expect(view.form.rows.length).toBe(2);
  expect(view.form.rows[0].input.display_name.ref.value()).toBe("前端");
  const member=view.form.rows[0];
  click("member-"+member.key+"-avatar");click("member-"+member.key+"-avatar-owl");
  view.form.input.name.ref.set_value("新模板");click("form-save");
  const copy=sent("save_crew")[0].crew;
  expect(copy.name).toBe("新模板");
  expect(copy.members[0]).toMatchObject({id:"dev",display_name:"前端",prompt:"修复界面",duty:"旧版补充",args:["--a"],avatar:"preset:owl"});
  expect(copy).not.toHaveProperty("id");expect(copy).not.toHaveProperty("permission");
  expect(copy.members[0]).not.toHaveProperty("permission");
  expect(sent("closeOverlay")).toHaveLength(1);
  expect(sent("team_edit")).toHaveLength(0);
  expect(sent("team_create")).toHaveLength(0);
});
test("a stale split tab cannot open a recycled address of another role",()=>{
  team();data.team.layout=[{axis:"row",a:"dev",b:"qa"}];
  const stale=draw().buttons.get("cn-role-dev")!;
  data.conversations=[{member:"qa",owner:"new",terminal:"t7",status:"idle"}];
  stale({},cx);
  expect(sent("terminal.show")).toHaveLength(0);
  expect(view.error).toBeTruthy();
});
function openRoleControl(action:string){
  click(action+"-dev");
  const dialog=sent("openOverlay").at(-1);
  expect(dialog).toMatchObject({kind:"dialog",frame:"none",modal:true});
  expect(dialog).not.toHaveProperty("height");
  const route=dialog.props;
  expect(route).toMatchObject({...scope,team:"m1",member:"dev",owner:"dev-route",page:"role-action",action});
  options={...route,overlay:"actions"};
  view=new Workbench();view.init({},cx);
}
test("short role dialogs and long editors share a single rounded surface with a scrollable height cap",()=>{
  for(const page of ["offline","close","remove","role-edit","template-copy"]) {
    team("roles");
    if(page==="role-edit" || page==="template-copy")
      openDialog(page==="role-edit"?"edit-role-dev":"save-as-template",page);
    else openRoleControl(page);
    const root=view.render().calls;
    expect(root.rounded).toBe(16);
    expect(root).toHaveProperty("overflow_hidden");
    expect(root).toHaveProperty("max_h_full");
    expect(root).not.toHaveProperty("h_full");
    const children=view.render().nodes;
    const scroll=children.find((node:any)=>node.calls?.id==="cn-scroll");
    expect(scroll.calls).toHaveProperty("overflow_y_scrollbar");
    if(page==="role-edit") {
      const footer=children.at(-1);
      expect(footer.calls).toHaveProperty("flex_none");
      expect(footer.nodes.map((node:Node)=>node.calls.id)).toEqual(["cn-edit-cancel","cn-edit-save"]);
    }
    draw();
  }
});
test("normal offline roles omit only the redundant exit notice and keep real errors visible",()=>{
  team("roles");
  Object.assign(data.conversations[0],{status:"exited",terminal:"",error:"角色已停止，可重新初始化 / Role stopped. Initialize again"});
  revision++;
  expect(draw().labels.join("")).not.toContain("角色已停止");
  expect(draw().buttons.has("cn-online-dev")).toBeTrue();
  data.conversations[0].error="Unexpected exit 42";
  revision++;
  expect(draw().labels.join("")).toContain("Unexpected exit 42");
});
test("taking a role offline requires confirmation for the reviewed route and unknown activity",()=>{
  team("roles");
  data.conversations[0].status="unreported";
  openRoleControl("offline");
  expect(sent("team_offline")).toHaveLength(0);
  expect(draw().labels.join("")).toContain("已确认空闲");
  click("role-confirm");
  expect(sent("team_offline")[0]).toMatchObject({...scope,id:"m1",member:"dev",owner:"dev-route",expected_status:"unreported",confirm_idle:true});
  expect(sent("terminal.kill")).toHaveLength(0);
  expect(sent("closeOverlay")).toHaveLength(1);
});
test("role controls cannot close a busy or recycled terminal or send on cancel",()=>{
  team("roles");openRoleControl("close");click("role-cancel");
  team("roles");openRoleControl("close");
  data.conversations[0].owner="changed";click("role-confirm");
  team("roles");data.conversations[0].status="working";openRoleControl("close");click("role-confirm");
  expect(sent("team_close")).toHaveLength(0);
  expect(sent("terminal.kill")).toHaveLength(0);
});
test("online explains when an empty conversation must be created and respects full access",()=>{
  team("roles");
  Object.assign(data.conversations[0],{terminal:"",status:"offline",closed:true,needs_new:true,permission:"full"});
  openRoleControl("online");
  expect(draw().labels.join("")).toContain("新建空白会话");
  expect(sent("team_online")).toHaveLength(0);
  click("role-confirm");
  expect(sent("team_online")[0]).toMatchObject({owner:"dev-route",expected_status:"offline",confirm_full:true,confirm_new:true});
});
test("removing an online role first closes its exact route and keeps historical identity",()=>{
  team("roles");
  openRoleControl("remove");
  click("role-confirm");
  expect(sent("team_close")[0]).toMatchObject({member:"dev",owner:"dev-route",expected_status:"idle"});
  expect(sent("team_remove")[0]).toMatchObject({member:"dev",owner:"dev-route",expected_status:"offline",
    expected_crew:crew,expected_layout:["dev","qa"],expected_tab_names:["",""]});
  expect(sent("team_delete")).toHaveLength(0);
});
test("workspace rename edits just the display name and closed seats stay hidden",()=>{
  team();
  data.conversations[0].closed=true;
  expect(draw().buttons.has("cn-role-dev")).toBeFalse();
  options={...scope,team:"m1",member:"dev",owner:"dev-route",page:"role-action",action:"rename",overlay:"rename"};
  view=new Workbench();view.init({},cx);
  view.edit.input.display_name.ref.set_value("前端负责人");click("role-confirm");
  expect(sent("team_edit")[0]).toMatchObject({member:"dev",owner:"dev-route",display_name:"前端负责人"});
  expect(sent("team_edit")[0]).not.toHaveProperty("prompt");
});
test("a standalone shell is navigable but never a role or a chat recipient",()=>{
  team();
  const key="@shell-"+"a".repeat(32);
  data.team.layout=[key,{axis:"row",a:"dev",b:"qa"}];
  views[0].shells={[key]:{owner:key,terminal:"t9"}};
  click("role-"+key);
  expect(sent("terminal.show")[0]).toMatchObject({terminal:"t9"});
  click("recipients");
  expect(draw().buttons.has("cn-recipient-member-"+key)).toBeFalse();
  expect(sent("team_chat")).toHaveLength(0);
});
test("team tab strip leaves split controls to the native pane headers",()=>{
  team();
  views[0].terminal="t7";
  const {buttons}=draw();
  expect(buttons.has("cn-hide-dev")).toBeTrue();
  for(const action of ["right","down","close"]) expect(buttons.has("cn-team-pane-"+action)).toBeFalse();
});
test("an exited seat creates a shell only on a user click, checks the owner and never retries on refresh",()=>{
  team();
  Object.assign(data.conversations[0],{status:"exited",terminal:""});
  draw();expect(sent("team_shell")).toHaveLength(0);
  failure="unconfirmed";click("role-dev");draw();draw();
  expect(view.error).toContain("手动");
  expect(sent("team_shell")).toHaveLength(1);
  expect(sent("terminal.show")).toHaveLength(0);
  failure="";click("role-dev");
  expect(sent("team_shell")[1]).toMatchObject({...scope,id:"m1",member:"dev",owner:"dev-route"});
  expect(sent("terminal.show")[0]).toMatchObject({pane:"p1",terminal:"t9"});
  data.conversations[0].owner="new";click("role-dev");
  expect(sent("team_shell")).toHaveLength(2);
});
test("role tab and dock pass through alphanumeric Core addresses and follow the selected role",()=>{
  team();
  data.conversations=[
    {member:"dev",owner:"d",terminal:"t1b",status:"idle"},
    {member:"qa",owner:"q",terminal:"t2w",status:"working"},
  ];
  click("role-dev");
  expect(sent("terminal.show").at(-1)).toEqual({op:"terminal.show",pane:"p1",terminal:"t1b"});
  views[0].terminal="t1b";
  expect(draw().buttons.has("cn-team-send")).toBeFalse();
  click("hide-qa");
  expect(sent("terminal.show")).toHaveLength(1);
  expect(draw().buttons.has("cn-role-qa")).toBeFalse();
  const pane=view;
  start("roles");click("open-qa");
  const opened=sent("terminal.show").at(-1);
  expect(opened).toEqual({op:"terminal.show",pane:"p1",terminal:"t2w"});
  view=pane;
  views[0].terminal=opened.terminal;
  expect(draw().buttons.has("cn-role-qa")).toBeTrue();
  click("hide-qa");
  expect(sent("terminal.show").at(-1)).toEqual({op:"terminal.show",pane:"p1"});
  expect(sent("terminal.kill")).toHaveLength(0);
  expect(sent("team_retry")).toHaveLength(0);
});
test("retry retains the failed route and operation ID after a lost reply until the next snapshot",()=>{
  team("roles");
  failure="reply lost";click("retry-qa");
  failure="";click("retry-qa");
  const attempts=sent("team_retry");
  expect(attempts).toHaveLength(2);
  expect(attempts[0]).toMatchObject({...scope,id:"m1",member:"qa",owner:"old"});
  expect(attempts[0].operation_id).toBeTruthy();
  expect(attempts[1]).toEqual(attempts[0]);
  data.conversations[1]={member:"qa",owner:"new",status:"initializing",retryable:false};
  revision++;
  expect(draw().buttons.has("cn-retry-qa")).toBeFalse();
  expect(draw().buttons.has("cn-open-qa")).toBeFalse();
  expect(sent("team_retry")).toHaveLength(2);
});
test("dock never reuses another team's form, stale route or member",()=>{
  team("roles");
  expect(draw().buttons.has("cn-retry-dev")).toBeFalse();
  click("retry-qa");expect(sent("team_retry")[0]).toMatchObject({...scope,id:"m1",owner:"old",member:"qa"});
  click("live-add");view.form.rows[0].input.id.ref.set_value("测试");click("form-save");
  expect(sent("team_add")[0]).toMatchObject({...scope,id:"m1",expected_crew:crew,member:{id:"测试"}});
  click("live-add");views[0].id="elsewhere";
  expect(draw().buttons.has("cn-retry-qa")).toBeFalse();expect(view.form).toBeNull();
  views=[];expect(draw().labels).not.toContain("@dev");
});
test("chat validates mentions, replies, deduplicates recipients and broadcasts",()=>{
  team();
  const ref=view.chat.body.ref;
  ref.set_value("@unknown");click("team-send");expect(sent("team_chat")).toHaveLength(0);
  ref.set_value("@q");ref.set_selected_range({start:2,end:2});click("mention-qa");expect(ref.value()).toBe("@qa ");
  expect(ref.selected_range()).toEqual({start:4,end:4});
  ref.set_value("@qa @qa 请核对");click("team-send");
  expect(sent("team_chat")[0]).toMatchObject({...scope,id:"m1",expected_crew:crew,recipients:["qa"]});
  click("reply-q");expect(ref.value()).toBe("@dev ");
  expect(ref.selected_range()).toEqual({start:5,end:5});
  ref.set_value("大家好");click("team-send");
  expect(sent("team_chat")[1].recipients).toEqual(["*"]);
  ref.set_value("＠dev @qa 一起检查");click("team-send");
  expect(sent("team_chat")[2].recipients).toEqual(["dev","qa"]);
});
test("unknown deliveries are never replayed by redraws or reload, manual check does not resend",()=>{
  team();
  data.feed=[{id:"a",sender:"user",recipient:"dev",state:"uncertain",kind:"message",body:"Hi",created:10}];
  for(let i=0;i<5;i++)draw();
  expect(sent("team_snapshot")).toHaveLength(1);
  start("team");click("ack-a");
  expect(sent("team_ack")[0]).toMatchObject({...scope,id:"m1",message:"a"});
  expect(sent("team_chat")).toHaveLength(0);
  expect(sent("team_retry")).toHaveLength(0);
});

test("mention popup shows four rows, scrolls, accepts the selected role and preserves multiline text",()=>{
  team();
  expect(sent("bind_keys").at(-1).bindings).toEqual(["up","down","escape"].map(key=>({
    keystroke:key,action:"herdr_mention_"+key,context:"HerdrMention > Input",
  })));
  data.team.crew={...crew,members:Array.from({length:7},(_,i)=>({
    id:"dev"+i,role:"开发者",agent:"codex",display_name:i===4?"前端":"后端",
  }))};
  const ref=view.chat.body.ref;
  const type=(s:string,at=s.length)=>{ref.set_value(s);ref.set_selected_range({start:at,end:at})};
  const submit=()=>{
    const text=ref.value(), at=ref.selected_range().end;
    type(text.slice(0,at)+"\n"+text.slice(at),at+1);
    ref.listeners.get("submit")({shift:false},cx);
  };
  ref.listeners.get("focus")({},cx);
  const key=(key:string)=>draw().actions.get("herdr_mention_"+key)!({},cx);
  const positions:number[]=[];
  view.mentionScroll.scroll_to_item=(index:number)=>positions.push(index);
  type("@");
  const list=draw().slots.get("cn-mentions")?.nodes[0] as Node;
  expect(list.calls.h).toBe(4*34-2);
  expect(list.calls.mode).toBe("always");
  expect((list.nodes[0] as Node).calls.aria_selected).toBeTrue();
  for(let i=0;i<6;i++)key("down");
  key("up");
  expect(positions.at(-1)).toBe(5);
  submit();
  expect(ref.value()).toBe("@dev5 ");
  expect(draw().slots.has("cn-mentions")).toBeFalse();
  expect(draw().actions.has("herdr_mention_down")).toBeFalse();
  type("发给＠前\n接着写",4);
  const menu=draw();
  expect(menu.buttons.has("cn-mention-dev4")).toBeTrue();
  expect(menu.buttons.has("cn-mention-dev3")).toBeFalse();
  submit();
  expect(ref.value()).toBe("发给@dev4\n接着写");
  expect(sent("team_chat")).toHaveLength(0);
  type("@d请确认",2);draw();submit();
  expect(ref.value()).toBe("@dev0 请确认");
  type("给 @DEV");
  draw();submit();
  expect(ref.value()).toBe("给 @dev0 ");
  type("@d");draw();key("escape");
  expect(draw().slots.has("cn-mentions")).toBeFalse();
  expect(sent("tab.close")).toHaveLength(0);
  type("");draw();type("@d");
  expect(draw().slots.has("cn-mentions")).toBeTrue();
});
test("bridge failures preserve input and reuse the operation key only for the same intent",()=>{
  team();
  failure="unavailable";view.chat.body.ref.set_value("hello");click("team-send");
  expect(view.chat.body.ref.value()).toBe("hello");click("team-send");
  expect(sent("team_chat")[0].operation_id).toBe(sent("team_chat")[1].operation_id);
  failure="";view.chat.body.ref.set_value("updated");click("team-send");
  expect(sent("team_chat")[1].operation_id).not.toBe(sent("team_chat")[2].operation_id);
});
test("history stays paginated and language only translates labels",()=>{
  team();data.more=true;
  click("older");prefs.locale="en";revision++;
  expect(draw().labels).toContain("请确认");
  expect(sent("team_snapshot").at(-1)).toMatchObject({...scope,id:"m1",page:1,size:50});
  expect(draw().labels).toContain("Feed");
});

test("changing template keeps a custom name and selects the initial default",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  const name=view.entry.name.ref;
  expect(name.selected_range()).toEqual({start:0,end:3});
  name.set_value("中文示例");click("change");click("empty");
  expect(name.value()).toBe("中文示例");
  expect(sent("team_create")).toHaveLength(0);
});

test("agent changes keep cleared values, explicit paths and empty prompt drafts",()=>{
  click("new-crew");
  click("member-1-agent-codex");
  const n=view.form.rows[0].input;
  n.cli.ref.set_value("");n.args.ref.set_value("");
  n.prompt.ref.set_value("");n.id.ref.set_value("");n.id.ref.set_value("前端");
  click("member-1-agent-claude");click("member-1-agent-codex");
  for (const k of ["cli","args","prompt"]) expect(n[k].ref.value()).toBe("");
  n.cli.ref.set_value("/custom/cli");
  click("member-1-agent-claude");click("member-1-agent-codex");
  expect(n.cli.ref.value()).toBe("/custom/cli");
  n.cli.ref.set_value(prefs.codex);
  view.form.input.name.ref.set_value("示例");click("form-save");
  expect(sent("save_crew")[0].crew.members[0].cli).toBeUndefined();
});

test("member IDs avoid collisions and a single directory match accepts Enter",()=>{
  data.crews=[{...crew,members:[{...crew.members[0],id:"审阅者"}]}];
  draw();view.editCrew(data.crews[0]);click("form-add");
  const f=view.form, added=f.rows[1];
  expect(added.agent).toBe("claude");
  expect(f.rows[0].agent).toBe("codex");
  expect(added.input.id.ref.value()).toBe("审阅者-2");
  expect(added.input.display_name.ref.value()).toBe("审阅者 2");
  click("member-2-advanced");click("member-2-cwd-list");
  f.aux.query.ref.set_value("demo");
  f.aux.query.ref.listeners.get("submit")({},cx);
  expect(added.input.cwd.ref.value()).toBe("/tmp/demo");
  expect(draw().slots.size).toBe(0);
});

test("role drafts return only to their own dock and a moved pane cannot send",()=>{
  team("roles");click("live-add");
  view.form.rows[0].input.id.ref.set_value("补充角色");
  views[0].id="m2";draw();expect(view.form).toBeNull();
  views[0].id="m1";draw();expect(view.form.rows[0].input.id.ref.value()).toBe("补充角色");
  team();draw();view.chat.body.ref.set_value("保留原文");
  views[0].project="/different";
  expect(draw().buttons.has("cn-team-send")).toBeFalse();
  expect(sent("team_chat")).toHaveLength(0);
  views[0].project=scope.project;draw();expect(view.chat.body.ref.value()).toBe("保留原文");
});

test("activity Enter sends once, Shift+Enter keeps the newline and IME edits do not submit",()=>{
  team();
  expect(draw().labels).toContain("Enter 发送 · Shift+Enter 换行");
  prefs.locale="en";
  expect(draw().labels).toContain("Enter to send · Shift+Enter for a new line");
  const ref=view.chat.body.ref, submit=ref.listeners.get("submit");
  // Candidate confirmation can commit text without a native submit event.
  ref.set_value("@dev 第一行");
  view.render().calls.on_key_down({key:"enter"},cx);
  expect(sent("team_chat")).toHaveLength(0);
  ref.set_value("@dev 第一行\n");
  ref.set_selected_range({start:ref.value().length,end:ref.value().length});
  submit({secondary:false,shift:true},cx);
  expect(sent("team_chat")).toHaveLength(0);
  expect(ref.value()).toBe("@dev 第一行\n");
  ref.set_value("@dev 第一行\n第二行\n");
  ref.set_selected_range({start:ref.value().length,end:ref.value().length});
  submit({secondary:false,shift:false},cx);
  expect(sent("team_chat")).toHaveLength(1);
  expect(sent("team_chat")[0]).toMatchObject({recipients:["dev"],body:"@dev 第一行\n第二行"});
  expect(ref.value()).toBe("");
  views[0].active=false;draw();ref.set_value("不要发送\n");submit({secondary:false,shift:false},cx);
  expect(sent("team_chat")).toHaveLength(1);
});

test("Enter in a draft removes only the inserted break and preserves the caret on failure",()=>{
  team();draw();
  const ref=view.chat.body.ref, submit=ref.listeners.get("submit");
  const before="第一行\n中文🙂", after="正文";
  const pos=before.length+1;
  ref.set_value(before+"\n"+after);
  ref.set_selected_range({start:pos,end:pos});
  failure="offline";submit({secondary:false,shift:false},cx);
  expect(ref.value()).toBe(before+after);
  expect(ref.selected_range()).toEqual({start:pos-1,end:pos-1});
  expect(sent("team_chat")[0]).toMatchObject({body:before+after,recipients:["*"]});
  failure="";
  ref.set_value(before+"\n"+after);
  ref.set_selected_range({start:pos,end:pos});
  submit({secondary:true,shift:false},cx);
  expect(sent("team_chat")[1]).toEqual(sent("team_chat")[0]);
  expect(ref.value()).toBe("");
});

test("a written Codex draft waits for the matching role without a premature acknowledgement",()=>{
  team();
  data.conversations[0]={member:"dev",terminal:"t7",status:"waiting_permission",owner:"r1"};
  data.feed=[{id:"a",sender:"user",recipient:"dev",owner:"r1",state:"written",kind:"message",group:"g",body:"Hi",created:10,error:"not yet"}];
  let drawn=draw();
  expect(drawn.labels).toContain("等待授权");
  expect(drawn.labels).toContain("0/1");
  expect(drawn.labels).not.toContain("已投递");
  expect(drawn.labels.join("")).not.toContain("not yet");
  expect(drawn.buttons.has("cn-ack-a")).toBeFalse();
  data.conversations[0].owner="r2";revision++;
  expect(draw().labels).toContain("已写入终端");
  data.feed[0].state="processed";data.feed[0].error="";revision++;
  drawn=draw();
  expect(drawn.labels).toContain("已投递");
  expect(drawn.labels).toContain("1/1");
});

test("uncertain delivery opens only the original role without a resend or acknowledgement",()=>{
  team();
  data.feed=[{id:"a",sender:"user",recipient:"dev",owner:"dev-route",state:"uncertain",kind:"message",body:"Hi",created:10}];
  const locate=draw().buttons.get("cn-locate-a")!;
  locate({},cx);
  expect(sent("terminal.show")).toEqual([{op:"terminal.show",pane:"p1",terminal:"t7"}]);
  data.conversations[0].owner="other";revision++;
  expect(draw().buttons.has("cn-locate-a")).toBeFalse();
  locate({},cx);
  expect(sent("terminal.show")).toHaveLength(1);
  expect(sent("team_ack")).toHaveLength(0);
  expect(sent("team_chat")).toHaveLength(0);
});

test("one broadcast row retains every uncertain receipt and never merges identical independent sends",()=>{
  team();
  const copy={kind:"message",recipient:"dev",state:"processed",sender:"user",created:1,group:"group1",broadcast:true,body:"同样内容"};
  data.feed=[{...copy,id:"d",group:"group2"},{...copy,id:"c",recipient:"qa",state:"uncertain"},{...copy,id:"b"},{...copy,id:"a",group:null,broadcast:false}];
  const drawn=draw();
  expect(drawn.labels.filter(s=>s===copy.body)).toHaveLength(3);
  expect(drawn.labels).toContain("1/2");
  click("ack-c");expect(sent("team_ack")[0].message).toBe("c");
  expect(sent("team_chat")).toHaveLength(0);
});

test("follow the same message as its late receipt or live prompt changes the height",()=>{
  team();
  data.feed=[{...data.feed[0],kind:"message",state:"written",sender:"user",recipient:"dev"}];
  draw();
  const positions:number[]=[];
  view.scroll.scroll_to_item=(n:number)=>positions.push(n);
  data.feed[0].state="uncertain";revision++;draw();
  expect(positions).toEqual([1]);
  data.feed[0].state="processed";revision++;draw();
  data.conversations[0].status="waiting_permission";revision++;draw();
  expect(positions).toEqual([1,1,1]);
  view.scroll.content_size=()=>({height:1150});
  data.conversations[0].status="idle";revision++;draw();
  expect(positions).toEqual([1,1,1]);
});
test("incoming messages follow the bottom but never pull the reader out of history",()=>{
  team();draw();
  view.scroll.content_size=()=>({height:1100});
  data.feed.unshift({...data.feed[0],id:"q2"});revision++;
  expect(draw().buttons.has("cn-latest")).toBeTrue();
  click("latest");expect(draw().buttons.has("cn-latest")).toBeFalse();
  view.scroll.offset=()=>({y:598});
  data.feed.unshift({...data.feed[0],id:"q3"});revision++;
  expect(draw().buttons.has("cn-latest")).toBeFalse();
});

test("chat cards place the sender, bubble and receipts on the correct side at both widths",()=>{
  team();
  const message={kind:"message",id:"in",sender:"dev",recipient:"user",state:"processed",body:"已收到",created:1234};
  const answer={...message,id:"out",kind:"answer",sender:"user",recipient:"dev",body:"选择第一项\n并保留第二行"};
  data.feed=[{...message,id:"event",sender:"system",kind:"event",body:"成员已加入"},message,answer];
  for(const width of [810,320]){
    draw().sizes.get("cn-root")!({width},cx);
    const [outgoing,incoming,event]=view.feed(view.t).nodes;
    expect(outgoing.calls).toHaveProperty("justify_end");
    expect(incoming.calls).not.toHaveProperty("justify_end");
    expect(event.calls).toHaveProperty("justify_center");
    const [out,me]=outgoing.nodes, [agent,reply]=incoming.nodes;
    expect(me.calls.size).toBe(30);
    expect(agent.calls.size).toBe(30);
    expect(out.calls).toHaveProperty("items_end");
    expect(reply.calls).toHaveProperty("items_start");
    expect(out.nodes[0].calls).toHaveProperty("justify_end");
    const mine=out.nodes[1], theirs=reply.nodes[1];
    expect(mine.calls.bg).not.toBe(theirs.calls.bg);
    expect(mine.calls).toHaveProperty("rounded_tr");
    expect(theirs.calls).toHaveProperty("rounded_tl");
    expect(mine.calls).toHaveProperty("whitespace_normal");
    expect(mine.nodes).toEqual([answer.body]);
    expect(theirs.nodes).toEqual([message.body]);
  }
  click("reply-in");
  expect(view.chat.body.ref.value()).toBe("@dev ");
});

test("live prompts remain left-aligned standalone cards without duplicate feed questions",()=>{
  team();
  const base={member:"dev",owner:"dev-route"};
  data.interactions=[
    {...base,id:"q",kind:"question",questions:[{question:"请确认",options:["甲","乙"]}]},
    {...base,id:"approval",kind:"approval",live:true,tool:"Shell",detail:"echo demo",cwd:"/tmp",expires:1234},
  ];
  for (const width of [320,810]){
    draw().sizes.get("cn-root")!({width},cx);
    const ui=draw();
    expect(ui.labels.filter(s=>s==="请确认")).toHaveLength(1);
    expect(ui.buttons.has("cn-allow-approval")).toBeTrue();
    expect(ui.buttons.has("cn-answer-q")).toBeTrue();
    const cards=view.feed(view.t).nodes.at(-1);
    expect(cards.calls).toHaveProperty("self_start");
    expect(cards.nodes).toHaveLength(2);
    expect(cards.nodes[0].calls.bg).toBeTruthy();
    expect(cards.nodes[1].calls.bg).toBeTruthy();
  }
  expect(sent("team_respond")).toHaveLength(0);
  expect(sent("team_answer")).toHaveLength(0);
});

test("recipient picker keeps a multiline draft, supports repeated choices and Escape closes only the picker",()=>{
  team();
  const ref=view.chat.body.ref, draft="😀第一行\n第二行";
  ref.set_value(draft);
  ref.set_selected_range({start:2,end:4});
  expect(draw().labels).toContain("全体成员");
  click("recipients");
  click("recipient-member-dev");click("recipient-member-qa");
  expect(draw().labels).toContain("部分成员");
  expect(ref.value()).toBe("@dev @qa "+draft);
  expect(ref.selected_range()).toEqual({start:11,end:13});
  expect(draw().slots.has("cn-recipient-popup")).toBeTrue();
  view.render().calls.on_key_down({key:"escape"},cx);
  expect(draw().slots.has("cn-recipient-popup")).toBeFalse();
  expect(sent("tab.close")).toHaveLength(0);
  expect(sent("team_chat")).toHaveLength(0);
  click("team-send");
  expect(sent("team_chat")[0]).toMatchObject({recipients:["dev","qa"],body:"@dev @qa "+draft});
  expect(draw().labels).toContain("全体成员");
});

test("picker reads typed addresses, scrolls after four rows and cannot silently broaden the audience",()=>{
  team();
  data.team.crew={...crew,members:Array.from({length:6},(_,i)=>({...crew.members[0],id:"dev"+i,display_name:"开发"+i}))};
  const ref=view.chat.body.ref;
  ref.set_value("＠dev0 @dev3 @dev0 消息");
  expect(draw().labels).toContain("部分成员");
  click("recipients");
  const options=()=>draw().slots.get("cn-recipient-popup")!.nodes[1] as Node;
  expect(options().calls).toMatchObject({h:4*36-2,mode:"always"});
  const selected=()=>options().nodes.filter((n:any)=>n.calls.aria_selected).map((n:any)=>n.calls.id);
  expect(selected()).toEqual(["cn-recipient-member-dev0","cn-recipient-member-dev3"]);
  const [on,off]=options().nodes as Node[];
  expect(on.calls.bg).toBe(colors.selected);
  expect(off.calls.bg).toBe("#00000000");
  expect(on.nodes).toHaveLength(off.nodes.length+1);
  expect((on.nodes.at(-1) as Node).calls).toMatchObject({size:16,text_color:colors.accent});
  click("recipient-member-dev1");
  expect(draw().labels).toContain("部分成员");
  ref.set_value("＠dev0 @dev0 消息");
  expect(selected()).toEqual(["cn-recipient-member-dev0"]);
  click("recipients");
  expect(draw().labels).toContain("@dev0");
  click("recipients");
  click("recipient-member-dev0");
  expect(ref.value()).toBe("消息");
  expect(draw().labels).toContain("选择成员");
  click("recipients");click("team-send");
  expect(sent("team_chat")).toHaveLength(0);
  click("recipients");click("recipient-member-dev5");click("recipient-all");
  expect(ref.value()).toBe("消息");
  click("team-send");
  expect(sent("team_chat")[0]).toMatchObject({body:"消息",recipients:["*"]});
});

test("recipient resize follows a window drag, respects the pane, and retains preferences across small teams",()=>{
  team();
  const members=Array.from({length:8},(_,i)=>({...crew.members[0],id:"dev"+i}));
  data.team.crew={...crew,members};
  const width=(width:number)=>draw().sizes.get("cn-composer")!({width},cx);
  const popup=()=>draw().slots.get("cn-recipient-popup")!;
  const list=()=> (popup().nodes[1] as Node).calls;
  const grip=()=> ((popup().nodes[0] as Node).nodes[1] as Node).calls;
  const drag=(dx:number,dy:number)=>{
    grip().on_mouse_down.left({position:{x:100,y:200}},cx);
    grip().on_window_mouse_move({position:{x:100+dx,y:200+dy},pressed_button:"left"},cx);
    grip().on_window_mouse_up.left({},cx);
  };
  width(600);
  click("recipients");
  expect(grip()).toMatchObject({role:"splitter",tab_index:0,tooltip:expect.any(String),accessibility_label:expect.any(String)});
  expect(popup().calls.w).toBe(168);
  draw().sizes.get("cn-recipient-measure-0")!({width:180},cx);
  expect(popup().calls.w).toBe(280);
  draw().sizes.get("cn-recipient-measure-0")!({width:540},cx);
  expect(popup().calls.w).toBe(360);
  drag(60,-36);
  expect(popup().calls.w).toBe(420);
  expect(list()).toMatchObject({h:5*36-2,mode:"always"});
  grip().on_key_down({key:"up"},cx);
  grip().on_key_down({key:"left"},cx);
  expect(list().h).toBe(6*36-2);
  expect(popup().calls.w).toBe(396);
  expect(JSON.parse(localStorage.getItem("recipient-picker-size")!)).toEqual({width:396,height:214});
  team();width(205);click("recipients");
  expect(popup().calls.w).toBeLessThanOrEqual(205);
  expect(list().h).toBe(2*36-2);
  expect(list().mode).toBeUndefined();
  grip().on_key_down({key:"left"},cx);
  data.team.crew={...crew,members};
  revision++;
  width(600);
  expect(popup().calls.w).toBe(396);
  expect(list().h).toBe(6*36-2);
  view.scroll.viewport_size=()=>({height:100});
  drag(1000,-1000);
  expect(popup().calls.w).toBeLessThanOrEqual(600);
  expect(list().h).toBe(100);
  drag(-1000,1000);
  expect(list()).toMatchObject({h:34,mode:"always"});
  expect(popup().calls.w).toBe(190);
  expect(sent("team_chat")).toHaveLength(0);
});

test("unknown addresses survive a reset, and choosing recipients alone never sends",()=>{
  team();
  const ref=view.chat.body.ref;
  click("recipients");click("recipient-member-dev");click("recipients");click("team-send");
  expect(sent("team_chat")).toHaveLength(0);
  ref.set_value("@dev @missing 手写正文");
  click("recipients");click("recipient-all");
  expect(ref.value()).toBe("@missing 手写正文");
  click("team-send");
  expect(sent("team_chat")).toHaveLength(0);
  ref.set_value("正文 @q");ref.set_selected_range({start:5,end:5});
  expect(draw().slots.has("cn-mentions")).toBeTrue();
  click("recipients");
  expect(draw().slots.has("cn-mentions")).toBeFalse();
  click("recipients");click("mention-qa");
  expect(ref.value()).toBe("正文 @qa ");
});

function findControl(node:Node|string,id:string):any {
  if (typeof node==="string") return;
  if (node.calls.id===id) return node.calls;
  for (const child of node.nodes) {
    const found=findControl(child,id);
    if (found) return found;
  }
}

// The workspace popup and the inline session list use the same action
// names. Dispatch to the popup that owns the focused search input.
function keyInSearch(key:string) {
  const action="herdr_search_"+key;
  function findAction(node:Node|string):Function|undefined {
    if (typeof node==="string") return;
    return node.calls.actions?.[action] || node.nodes.map(findAction).find(Boolean);
  }
  const popup=draw().slots.get("cn-popup-"+view.search.id)!;
  findAction(popup)!({},cx);
}
const acceptSearch=(shift=false)=>view.filter.ref.listeners.get("submit")({shift},cx);
const destination={id:"s2",name:"测试工作区",active:false,folder:"/tmp/bravo/demo",tabs:[]};
const namedSource={id:"99b7271d-e8e7-49f7-b9b1-7c10652d6ab6",name:"同名会话",updated:1700000000};

test("both session refresh icons are labelled and reload an empty list in both languages",()=>{
  for (const [locale,tip] of [["zh-CN","刷新会话列表和占用状态"],["en","Refresh sessions and check availability"]]) {
    prefs.locale=locale;
    for (const picker of ["source-0","batch"]) {
      data.sources=[];
      if (picker==="source-0") {
        team("roles");click("live-add");click(picker);
        expect(bindingNode("board")).toBeUndefined();
      } else {
        data.crews=[crew];start("create");click("choose-crew1");
      }
      const button=find(view.render(),"cn-"+picker+"-refresh");
      expect(button.calls).toMatchObject({role:"button",tab_index:0,tooltip:tip,accessibility_label:tip});
      expect(button.nodes).toHaveLength(1);
      expect(button.nodes[0].calls.svg).toBe("frame/settings/refresh.svg");
      data.sources=[namedSource];click(picker+"-refresh");
      expect(draw().labels).toContain(namedSource.name);
      expect((view.form || view).sourceChoices?.size ?? 0).toBe(0);
    }
  }
});

test("the session title resumes in one click, busy titles are inert, refresh invalidates the old row",()=>{
  data.sources=[{...namedSource,currentWorkspace:true}];
  team("roles");click("live-add");
  draw().sizes.get("cn-trigger-source-0")!({width:342},cx);
  click("source-0");
  const pop=draw().slots.get("cn-popup-source-0")!;
  expect(pop.calls.w).toEqual(342);
  const content=(node:Node|string):string=>typeof node==="string"?node:node.nodes.map(content).join("");
  const title=(node:Node):string=>node.calls.id==="cn-source-0-resume-0"?content(node):
    node.nodes.map(n=>typeof n==="string"?"":title(n)).join("");
  expect(title(pop)).toContain(namedSource.name);
  expect(draw().labels).toContain("本工作区");
  view.filter.ref.set_value("同名");
  const stale=draw().buttons.get("cn-source-0-resume-0")!;
  data.sources=[{...namedSource,busy:true,busyReason:"native"}];
  click("source-0-refresh");stale({},cx);
  expect(view.form.menu).toBe("source-0");
  expect(view.filter.ref.value()).toBe("同名");
  expect(draw().buttons.has("cn-source-0-resume-0")).toBeFalse();
  expect(draw().labels).toContain("占用中");
  data.sources=[namedSource];click("source-0-refresh");click("source-0-resume-0");
  expect(view.form.menu).toBeNull();
  expect(view.form.sourceChoices.get(0)).toMatchObject({mode:"resume",id:namedSource.id});
  click("source-0");click("source-0-new");click("form-save");
  expect(sent("team_add")[0]).not.toHaveProperty("sources");
});

const otherSource={...namedSource,id:"a6ed6112-4113-425f-9549-36a000879cf4"};
const busySource={...namedSource,id:"afea5164-88cf-4a2a-826d-58245efcb278",busy:true,busyReason:"native"};
const claudePair={...crew,members:crew.members.map(m=>({...m,agent:"claude"}))};
function openBindings(template=claudePair){
  data.crews=[template];data.sources=[namedSource,otherSource,busySource];
  start("create");view.render().calls.on_size_change({width:920},cx);
  click("choose-crew1");
}
const bindingNode=(key:string)=>findControl(view.render(cx),"cn-batch-"+key);
// Rerender between pointer events. The native host discards the previous
// element tree once a drag changes its hover state.
function dragBinding(action:string,role:number){
  const start={x:15,y:12},position={x:320,y:35};
  bindingNode(action).on_mouse_down.left({position:start,button:"left"},cx);
  const move={position,pressed_button:"left",bounds:{x:290,y:20,width:200,height:36}};
  bindingNode("board").on_window_mouse_move?.(move,cx);
  bindingNode("target-"+role).on_mouse_move(move,cx);
  const release=bindingNode("board").on_window_mouse_up.left;
  return (end=position)=>release({position:end,button:"left"},cx);
}

test("choosing even a single-agent template opens both agent filters without a legacy dropdown",()=>{
  openBindings();
  expect(bindingNode("board")).toBeDefined();
  expect(bindingNode("agent-claude").aria_selected).toBeTrue();
  expect(bindingNode("agent-codex").aria_selected).toBeFalse();
  expect(draw().buttons.has("cn-source-batch")).toBeFalse();
  for (let i=0;i<claudePair.members.length;i++) {
    expect(draw().buttons.has("cn-source-"+i)).toBeFalse();
    expect(bindingNode("role-agent-"+i)).toBeDefined();
  }
  click("batch-agent-codex");
  expect(sent("team_sources").at(-1)).toMatchObject({...scope,member:{agent:"codex"}});
  expect(view.choice.members).toEqual(claudePair.members);
  click("create");
  expect(sent("team_create")[0].template).toEqual(claudePair);
  expect(Object.keys(sent("team_create")[0].agent_overrides ?? {})).toHaveLength(0);
});

test("click and drag switch only the receiving roles and send overrides separately from the original template",()=>{
  const template={...crew,members:crew.members.map(m=>({...m,cli:"/bin/"+m.agent,
    args:m.agent==="claude"?["--model","opus"]:["--profile","work"]}))};
  openBindings(template);
  const saved=view.data.crews[0];
  expect(view.choice).not.toBe(saved);
  expect(view.choice.members[0]).not.toBe(saved.members[0]);
  click("batch-resume-0");click("batch-target-1");
  expect(view.choice.members[1].agent).toBe("codex");
  expect(view.sourceChoices.get(1)).toMatchObject({agent:"codex",id:namedSource.id,mode:"resume"});
  expect(view.choice.members[0]).toEqual(template.members[0]);
  click("batch-agent-claude");
  dragBinding("fork-2",0)();
  expect(view.choice.members[0].agent).toBe("claude");
  expect(view.sourceChoices.get(0)).toMatchObject({agent:"claude",id:busySource.id,mode:"fork"});
  for (const member of view.choice.members) {
    expect(member.cli || "").toBe("");
    expect(member.args ?? []).toEqual([]);
  }
  expect(saved).toEqual(template);
  click("permission");click("permission-full");click("create");
  expect(sent("team_create")).toHaveLength(0);
  click("full-confirm");
  const req=sent("team_create")[0];
  expect(req.confirm_full).toBeTrue();
  expect(req.template).toEqual(template);
  expect(req.agent_overrides).toEqual({dev:"claude",qa:"codex"});
  expect(req.sources).toEqual({dev:{id:busySource.id,mode:"fork"},qa:{id:namedSource.id,mode:"resume"}});
  expect(sent("save_crew")).toHaveLength(0);
});

test("manually switching one role follows its CLI, clears just that binding and can be undone",()=>{
  openBindings();
  dragBinding("resume-0",0)();
  dragBinding("resume-1",1)();
  click("batch-role-agent-0");
  expect(bindingNode("agent-codex").aria_selected).toBeTrue();
  expect(view.choice.members.map((m:any)=>m.agent)).toEqual(["codex","claude"]);
  expect(view.sourceChoices.has(0)).toBeFalse();
  expect(view.sourceChoices.get(1)).toMatchObject({id:otherSource.id,agent:"claude"});
  click("batch-undo");
  expect(view.choice.members).toEqual(claudePair.members);
  expect(view.sourceChoices.get(0)).toMatchObject({id:namedSource.id,agent:"claude"});
  click("batch-role-agent-1");
  click("create");
  const req=sent("team_create")[0];
  expect(req.template).toEqual(claudePair);
  expect(req.agent_overrides).toEqual({qa:"codex"});
  expect(req.sources).toEqual({dev:{id:namedSource.id,mode:"resume"}});
});

test("undoing a cross-agent drop restores the original agent, launch options and binding together",()=>{
  openBindings();
  click("launch-options");
  argumentEdit("edit-dev","--model opus");
  dragBinding("resume-0",0)();
  click("batch-agent-codex");
  dragBinding("resume-1",0)();
  expect(view.choice.members[0].agent).toBe("codex");
  expect(view.sourceChoices.get(0)).toMatchObject({id:otherSource.id,agent:"codex"});
  expect(view.launchDraft.changes.has("dev")).toBeFalse();
  click("batch-undo");click("create");
  const req=sent("team_create")[0];
  expect(req.template).toEqual(claudePair);
  expect(req.sources).toEqual({dev:{id:namedSource.id,mode:"resume"}});
  expect(req.launch_args).toEqual([{member:"dev",args:["--model","opus"]}]);
  expect(Object.keys(req.agent_overrides ?? {})).toHaveLength(0);
});

test("switching agents cannot discard an unapplied launch edit",()=>{
  openBindings();
  click("launch-options");click("launch-edit-dev");
  const input=view.launchDraft.edit.input.args.ref;
  input.set_value("--model opus");
  click("batch-role-agent-0");
  expect(view.choice.members[0].agent).toBe("claude");
  expect(view.error).toContain("应用或取消");
  click("batch-agent-codex");dragBinding("resume-0",0)();
  expect(view.choice.members[0].agent).toBe("claude");
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  expect(input.value()).toBe("--model opus");
  click("launch-apply");
  dragBinding("resume-0",0)();click("create");
  const req=sent("team_create")[0];
  expect(req.agent_overrides).toEqual({dev:"codex"});
  expect(req.sources).toEqual({dev:{mode:"resume",id:namedSource.id}});
  expect(req).not.toHaveProperty("launch_args");
});

test("agent changes restore CLI-specific launch edits only when switching back",()=>{
  openBindings();
  click("launch-options");
  argumentEdit("edit-dev","--settings ~/first.json");
  click("batch-role-agent-0");
  argumentEdit("edit-dev","--profile second");
  click("batch-role-agent-0");
  click("create");
  const req=sent("team_create")[0];
  expect(req.template).toEqual(claudePair);
  expect(req.launch_args).toEqual([{member:"dev",args:["--settings","~/first.json"]}]);
  expect(Object.keys(req.agent_overrides ?? {})).toHaveLength(0);
});

test("batch details show long titles while previews re-check the original retained terminal",()=>{
  data.crews=[claudePair];
  const name="长标题".repeat(80)+"末尾";
  data.sources=[{...busySource,name,busyReason:"terminal",retained:"old-team-key"}];
  start("create");click("choose-crew1");
  click("batch-detail-0");
  expect(draw().labels).toContain(name);
  expect(draw().labels).toContain(busySource.id);
  click("session-details-close");
  expect(bindingNode("resume-0")).toBeUndefined();
  const stale=draw().buttons.get("cn-batch-peek-0")!;
  click("batch-peek-0");
  expect(sent("team_sources").at(-1)).toMatchObject({...scope,origin:"p1",member:{agent:"claude"},
    peek:{id:busySource.id,key:"old-team-key"}});
  expect(sent("terminal.peek")).toEqual([{op:"terminal.peek",terminal:"t8"}]);
  data.sources=[namedSource];click("batch-refresh");stale({},cx);
  expect(sent("terminal.peek")).toHaveLength(1);
  expect(sent("terminal.kill")).toHaveLength(0);
});

test("dragging sessions stages the chosen UUID, permits explicit forks and commits only on create",()=>{
  openBindings();
  expect(sent("team_sources")).toHaveLength(1);
  expect(sent("team_sources")[0]).toMatchObject({...scope,origin:"p1",member:{agent:"claude"}});
  expect(draw().buttons.has("cn-batch-resume-2")).toBeFalse();
  const stale=draw().buttons.get("cn-batch-resume-1")!;
  dragBinding("resume-1",0)();
  expect(view.sourceChoices.get(0)).toMatchObject({id:otherSource.id,mode:"resume"});
  expect(draw().buttons.has("cn-batch-resume-1")).toBeFalse();
  stale({},cx);
  draw().buttons.get("cn-batch-target-1")?.({},cx);
  expect(view.sourceChoices.has(1)).toBeFalse();
  click("batch-fork-1");click("batch-target-1");
  expect(view.sourceChoices.get(1)).toMatchObject({id:otherSource.id,mode:"fork"});
  dragBinding("fork-2",1)();
  expect(view.sourceChoices.get(1)).toMatchObject({id:busySource.id,mode:"fork"});
  expect(sent("team_create")).toHaveLength(0);
  expect(sent("team_sources")).toHaveLength(1);
  click("create");
  expect(sent("team_create")).toHaveLength(1);
  expect(sent("team_create")[0]).toMatchObject({template:claudePair,sources:{
    dev:{id:otherSource.id,mode:"resume"},qa:{id:busySource.id,mode:"fork"}}});
  expect(sent("team_create")[0].template).not.toHaveProperty("sources");
});

test("batch replacement, undo and clearing update reservations for all roles",()=>{
  openBindings();
  click("batch-resume-0");click("batch-target-0");
  click("batch-resume-1");click("batch-target-0");
  expect(view.sourceChoices.get(0).id).toBe(otherSource.id);
  expect(draw().buttons.has("cn-batch-resume-0")).toBeTrue();
  click("batch-undo");
  expect(view.sourceChoices.get(0).id).toBe(namedSource.id);
  expect(draw().buttons.has("cn-batch-resume-0")).toBeFalse();
  click("batch-resume-1");click("batch-target-1");
  expect(draw().buttons.has("cn-batch-resume-1")).toBeFalse();
  click("batch-clear-0");
  expect(draw().buttons.has("cn-batch-resume-0")).toBeTrue();
  click("batch-undo");
  expect(view.sourceChoices.get(0).id).toBe(namedSource.id);
  click("batch-clear-0");click("create");
  expect(sent("team_create")[0].sources).toEqual({qa:{id:otherSource.id,mode:"resume"}});
});

test("a missed drop or a stale release after a refresh cannot bind the former row",()=>{
  openBindings();
  dragBinding("resume-0",0)({x:600,y:35});
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  const cancelled=dragBinding("resume-1",1);
  view.back();cancelled();
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  const release=dragBinding("resume-0",0);
  data.sources=[otherSource];click("batch-refresh");release();
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  dragBinding("resume-0",0)();
  expect(view.sourceChoices.get(0).id).toBe(otherSource.id);
});

test("moving the role list under a held pointer or changing templates cancels a drop",()=>{
  openBindings();
  const release=dragBinding("resume-0",0);
  view.batch.roles.offset=()=>({y:65});
  release();
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  const old=dragBinding("resume-1",1);
  click("change");click("choose-crew1");
  old();
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  expect(sent("team_create")).toHaveLength(0);
});

test("batch paging keeps the original IDs and remote search discards superseded results",()=>{
  openBindings();
  data.sources=Array.from({length:256},(_,i)=>({...namedSource,id:"00000000-0000-4000-8000-"+String(i).padStart(12,"0")}));
  data.truncated=true;click("batch-refresh");
  expect(bindingNode("resume-24")).toBeUndefined();
  click("batch-next");dragBinding("resume-24",0)();
  expect(view.sourceChoices.get(0).id).toBe(data.sources[24].id);
  const later:Function[]=[], schedule=cx.timer.after;
  try {
    (cx.timer as any).after=(_:number,fn:Function)=>later.push(fn);
    view.batch.filter.ref.set_value("Discard");
    view.batch.filter.ref.set_value(otherSource.id);
    data.truncated=false;data.sources=[otherSource];
    for (const read of later) read(cx);
  } finally {cx.timer.after=schedule;}
  expect(sent("team_sources").filter(r=>r.query).map(r=>r.query)).toEqual([otherSource.id]);
  dragBinding("resume-0",1)();
  expect(view.sourceChoices.get(1).id).toBe(otherSource.id);
});

test("undoing a batch binding never revives full-access approval for a previous draft",()=>{
  openBindings();
  click("permission");click("permission-full");click("create");
  const confirm=draw().buttons.get("cn-full-confirm")!;
  dragBinding("resume-0",0)();
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  click("batch-undo");confirm({},cx);
  expect(sent("team_create")).toHaveLength(0);
  click("create");
  const previousAgent=draw().buttons.get("cn-full-confirm")!;
  click("batch-role-agent-1");
  expect(draw().buttons.has("cn-full-confirm")).toBeFalse();
  previousAgent({},cx);
  expect(sent("team_create")).toHaveLength(0);
  click("create");click("full-confirm");
  expect(sent("team_create")[0]).toMatchObject({template:claudePair,confirm_full:true,agent_overrides:{qa:"codex"}});
});

test("narrow batch search supports keyboard selection, explicit fork and Escape without submitting",()=>{
  openBindings();
  view.render().calls.on_size_change({width:310},cx);
  const input=view.batch.filter.ref;
  const select=(id:string,shift=false)=>{
    input.set_value(id);draw();
    input.listeners.get("submit")({shift},cx);
  };
  select(otherSource.id);view.back();
  expect(view.batch).toBeTruthy();
  draw().buttons.get("cn-batch-target-0")?.({},cx);
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  select(otherSource.id);click("batch-target-0");
  expect(view.sourceChoices.get(0)).toMatchObject({id:otherSource.id,mode:"resume"});
  select(busySource.id,true);click("batch-target-1");
  expect(view.sourceChoices.get(1)).toMatchObject({id:busySource.id,mode:"fork"});
  view.back();
  expect(bindingNode("board")).toBeDefined();
  expect(view.sourceChoices.size).toBe(2);
  expect(view.choice.id).toBe(crew.id);
  expect(sent("team_create")).toHaveLength(0);
});

test("switching agents never carries the pending selection to another CLI",()=>{
  openBindings(crew);
  expect(sent("team_sources").at(-1)).toMatchObject({member:{agent:"codex"}});
  click("batch-resume-0");
  data.sources=[otherSource];click("batch-agent-claude");
  expect(sent("team_sources").at(-1)).toMatchObject({member:{agent:"claude"}});
  draw().buttons.get("cn-batch-target-1")?.({},cx);
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  click("batch-resume-0");click("batch-target-1");
  data.sources=[namedSource];click("batch-agent-codex");
  click("batch-resume-0");click("batch-target-0");click("create");
  expect(sent("team_create")[0].sources).toEqual({
    dev:{id:namedSource.id,mode:"resume"},qa:{id:otherSource.id,mode:"resume"}});
});

test("workspace changes invalidate batch gestures, undo and pending native queries",()=>{
  workspaces.push(destination);
  openBindings();
  click("batch-resume-0");click("batch-target-0");
  const undo=draw().buttons.get("cn-batch-undo")!;
  const release=dragBinding("resume-1",1);
  data.slow=true;
  const pending:Function[]=[];
  draw().buttons.get("cn-batch-refresh")!({},{...cx,timer:{after:(_:number,f:Function)=>pending.push(f)}});
  expect(pending.length).toBeGreaterThan(0);
  data.slow=false;data.sources=[];
  click("workspace");click("workspace-1");
  release();undo({},cx);
  for(const read of pending)read(cx);
  expect(view.scope).toEqual({space:"s2",project:destination.folder});
  expect(bindingNode("board")).toBeDefined();
  expect(bindingNode("resume-0")).toBeUndefined();
  expect(bindingNode("undo")).toBeUndefined();
  expect(sent("team_sources").at(-1)).toMatchObject({...view.scope,member:{agent:"claude"}});
  expect(view.sourceChoices?.size ?? 0).toBe(0);
  expect(sent("team_sources").some(r=>r.ticket==="lookup")).toBeFalse();
  click("create");
  expect(sent("team_create")[0]).toMatchObject({space:"s2",project:destination.folder});
  expect(sent("team_create")[0]).not.toHaveProperty("sources");
});

test("a fresh entry into a folderless workspace clears a previous one-off folder and its session",async()=>{
  workspaces[0].folder="";
  data.crews=[crew];data.sources=[namedSource];
  start("create");views[0].project=options.project="";
  click("choose-crew1");
  expect(sent("team_sources")).toHaveLength(0);
  data.pickedFolder="/tmp/one-off";
  let picked:Promise<void>;
  draw().buttons.get("cn-folder")!({},{...cx,spawn:(f:Function)=>picked=f(cx)});
  await picked!;
  expect(draw().labels).toContain(data.pickedFolder);
  click("batch-resume-0");click("batch-target-0");
  expect(view.sourceChoices.get(0).id).toBe(namedSource.id);
  views[0].create_entry=1;draw();
  expect(view.scope).toEqual({space:"s1",project:""});
  expect(view.sourceChoices).toBeNull();
  click("create");expect(sent("team_create")).toHaveLength(0);
});

test("session menus open toward the available space and stay inside a narrow window",()=>{
  const host=globalThis as any, original=host.window;
  try {
    host.window={viewport_size:()=>({width:250,height:540})};
    data.sources=[namedSource];
    team("roles");click("live-add");view.render().calls.on_size_change({width:250},cx);
    for (const [y,anchor] of [[20,"top_left"],[475,"bottom_left"]]) {
      findControl(view.render(),"cn-source-0").on_mouse_up.left({bounds:{y,height:36}},cx);
      click("source-0");
      expect(findControl(view.render(),"cn-popup-source-0").anchor).toBe(anchor);
      expect(draw().slots.get("cn-popup-source-0")!.calls.w).toBeLessThanOrEqual(226);
      keyInSearch("escape");
    }
  } finally {
    if (original===undefined) delete host.window;
    else host.window=original;
  }
});

test("an automatic workspace name follows the first terminal, but the team keeps its saved root",()=>{
  workspaces[0]={...workspaces[0],name:"child",named:false,tabs:[{id:"tab1"},{id:"tab2"}]};
  data.panes=[{terminal:"other",tab:"different",cwd:"/other"},{tab:"tab1",terminal:null},
    {terminal:"first",tab:"tab2",cwd:"/tmp/demo/child"}];
  data.crews=[crew];start("create");click("choose-crew1");
  expect(draw().labels).toContain("工作区 · 小队启动目录");
  expect(draw().labels).toContain("首个终端当前目录 · /tmp/demo/child");
  expect(sent("team_sources")[0]).toMatchObject(scope);
  click("create");
  expect(sent("team_create")[0]).toMatchObject(scope);
});

test("the real inactive sidebar row opens its own create form even for duplicate names",()=>{
  workspaces.push(destination);
  const row=new WorkspaceTree(()=>{}).controls(colors,destination,true);
  findControl(row,"space-team-new-s2").on_click({},cx);
  const open=sent("tab.new")[0];
  expect(open).toMatchObject({space:"s2",props:{page:"create",space:"s2",project:destination.folder}});
  options=open.props;
  workspaces=workspaces.map(s=>({...s,active:s.id===open.space}));
  views=[{...options,active:true,pane:"p2",tab:"t2"}];
  data.crews=[{...crew,members:[{...crew.members[0],cwd:scope.project,worktree:scope.project+"/old"}]}];
  view=new Workbench();view.init({},cx);
  expect(draw().labels).toContain(destination.folder);
  click("choose-crew1");
  expect(sent("team_sources")[0]).toMatchObject({origin:"p2",space:"s2",project:destination.folder,
    member:{agent:"codex",cwd:"",worktree:""}});
  click("create");
  expect(sent("team_create")[0]).toMatchObject({origin:"p2",space:"s2",project:destination.folder,
    template:data.crews[0]});
  expect(sent("tab.new")[1].props).toMatchObject({origin:"p2",space:"s2",project:destination.folder});
});

test("a searchable local destination replaces source IDs, approval and target without moving the draft",()=>{
  data.crews=[crew]; data.sources=[namedSource];
  workspaces.push(destination,{...destination,id:"vm",machine:"remote",folder:"/remote"});
  start("create");click("choose-crew1");view.entry.name.ref.set_value("新队");
  click("batch-resume-0");click("batch-target-0");
  click("permission");click("permission-full");click("create");
  const old=draw().buttons.get("cn-full-confirm")!;
  click("workspace");
  expect(draw().labels).not.toContain("/remote");
  view.filter.ref.set_value("BRAVO");
  expect(draw().buttons.has("cn-workspace-0")).toBeFalse();
  acceptSearch();
  expect(view.scope).toEqual({space:"s2",project:destination.folder});
  expect(view.entry.name.ref.value()).toBe("新队");
  expect(view.sourceChoices).toBeNull();
  old({},cx);
  expect(sent("team_create")).toHaveLength(0);
  expect(sent("team_sources").at(-1)).toMatchObject({origin:"p1",space:"s2",project:destination.folder});
  expect(draw().labels).toContain("协作授权");
  click("permission");click("permission-full");click("create");click("full-confirm");
  const created=sent("team_create")[0];
  expect(created).toMatchObject({space:"s2",project:destination.folder,origin:"p1",confirm_full:true});
  expect(created).not.toHaveProperty("sources");
  expect(sent("tab.new")[0]).toMatchObject({space:"s2",props:{space:"s2",project:destination.folder}});
  expect(sent("tab.new")[0].props).not.toHaveProperty("origin");
  expect(view.scope).toEqual(scope);
  click("choose-crew1");click("create");
  expect(sent("team_create")[1]).toMatchObject(scope);
});

test("a removed or redirected target and an old session lookup cannot affect the new workspace",()=>{
  workspaces.push(destination);
  data.crews=[crew];data.sources=[namedSource];data.slow=true;
  start("create");
  let late:Function;
  draw().buttons.get("cn-choose-crew1")!({},{...cx,timer:{after:(_:number,f:Function)=>late=f}});
  data.slow=false;data.sources=[otherSource];
  click("workspace");keyInSearch("down");acceptSearch();
  const stale=draw().buttons;
  late!(cx);
  expect(sent("team_sources").map(r=>r.project)).toEqual([scope.project,destination.folder]);
  expect(view.scope.space).toBe("s2");
  expect(bindingNode("resume-0").tooltip).toContain(otherSource.id);
  workspaces[1]={...destination,folder:"/tmp/moved"};
  stale.get("cn-create")!({},cx);stale.get("cn-batch-refresh")!({},cx);
  expect(draw().labels).toContain("/tmp/moved");
  stale.get("cn-create")!({},cx);stale.get("cn-batch-refresh")!({},cx);
  workspaces.pop();click("create");
  expect(sent("team_sources").map(r=>r.project)).toEqual([scope.project,destination.folder,"/tmp/moved"]);
  expect(sent("team_create")).toHaveLength(0);
});

test("changing a selected workspace folder refreshes an open draft and clears old sources and approval",()=>{
  workspaces.push(destination);
  data.crews=[crew];data.sources=[namedSource];
  start("create");click("choose-crew1");view.entry.name.ref.set_value("保留草稿");
  click("workspace");click("workspace-1");click("batch-resume-0");click("batch-target-0");
  const layout=view.creationLayout;
  click("permission");
  const full=draw().buttons.get("cn-permission-full")!;
  full({},cx);click("create");
  const confirm=draw().buttons.get("cn-full-confirm")!;
  const next={space:destination.id,project:"/tmp/新目录/demo"};
  data.sources=[{...namedSource,id:"99b7271d-e8e7-49f7-b9b1-7c10652d6ab7"}];
  workspaces[1]={...destination,folder:next.project};
  const changed=draw();
  expect(changed.labels).toContain(next.project);
  expect(changed.labels).not.toContain(destination.folder);
  expect(changed.buttons.has("cn-full-confirm")).toBeFalse();
  expect(view.entry.name.ref.value()).toBe("保留草稿");
  expect(view.creationLayout).toBe(layout);
  expect(view.sourceChoices).toBeNull();
  expect(sent("templates").at(-1)).toMatchObject(next);
  full({},cx);confirm({},cx);
  expect(view.permission).toBe("collaboration");
  expect(sent("team_create")).toHaveLength(0);
  click("batch-resume-0");click("batch-target-0");click("create");
  expect(sent("team_sources").at(-1)).toMatchObject({...next,origin:"p1"});
  expect(sent("team_create")[0]).toMatchObject({...next,origin:"p1",permission:"collaboration",
    sources:{dev:{mode:"resume",id:data.sources[0].id}}});
  expect(sent("team_create")[0]).not.toHaveProperty("workspace_choice");
  expect(sent("tab.new")[0].props).toMatchObject(next);
});

test("a saved folder replaces old grants and lookup tickets without disturbing other workspaces",()=>{
  data.crews=[crew];data.sources=[namedSource];
  workspaces.push(destination);
  start("create");click("choose-crew1");click("workspace");click("workspace-1");
  data.workspace_permission={permission:"full",revision:"old-folder"};
  let late:Function;
  data.slow=true;
  draw().buttons.get("cn-batch-refresh")!({},{...cx,timer:{after:(_:number,f:Function)=>late=f}});
  expect(view.permission).toBe("full");
  const list=view.batch.list;
  workspaces.push({...destination,id:"s3",folder:"/tmp/unrelated"});
  draw();expect(view.batch.list).toBe(list);
  data.slow=false;
  workspaces[1]={...destination,folder:"/tmp/new"};
  delete data.workspace_permission;
  draw();late!(cx);
  expect(view.batch.list).not.toBe(list);
  expect(view.menu).toBeNull();
  expect(sent("team_sources").some(r=>r.ticket==="lookup")).toBeFalse();
  expect(sent("team_sources").at(-1)).toMatchObject({space:"s2",project:"/tmp/new"});
  click("create");
  expect(sent("team_create")[0]).toMatchObject({space:"s2",project:"/tmp/new",permission:"collaboration"});
  expect(sent("team_create")[0]).not.toHaveProperty("workspace_choice");
});

test("a remounted creation tab follows the new workspace directory while old team roles keep their project",()=>{
  data.crews=[crew];data.sources=[namedSource];
  start("create");click("choose-crew1");
  const oldSubmit=view.entry.name.ref.listeners.get("submit");
  workspaces[0].folder="/tmp/new-root";
  views[0]={...views[0],project:workspaces[0].folder};
  oldSubmit({},cx);
  expect(sent("team_create")).toHaveLength(0);
  options={...options,project:workspaces[0].folder};
  view=new Workbench();view.init({},cx);
  expect(draw().labels).toContain(workspaces[0].folder);
  click("choose-crew1");click("batch-resume-0");click("batch-target-0");click("create");
  expect(sent("team_sources").at(-1)).toMatchObject({space:scope.space,project:workspaces[0].folder});
  expect(sent("team_create")[0]).toMatchObject({space:scope.space,project:workspaces[0].folder});
  team("roles");click("live-add");click("source-0");acceptSearch();click("form-save");
  expect(sent("team_sources").at(-1)).toMatchObject(scope);
  expect(sent("team_add")[0]).toMatchObject(scope);
});

test("reopening New Team resets only a cross-workspace destination, normal focus preserves it",()=>{
  workspaces.push(destination);
  data.crews=[crew];data.sources=[namedSource];
  start("create");click("choose-crew1");view.entry.name.ref.set_value("草稿");
  click("workspace");click("workspace-1");click("batch-resume-0");click("batch-target-0");
  views[0].active=false;draw();views[0].active=true;draw();
  expect(view.scope.space).toBe("s2");
  expect(view.sourceChoices.get(0).id).toBe(namedSource.id);
  views[0].create_entry=1;
  view.entry.name.ref.listeners.get("submit")({},cx);
  expect(sent("team_create")).toHaveLength(0);
  draw();
  expect(view.scope).toEqual(scope);
  expect(view.sourceChoices).toBeNull();
  expect(view.entry.name.ref.value()).toBe("草稿");
});

test("name and ID filters keep distinct native sources through keyboard selection, scrolling and busy states",()=>{
  data.sources=Array.from({length:60},(_,i)=>({...namedSource,
    id:"99b7271d-e8e7-49f7-b9b1-"+String(i).padStart(12,"0"),busy:i===0}));
  data.sources[58].name="测试".repeat(120)+"末尾";
  team("roles");click("live-add");
  view.render().calls.on_size_change({width:250},cx);
  click("source-0");
  const pop=draw().slots.get("cn-popup-source-0")!;
  expect(pop.calls.w).toBeLessThanOrEqual(270);
  const list=findControl(pop,"cn-source-0-items");
  expect(list.h).toBeLessThanOrEqual(200);
  expect(list.track_scroll).toBe(view.filterScroll);
  expect("overflow_y_scrollbar" in list).toBeTrue();
  expect(draw().labels).toContain("同名会话");
  expect(view.search.cursor).toBe(1);
  keyInSearch("up");
  acceptSearch();
  expect(view.form.menu).toBe("source-0");
  keyInSearch("down");acceptSearch();
  expect(view.form.sourceChoices.get(0).id).toBe(data.sources[1].id);
  click("source-0");click("source-0-next");
  expect(draw().buttons.has("cn-source-0-resume-24")).toBeTrue();
  click("source-0-detail-26");acceptSearch(true);
  expect(view.form.sourceChoices.get(0)).toMatchObject({mode:"fork",id:data.sources[26].id});
  click("source-0");
  view.filter.ref.set_value("末尾");
  expect(draw().labels).toContain(data.sources[58].name);
  click("source-0-detail-58");
  expect(draw().labels).toContain(data.sources[58].id);
  const details=findControl(view.render(),"cn-session-details");
  expect(details.h).toBeLessThan(100);
  expect("overflow_y_scrollbar" in details).toBeTrue();
  click("session-details-close");
  acceptSearch(true);
  expect(view.form.sourceChoices.get(0)).toMatchObject({mode:"fork",id:data.sources[58].id});
  click("source-0");view.filter.ref.set_value(data.sources[42].id);
  acceptSearch(true);
  view.form.rows[0].input.id.ref.set_value("qa2");click("form-save");
  expect(sent("team_add")[0].sources).toEqual({qa2:{id:data.sources[42].id,mode:"fork"}});
});

test("typing in a truncated source list gets a fresh ticket and ignores obsolete replies",()=>{
  data.sources=[namedSource];data.truncated=true;data.slow=true;
  team("roles");click("live-add");
  const later:Function[]=[];
  const schedule=cx.timer.after;
  try {
    (cx.timer as any).after=(_:number,fn:Function)=>later.push(fn);
    click("source-0");
    later.shift()!(cx);
    view.filter.ref.set_value("First");
    view.filter.ref.set_value("SECOND");
    data.sources=[{...namedSource,name:"Second",id:"deb7271d-e8e7-49f7-b9b1-7c10652d6ab6"}];
    for (const read of later) read(cx);
  } finally {cx.timer.after=schedule;}
  expect(sent("team_sources")).toHaveLength(4);
  expect(sent("team_sources")[2]).toMatchObject({...scope,query:"second"});
  expect(sent("team_sources")[2]).not.toHaveProperty("ticket");
  expect(sent("team_sources")[3]).toMatchObject({query:"second",ticket:"lookup"});
  acceptSearch();
  view.form.rows[0].input.id.ref.set_value("qa2");click("form-save");
  expect(sent("team_add")[0].sources).toEqual({qa2:{id:data.sources[0].id,mode:"resume"}});
});

function launchTemplate(extra:string[]=["--effort","high"]) {
  const template={...crew,members:[
    {...crew.members[0],args:["-p","work","-c","legacy=protected"]},
    {...crew.members[1],args:["--system-prompt","private text","--model=opus"]},
    {...crew.members[1],id:"ops",args:extra},
  ]};
  data.crews=[template];start("create");click("choose-crew1");click("launch-options");
  return template;
}
function argumentEdit(row:string,text:string) {
  click("launch-"+row);
  const ref=view.launchDraft.edit.input.args.ref;
  ref.set_value(text);
  click("launch-apply");
  return ref;
}
test("launch arguments patch just the selected CLI, support exceptions and preserve template options",()=>{
  const template=launchTemplate();
  const screen=draw().labels.join(" ");
  expect(screen).not.toContain("private text");
  expect(screen).not.toContain("legacy=protected");
  const path="~/.claude/Team Settings.json";
  expect(argumentEdit("all-claude",'claude --settings "'+path+'"').active).toBeFalse();
  expect(view.launchDraft.changes.size).toBe(2);
  click("launch-edit-qa");
  const input=view.launchDraft.edit.input.args.ref;
  expect(input.value()).toBe('--model opus --settings "'+path+'"');
  input.set_value('  --settings "C:\\Users\\Team Files\\qa.json" --model opus --verbose');
  click("launch-apply");
  argumentEdit("edit-dev","codex --profile=work");
  click("create");
  expect(sent("team_create")[0]).toMatchObject({template,launch_args:[
    {member:"qa",args:["--system-prompt","private text","--model=opus","--settings","C:\\Users\\Team Files\\qa.json","--verbose"]},
    {member:"ops",args:["--effort","high","--settings",path]},
  ]});
  expect(template.members[1].args).toEqual(["--system-prompt","private text","--model=opus"]);
  expect(sent("save_crew")).toHaveLength(0);
});

test("launch arguments reject unsupported commands, preserve private settings and discard stale edits",()=>{
  launchTemplate(["--settings",'{"env":{"test":"private"}}']);
  expect(draw().labels.join(" ")).not.toContain("private");
  const ref=argumentEdit("all-claude","--settings ~/new.json");
  expect(view.error).toContain("受保护");
  expect(view.launchDraft.changes.size).toBe(0);
  for (const bad of ['--settings "unclosed.json',"--settings //remote/a.json","--permission-mode x",
      "--model foo --model bar","--resume other","--verbose ; echo test",'--model ""']) {
    ref.set_value(bad);
    click("launch-apply");
    expect(view.error).toBeTruthy();
    expect(view.launchDraft.changes.size).toBe(0);
  }
  click("create");expect(sent("team_create")).toHaveLength(0);
  click("launch-cancel");expect(ref.active).toBeFalse();
  argumentEdit("edit-dev","--profile research");
  click("launch-reset-dev");
  expect(view.launchDraft.changes.size).toBe(0);
  click("launch-edit-dev");
  const stale=draw().buttons.get("cn-launch-apply")!;
  click("change");stale({},cx);click("choose-crew1");click("create");
  expect(sent("team_create")[0]).not.toHaveProperty("launch_args");
});

test("launch arguments support a settings command and legacy literal rows on add",()=>{
  const original=["--system-prompt","--model keep this prompt\nunchanged"];
  data.crews=[{...crew,members:[{...crew.members[1],args:original}]}];
  click("edit-crew1");click("form-save");
  expect(sent("save_crew")[0].crew.members[0].args).toEqual(original);
  team("roles");click("live-add");click("member-3-advanced");
  const input=view.form.rows[0].input.args.ref;
  input.set_value('--settings "bad.json');
  click("form-save");expect(sent("team_add")).toHaveLength(0);
  input.set_value('--settings "~/my team/work.json"\n--model\nsonnet');
  click("form-save");
  expect(sent("team_add")[0].member.args).toEqual(["--settings","~/my team/work.json","--model","sonnet"]);
  click("live-add");click("member-3-advanced");
  view.form.rows[0].input.args.ref.set_value('--settings="~/my team/work.json" --verbose');
  click("form-save");
  expect(sent("team_add")[1].member.args).toEqual(["--settings=~/my team/work.json","--verbose"]);
});

test("launch arguments keep existing fields when picking files and ignore callbacks after escape",async()=>{
  launchTemplate();click("launch-edit-qa");
  const pick=()=>{
    let task:Promise<void>|undefined;
    draw().buttons.get("cn-launch-file")!({},{...cx,spawn:(f:Function)=>task=f(cx)});
    return task;
  };
  data.pickedFiles=["/tmp/a team's settings.json"];
  await pick();
  expect(view.launchDraft.edit.input.args.ref.value()).toBe('--settings "/tmp/a team\'s settings.json" --model opus');
  const pending=pick();
  view.back();
  await pending;
  expect(view.launchDraft.edit).toBeNull();
  expect(view.launchDraft.changes.size).toBe(0);
  expect(view.error).toBe("");
});

test("launch arguments review only changed roles, explicitly confirm full access and idle before resuming",()=>{
  team("roles");
  Object.assign(data.conversations[0],{session:"existing",status:"unreported",permission:"full"});
  openDialog("launch-settings","launch-args");
  argumentEdit("edit-dev","codex -p work");
  click("launch-review");
  expect(draw().labels).toContain("保留完全授权并重启");
  click("launch-confirm");expect(sent("team_launch_args")).toHaveLength(0);
  click("launch-idle-dev");click("launch-back");click("launch-review");
  click("launch-confirm");expect(sent("team_launch_args")).toHaveLength(0);
  click("launch-idle-dev");
  const confirm=draw().buttons.get("cn-launch-confirm")!;
  confirm({},cx);confirm({},cx);
  const requests=sent("team_launch_args");
  expect(requests).toHaveLength(1);
  expect(requests[0]).toMatchObject({...scope,id:"m1",expected_crew:crew,confirm_replace:true,
    confirm_full:true,confirm_resume:true,changes:[{member:"dev",permission:"full",owner:"dev-route",
      expected_status:"unreported",args:["-p","work"],confirm_idle:true}]});
  expect(requests[0].operation_id).toBeTruthy();
  expect(sent("closeOverlay")).toHaveLength(1);
});

test("launch arguments cannot follow a stale role header into a different team",()=>{
  team("roles");
  const old=draw().buttons.get("cn-launch-settings")!;
  data.team.id=views[0].id="different";
  revision++;draw();
  old({},cx);
  expect(sent("openOverlay")).toHaveLength(0);
});

test("launch arguments never replace an unknown, busy or switched session and save stopped roles without launching",()=>{
  for (const [status,session] of [["idle",""],["working","old"],["done","old"]]) {
    team("roles");Object.assign(data.conversations[0],{status,session});
    openDialog("launch-settings","launch-args");
    argumentEdit("edit-dev","--model beta");click("launch-review");
    if (status==="done") {
      data.conversations[0].session="different";
      click("launch-confirm");
    }
    expect(view.error).toBeTruthy();
    click("dialog-close");
  }
  expect(sent("team_launch_args")).toHaveLength(0);
  team("roles");openDialog("launch-settings","launch-args");
  argumentEdit("edit-qa","--model sonnet");
  click("launch-review");
  expect(draw().labels.join(" ")).toContain("仅保存");
  failure="update failed";click("launch-confirm");
  expect(view.error).toContain("update failed");
  expect(view.launchDraft.changes.size).toBe(1);
  failure="";click("launch-review");click("launch-confirm");
  expect(sent("team_launch_args").at(-1).changes).toEqual([
    {member:"qa",permission:"inherit",owner:"old",expected_status:"failed",args:["--model","sonnet"]}]);
  expect(sent("team_retry")).toHaveLength(0);
  expect(sent("terminal.show")).toHaveLength(0);
});

test("disabled teams remove search filters and stale jumps, detached roles stay ordinary sessions",async()=>{
  const role={member:"dev",display_name:"开发者",owner:"original",terminal:"t1",verified_terminal:true,status:"idle"};
  data.terminals=[{address:"t1",state:"live"}];
  data.teams=[{...scope,id:"tm",name:"开发小队",roles:[role]}];
  workspaces[0].tabs=[{id:"original",name:"CLI"}];
  data.panes=[{pane:"pa",tab:"original",terminal:"t1",name:"开发者"}];
  await openSearch();
  draw().buttons.get("jump-kind-role")!({},cx);
  const old=draw().buttons.get("jump-result-0")!;
  data.teamsEnabled=false;
  old({},cx);
  expect(sent("tab.new")).toHaveLength(0);
  const list=draw();
  expect(list.buttons.has("jump-kind-team")).toBeFalse();
  expect(list.buttons.has("jump-kind-role")).toBeFalse();
  expect(list.labels.join(" ")).not.toContain("开发小队");
  list.buttons.get("jump-kind-session")!({},cx);
  draw().buttons.get("jump-result-0")!({},cx);
  expect(sent("pane.focus")).toEqual([{op:"pane.focus",pane:"pa"}]);
});

test("disabled teams prevent stale create actions and hide workbench controls",()=>{
  data.crews=[crew];start("create");click("choose-crew1");
  const old=draw().buttons.get("cn-create")!;
  data.teamsEnabled=false;
  old({},cx);
  expect(sent("team_create")).toHaveLength(0);
  expect(draw().buttons.size).toBe(0);
  team("roles");expect(draw().buttons.size).toBe(0);
  data.teamsEnabled=true;
  expect(draw().buttons.has("cn-launch-settings")).toBeTrue();
});

function batchDialog(action:"online"|"offline") {
  team("roles");
  data.conversations[0].status="working";
  data.conversations[1].status="offline";
  data.conversations[1].permission="full";
  const offline=action==="offline";
  data.batchReview={id:"m1",name:"Demo",...scope,action,roles:data.conversations.map((r:any,i:number)=>({
    ...r,agent:crew.members[i].agent,permission:r.permission ?? "inherit",terminal:r.terminal ?? "",
    skip:offline ? i===1 : i===0,reason:"",
  }))};
  data.batchResult={id:"m1",action,roles:[
    {member:"dev",state:offline?"offline":"skipped",error:""},
    {member:"qa",state:offline?"skipped":"starting",error:""},
  ]};
  openDialog("batch-"+action,"team-batch");
  expect(sent("team_batch_review").at(-1)).toEqual({op:"team_batch_review",id:"m1",...scope,action});
}

test("batch force-offline shows scope, interruption and skips, and cancel invalidates queued clicks",()=>{
  batchDialog("offline");
  const panel=draw(), message=panel.labels.join(" ");
  for (const word of ["中断","Demo","@dev","@qa","跳过"]) expect(message).toContain(word);
  const old=panel.buttons.get("cn-batch-confirm")!;
  click("batch-close");old({},cx);
  expect(sent("closeOverlay")).toHaveLength(1);
  expect(sent("team_batch")).toHaveLength(0);
});

test("batch confirmation binds the original roster and cannot close or relaunch twice",()=>{
  for (const action of ["offline","online"] as const) {
    batchDialog(action);
    const panel=draw(), confirm=panel.buttons.get("cn-batch-confirm")!;
    if (action==="online") expect(panel.labels.join(" ")).toContain("完全授权");
    const count=sent("team_batch").length;
    confirm({},cx);confirm({},cx);
    expect(sent("team_batch")).toHaveLength(count+1);
    const req=sent("team_batch").at(-1);
    expect(req).toMatchObject({id:"m1",...scope,action,confirmed:true,expected:data.batchReview});
    expect(req.operation_id).toBeTruthy();
    expect(req.confirm_full===true).toBe(action==="online");
    expect(draw().buttons.has("cn-batch-confirm")).toBeFalse();
    expect(draw().labels.join(" ")).toContain(action==="offline"?"已下线":"已提交");
    if (action==="offline") expect(draw().labels.join(" ")).not.toContain("启动进度");
  }
  for (const op of ["team_close","team_online","team_retry","team_offline"]) expect(sent(op)).toHaveLength(0);
});

test("batch role failures require a fresh review, and skipped full-access roles never authorize another role",()=>{
  batchDialog("online");
  data.batchResult.roles[1]={member:"qa",state:"failed",error:"Cannot resume"};
  click("batch-confirm");
  expect(draw().labels.join(" ")).toContain("Cannot resume");
  data.batchReview.roles[1].reason="Missing history";
  click("batch-refresh");
  expect(draw().labels.join(" ")).toContain("Missing history");
  expect(draw().buttons.has("cn-batch-confirm")).toBeFalse();
  data.batchReview.roles[1].reason="";
  data.batchReview.roles[1].permission="inherit";
  data.conversations[1].permission="inherit";
  data.batchReview.roles[0].permission="full";
  data.conversations[0].permission="full";
  click("batch-refresh");
  expect(sent("team_batch")).toHaveLength(1);
  click("batch-confirm");
  expect(sent("team_batch").at(-1).confirm_full).not.toBeTrue();
  expect(sent("team_batch").at(-1).operation_id).not.toBe(sent("team_batch")[0].operation_id);
});

test("batch review rejects stale owners, disabled teams and changed active panes without submitting",()=>{
  for (const change of [()=>views[0].pane="other",()=>data.conversations[0].owner="new-owner",
      ()=>views[0].id="other",()=>data.teamsEnabled=false]) {
    data.teamsEnabled=true;
    batchDialog("offline");
    const confirm=draw().buttons.get("cn-batch-confirm")!;
    change();confirm({},cx);
  }
  expect(sent("team_batch")).toHaveLength(0);
});

test("a lost batch response leaves the operation unconfirmed and never auto-replays",()=>{
  batchDialog("offline");failure="No receipt";
  const confirm=draw().buttons.get("cn-batch-confirm")!;
  confirm({},cx);confirm({},cx);
  expect(draw().labels.join(" ")).toContain("No receipt");
  expect(draw().buttons.has("cn-batch-confirm")).toBeFalse();
  click("batch-refresh");
  expect(sent("team_batch")).toHaveLength(1);
});
