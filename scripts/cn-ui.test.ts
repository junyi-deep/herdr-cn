// Exercise actual mod click handlers using retained input state and a recording host.
// Run independently from other Bun files that replace the same native modules.
import { beforeEach, expect, mock, test } from "bun:test";
import { readFileSync } from "node:fs";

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
      else if (key === "content") {target.calls.content=args[0];target.nodes.push(args[0]);}
      else if (key === "child") target.nodes.push(args[0]);
      else if (key === "children") target.nodes.push(...args[0]);
      else target.calls[key] = args[0];
      return view;
    };
  }});
  return view;
}
const state = {new:({value = ""}={}) => {
  let text = value, selection = {start:0,end:0};
  return {masked:false, active:true, focus(){}, set_masked(on:boolean){this.masked=on}, release(){this.active=false},
    set_auto_grow(){},set_selected_range(range:typeof selection){selection=range},selected_range(){return selection},
    listeners:new Map<string,Function>(),on(key:string,fn:Function){this.listeners.set(key,fn)}, value(){if(!this.active)throw Error("released");return text},set_value(t:string){text=t;selection={start:0,end:0};this.listeners.get("change")?.({},cx)}};
}};
const cx = {focus_handle:()=>({focus(){},is_focused:()=>true}),spawn(){},notify(){},stop_propagation(){},timer:{after:()=>({cancel(){}})}};
const colors = Object.fromEntries("surface blocked muted done working foreground accent solid solid_foreground background input border hover selected dim".split(" ").map(name=>[name,"#667788"]));
let options:any, views:any[];
const scope={space:"s1",project:"/tmp/demo"};
const calls:any[] = [];
const cache = new Map<string,string>();
let revision = 1;
let prefs:any;
let data:any;
let proxy:any;
let failure = "";
function bridge(req:any) {
  calls.push(req);
  switch(req.op) {
    case "revision": return revision;
    case "preferences": return {...prefs};
    case "preferences.save": return {...prefs,...req};
    case "team_views": return views;
    case "templates":case "team_snapshot": return structuredClone(data);
    case "artifact.read": return "preview body";
    case "proxy.get": return {...proxy};
    case "proxy.set": if(failure) throw Error(failure); return {...proxy,authenticated:!!req.password};
    case "proxy.test": proxy.testing=true;return proxy;
    default: if(failure) throw Error(failure);return {id:"m1"};
  }
}
mock.module("herdr",()=>({
  exec:async()=>({code:0,stdout:""}),cn:bridge, settings:()=>({zoom:1}), theme:()=>colors,checking:()=>false,props:()=>options,focused:()=>({cwd:"/tmp/demo"}),
  nextCommand:()=>new Promise(()=>{}),shared:()=>"main",spaces:()=>[{id:"s1",active:true,folder:"/tmp/demo",tabs:[]}],panes:()=>[{terminal:"t3",cwd:"/tmp/demo"}],
  layout:()=>null,window:()=>({platform:"windows"}),
  run:(op:string,args:any)=>calls.push({op,...args}),closeOverlay(){},pickFiles(){},pickFolder(){},
}));
mock.module("gpui-kit",()=>({View:class{},div:element,svg:element,image:element}));
mock.module("gpui-base",()=>({
  h_flex:element,v_flex:element,InputState:state,TextareaState:state,Input:{new:element},Textarea:{new:element},
  Popup:{new:(id:string,trigger:Node)=>element().id(id).child(trigger)},
  ScrollHandle:{new:()=>({scroll_to_item(){},offset:()=>({y:0}),viewport_size:()=>({height:500}),content_size:()=>({height:500})})},
}));
Object.defineProperty(globalThis,"localStorage",{configurable:true,value:{getItem:(k:string)=>cache.get(k),setItem:(k:string,v:string)=>cache.set(k,v)}});
const {default:Workbench} = await import("../defaults/mods/herdr-cn/main.js");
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
  data.conversations=[{member:"dev",terminal:"t7",status:"idle"},{member:"qa",status:"failed",retryable:true,owner:"old",error:"No CLI"}];
  data.feed=[{id:"q",kind:"question",sender:"dev",recipient:"user",body:"请确认",state:"open",created:1000}];
  start(page);
}
beforeEach(()=>{
  cache.clear();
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
  function walk(node:Node|string) {
    if(typeof node==="string"){labels.push(node);return;}
    const {id,on_click,tooltip,accessibility_label,tab_index} = node.calls;
    if (node.calls.content) slots.set(id,node.calls.content);
    if(on_click) {
      expect(buttons.has(id)).toBeFalse();
      expect(tooltip).toBeTruthy();
      expect(accessibility_label).toBeTruthy();
      expect(tab_index).toBe(0);
      buttons.set(id,on_click);
    }
    for (const child of node.nodes) walk(child);
  }
  walk(view.render());
  return {buttons,labels,slots};
}
function click(id:string) {
  const controls=draw().buttons;
  const fn=controls.get("cn-"+id);
  if(!fn) throw Error("Not found: "+id+" among "+[...controls.keys()]);
  fn({},cx);
}
const sent = (op:string) => calls.filter(r=>r.op===op);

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
    "标准代理环境变量","TLS 证书验证和吊销检查","更新清单和更新包验证通过"]) expect(initial).toContain(text);
  press("policy-Use system proxy");
  const system=labels();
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
  expect(manual).toContain("仅下载并验证带签名的更新清单和完整更新包");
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
  f.input.name.ref.set_value("Demo");
  n.id.ref.set_value("前端");
  expect(n.duty.ref.value()).toBe("前端");
  expect(n.prompt.ref.value()).toBe("你是前端");
  n.duty.ref.set_value("页面");
  n.id.ref.set_value("交互");
  expect(n.duty.ref.value()).toBe("页面");
  expect(n.prompt.ref.value()).toBe("你是交互");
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
  expect(saved.role).toBe("设计师");
  expect(saved.cli).toBeUndefined();
  expect(saved.args).toEqual([]);
});

