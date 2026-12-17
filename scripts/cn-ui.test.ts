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
      else if (key === "child") target.nodes.push(args[0]);
      else if (key === "children") target.nodes.push(...args[0]);
      else target.calls[key] = args[0];
      return view;
    };
  }});
  return view;
}
const state = {new:({value = ""}={}) => {
  let text = value;
  return {masked:false, active:true, set_masked(on:boolean){this.masked=on}, release(){this.active=false},
    on(){}, value(){if(!this.active)throw Error("released");return text},set_value(t:string){text=t}};
}};
const cx = {focus_handle:()=>({focus(){},is_focused:()=>true}),spawn(){},notify(){},stop_propagation(){},timer:{after:()=>({cancel(){}})}};
const colors = Object.fromEntries("surface blocked muted done working foreground accent solid solid_foreground background input border hover selected dim".split(" ").map(name=>[name,"#667788"]));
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
    case "snapshot": return structuredClone(data);
    case "artifact.read": return "preview body";
    case "proxy.get": return {...proxy};
    case "proxy.set": if(failure) throw Error(failure); return {...proxy,authenticated:!!req.password};
    case "proxy.test": proxy.testing=true;return proxy;
    default: if(failure) throw Error(failure);return {id:"m1"};
  }
}
mock.module("herdr",()=>({
  cn:bridge, theme:()=>colors,checking:()=>false,props:()=>({docked:true}),focused:()=>({cwd:"/tmp/demo"}),
  nextCommand:()=>new Promise(()=>{}),shared:()=>"main",spaces:()=>[],panes:()=>[{terminal:"t3",cwd:"/tmp/demo"}],
  run:(op:string,args:any)=>calls.push({op,...args}),closeOverlay(){},pickFiles(){},pickFolder(){},
}));
mock.module("gpui-kit",()=>({View:class{},div:element,svg:element,image:element}));
mock.module("gpui-base",()=>({
  h_flex:element,v_flex:element,InputState:state,TextareaState:state,Input:{new:element},Textarea:{new:element},
  ScrollHandle:{new:()=>({scroll_to_item(){}})},
}));
Object.defineProperty(globalThis,"localStorage",{configurable:true,value:{getItem:(k:string)=>cache.get(k),setItem:(k:string,v:string)=>cache.set(k,v)}});
const {default:Workbench} = await import("../defaults/mods/herdr-cn/main.js");
const {cnPage} = await import("../defaults/frame/settings/pages/cn.js");
let view:any;
const crew = {name:"Dev",id:"crew1",members:[
  {id:"dev",role:"Developer",agent:"codex",args:[]},{id:"qa",role:"Reviewer",agent:"claude",args:[]},
]};
const task = {id:"T1",title:"Fix bug",member:"dev",active:"dev",reviewer:"qa",attempt:1,state:"interrupted",terminal:"t3",status:"exited"};
const message = {id:"q",task:"T1",kind:"question",created:1234567890,sender:"dev",recipient:"user",body:"Retry?",state:"open"};
function mission() {
  data = {crews:[crew],missions:[{id:"m1",goal:"A",created:1234567890,attention:1,state:"waiting_user"}],
    mission:{id:"m1",crew,goal:"A",state:"waiting_user",limit:2},tasks:[task],questions:[message],
    unresolved:[{...message,id:"z",kind:"message",state:"uncertain"}],more:true,
    feed:[{...message,terminal:"t7"}]};
  revision++;
}
function start() {view = new Workbench();view.init({},cx)}
beforeEach(()=>{
  cache.clear();
  calls.length=0;
  prefs={locale:"zh-CN",claude:"",codex:"/usr/bin/codex"};
  proxy={address:"http://localhost:7890",mode:"http",username:"",ca_file:""};
  data={crews:[],missions:[],mission:null,tasks:[],feed:[],questions:[],unresolved:[]};
  failure="";
  start();
});