test("Git output preserves spaces and Unicode and excludes main, current and stale worktrees",async()=>{
  const {linkedTrees}=await import("../defaults/mods/herdr-cn/members.js");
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


test("workspace picker searches roles and turns its own pane into a team on Enter",()=>{
  data.crews=[crew];start("create");
  view.entry.query.ref.set_value("review");
  expect(draw().buttons.has("cn-choose-crew1")).toBeTrue();
  view.entry.query.ref.listeners.get("submit")({},cx);
  expect(view.choice).toEqual(crew);
  view.entry.name.ref.set_value("接口设计");
  view.entry.name.ref.listeners.get("submit")({},cx);
  expect(sent("team_create")[0]).toMatchObject({...scope,name:"接口设计",template:crew});
  expect(sent("tab.new")[0]).toMatchObject({space:"s1",name:"接口设计",props:{...scope,page:"team",origin:"p1",team:"m1"}});
  expect(sent("team_chat")).toHaveLength(0);
});
test("empty team and single-click back, close, remove and delete",()=>{
  start("create");click("empty");click("create");expect(sent("team_create")).toHaveLength(0);
  view.entry.name.ref.set_value("demo");click("create");
  expect(sent("team_create")[0].template).toBeUndefined();
  data.crews=[crew];start();
  click("new-crew");click("member-2-remove");expect(view.form.rows).toHaveLength(1);
  click("form-back");expect(view.form).toBeNull();
  click("delete-crew1");expect(sent("delete_crew")).toHaveLength(1);
  view.back();expect(sent("tab.close")).toEqual([{op:"tab.close",id:"tab1"}]);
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
  ref.set_value("@q");click("mention-qa");expect(ref.value()).toBe("@qa ");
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
  data.crews=[{...crew,members:[{...crew.members[0],id:"review"}]}];
  draw();view.editCrew(data.crews[0]);click("form-add");
  const f=view.form, added=f.rows[1];
  expect(added.input.id.ref.value()).toBe("agent3");
  expect(added.input.duty.ref.value()).toBe("agent3");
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

test("secondary Enter sends once, preserves a normal newline and never sends a hidden draft",()=>{
  team();draw();
  const ref=view.chat.body.ref, submit=ref.listeners.get("submit");
  ref.set_value("@dev 第一行\n");submit({secondary:false},cx);
  expect(sent("team_chat")).toHaveLength(0);
  ref.set_value("@dev 第一行\n第二行\n");
  ref.set_selected_range({start:ref.value().length,end:ref.value().length});
  submit({secondary:true},cx);
  expect(sent("team_chat")[0].body).toBe("@dev 第一行\n第二行");
  expect(ref.value()).toBe("");
  views[0].active=false;draw();ref.set_value("不要发送\n");submit({secondary:true},cx);
  expect(sent("team_chat")).toHaveLength(1);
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