function draw() {
  const buttons = new Map<string,Function>(), labels:string[]=[];
  function walk(node:Node|string) {
    if(typeof node==="string"){labels.push(node);return;}
    const {id,on_click,tooltip,accessibility_label,tab_index} = node.calls;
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
  return {buttons,labels};
}
function click(id:string) {
  const controls=draw().buttons;
  const fn=controls.get("cn-"+id);
  if(!fn) throw Error("Not found: "+id+" among "+[...controls.keys()]);
  fn({},cx);
}
const sent = (op:string) => calls.filter(r=>r.op===op);

test("empty workspace builds a reusable mixed template and renders again without dispatch",()=>{
  expect(draw().labels).toContain("组建协作团队");
  click("begin");
  const f=view.form;
  f.input.name.ref.set_value("重构");
  f.rows[0].input.args.ref.set_value("--model\nx y");
  click("member-2");
  f.rows[1].input.id.ref.set_value("dev");
  click("form-save");
  expect(sent("save_crew")).toHaveLength(0);
  f.rows[1].input.id.ref.set_value("审阅");
  click("form-save");
  const members=sent("save_crew")[0].crew.members;
  expect(members.map((m:any)=>m.agent)).toEqual(["codex","claude"]);
  expect(members[0].args).toEqual(["--model","x y"]);
  expect(f.input.name.ref.active).toBeFalse();
  draw();draw();
  expect(sent("save_crew")).toHaveLength(1);
  expect(sent("create")).toHaveLength(0);
});

test("mission editor validates cycles, preserves reviewer and task IDs after deletion",()=>{
  data.crews.push(crew);
  click("create-crew1");
  const f=view.form;
  f.input.goal.ref.set_value("目标");
  f.input.criteria.ref.set_value("测试通过");
  f.rows[0].input.title.ref.set_value("A");
  click("task-T1-review-1");
  click("form-add");click("form-add");
  f.rows[2].input.title.ref.set_value("C");
  click("task-T3-dep-T1");click("task-T3-dep-T2");
  click("task-T2-remove");
  click("task-T1-dep-T3");click("form-save");
  expect(sent("create")).toHaveLength(0);
  click("task-T1-dep-T3");click("form-save");
  const req=sent("create")[0];
  expect(req.project).toBe("/tmp/demo");
  expect(req.tasks[0].reviewer).toBe("qa");
  expect(req.tasks[1]).toMatchObject({id:"T3",depends:["T1"]});
  expect(cache.get("mission")).toBe("m1");
});

test("hot reload re-reads questions, routes a reply only to its original ID and preserves operation key on retry",()=>{
  mission(); draw();start();
  click("msg-q-reply");
  view.form.input.body.ref.set_value("继续");
  failure="busy";
  click("msg-send");
  failure="";
  click("msg-send");
  expect(sent("answer")[0]).toMatchObject({message:"q",body:"继续"});
  expect(sent("answer")[0].operation_id).toBeTruthy();
  expect(sent("answer")[1]).toEqual(sent("answer")[0]);
  expect(sent("send")).toHaveLength(0);
  expect(draw().labels).toContain("Retry?");
});

test("never replay ambiguous messages on redraw or on cancel, then allow explicit resolution",()=>{
  mission();
  click("msg-z-retry");click("no");
  click("msg-z-dismiss");click("yes");
  expect(sent("retry_message")).toHaveLength(0);
  expect(sent("dismiss_message")[0].message).toBe("z");
  click("retry-T1");click("yes");
  expect(sent("retry")[0]).toMatchObject({mission:"m1",task:"T1"});
  click("detail-T1");click("bind");click("link-t3");
  expect(sent("bind")).toHaveLength(0);
  click("yes");
  expect(sent("bind")[0]).toMatchObject({mission:"m1",task:"T1",terminal:"t3"});
});

test("bounded requests page from the store, use the historical terminal, and navigate from Feed",()=>{
  mission();
  click("history-T1");click("older");draw();
  expect(sent("snapshot").at(-1)).toMatchObject({page:1,size:24,task:"T1"});
  const count = sent("snapshot").length;
  for(let i=0;i<20;i++)draw();
  expect(sent("snapshot")).toHaveLength(count);
  click("msg-q-terminal-T1");
  expect(sent("terminal.peek")[0].terminal).toBe("t7");
  click("msg-q-task");click("message");click("recipient-0");
  view.form.input.body.ref.set_value("团队消息");
  click("msg-send");
  expect(sent("send")[0]).toMatchObject({recipient:"*",mission:"m1",task:"T1"});
  click("nav-team");click("team-terminal-T1");
  expect(sent("pane.focus")[0].terminal).toBe("t3");
});

test("language changes only app labels, never task text, API names or member IDs",()=>{
  mission();
  data.tasks=[{...task,title:"Back"}];
  expect(draw().labels).toContain("Back");
  expect(draw().labels).toContain("成员");
  prefs.locale="en";revision++;
  expect(draw().labels).toContain("Team");
  click("pause");
  expect(sent("pause")[0].mission).toBe("m1");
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

test("create paused to attach an existing session before the first assignment",()=>{
  data.crews.push(crew);
  click("create-crew1");
  const f=view.form;
  f.input.goal.ref.set_value("关联会话");
  f.input.criteria.ref.set_value("已有终端完成任务");
  f.rows[0].input.title.ref.set_value("A");
  click("form-paused");
  expect(sent("create")[0].paused).toBeTrue();
});

test("artifacts stay inert until a user selects a scoped relative file",()=>{
  mission();
  data.mission.project="/tmp/project";
  data.tasks[0]={...task,artifacts:"../secret.txt\n/tmp/private.md\nC:\\secret.md\nsha:abcdef\ndocs/说明.md\ndocs/说明.md"};
  click("detail-T1");
  const previewButtons = [...draw().buttons.keys()].filter(key=>key.startsWith("cn-preview-"));
  expect(previewButtons).toEqual(["cn-preview-0"]);
  expect(sent("artifact.read")).toHaveLength(0);
  click("preview-0");
  expect(sent("artifact.read")).toEqual([{op:"artifact.read",path:"docs/说明.md",root:"/tmp/project"}]);
  expect(draw().labels).toContain("preview body");
  click("preview-0");
  expect(draw().labels).not.toContain("preview body");
  expect(sent("artifact.read")).toHaveLength(1);
});
