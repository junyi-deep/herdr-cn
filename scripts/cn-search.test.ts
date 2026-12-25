import {test} from "bun:test";
import assert from "node:assert/strict";
import {build, search} from "../defaults/mods/cn-search/model.js";

const app = {key:"claude",name:"Claude Code",agent:true};
const space = (id,name,folder,machine = null) =>
  ({id,name,machine,folder,tabs:[],active:false,named:true});
const tab = (id,name) => ({id,name,named:true,active:true});
const pane = (pane,tab,terminal,title,name = null) =>
  ({pane,tab,terminal,title,name,program:app,focused:false,cwd:"/demo"});
const terminal = (address,title) =>
  ({address,title,program:app,state:"live",labels:{}});
const role = (owner,terminal) =>
  ({member:"dev",display_name:"开发者",role:"开发",agent:"claude",
    owner,terminal,verified_terminal:true,status:"idle"});
const team = (id,w,roles) =>
  ({id,name:"交付小队",space:w.id,project:w.folder,roles});
function fixture() {
  const a=space("sp-a","项目","/demo/a");
  const b=space("sp-b","项目","/demo/b");
  const c=space("lab/sp-a","项目","/demo/a","lab");
  a.active=true;
  const teams=[
    team("tm-a1",a,[role("agent-one","t1")]),
    team("tm-a2",a,[role("agent-two","t2")]),
    team("tm-b1",b,[role("agent-three","t3")]),
  ];
  const terminals=[terminal("t1","编译任务"),terminal("t2","文档检查"),terminal("t3","前端修复")];
  return {spaces:[a,b,c],teams,terminals,views:[],panes:[]};
}
function splitFixture() {
  const data=fixture();
  data.spaces[1].tabs.push(tab("tab-b","Code Review"));
  data.panes.push(pane("pane-one","tab-b","t5","Dependencies","依赖检查"),pane("pane-two","tab-b","t6","Patch Review","补丁复核"));
  data.terminals.push(terminal("t5","Dependencies"),terminal("t6","Patch Review"));
  return data;
}
const rowKind = (rows,kind) => rows.filter(r=>r.kind===kind);
const byTeam = (rows,kind,id) => rowKind(rows,kind).find(r=>r.args?.props?.team===id);
function unique(rows) {
  for (const r of rows) assert.ok(r.key);
  assert.equal(new Set(rows.map(r=>r.key)).size,rows.length);
}

test("same name across local and remote spaces retains distinct targets and machine identity",()=>{
  const data=fixture();
  const all=build(data);
  unique(all);
  const rows=rowKind(search(all,"项目"),"space");
  assert.equal(rows.length,3);
  for (const w of data.spaces) {
    const row=rows.find(r=>r.args.id===w.id);
    assert.equal(row.command,"space.select");
    assert.equal(row.title,w.name);
  }
  assert.notEqual(rows.find(r=>r.args.id==="sp-a").key,rows.find(r=>r.args.id==="lab/sp-a").key);
});

test("identical team and role names point at the reviewed workspace, project and terminal owner",()=>{
  const data=fixture();
  const rows=build(data);
  assert.equal(rowKind(search(rows,"交付小队"),"team").length,3);
  assert.equal(rowKind(search(rows,"开发者"),"role").length,3);
  for (const t of data.teams) {
    for (const kind of ["team","role"]) {
      const r=byTeam(rows,kind,t.id);
      assert.equal(r.command,"tab.new");
      assert.equal(r.args.mod,"herdr-team");
      assert.equal(r.args.space,t.space);
      const p=r.args.props;
      assert.equal(p.page,"team");
      assert.equal(p.space,t.space);
      assert.equal(p.project,t.project);
      assert.equal(p.team,t.id);
      const {member,owner,terminal}=t.roles[0];
      assert.deepEqual(p.team_target,kind==="team"?"feed":{member,owner,terminal});
    }
  }
});

test("each pane in one split has its own focus target, even with matching titles",()=>{
  const data=splitFixture();
  for (const p of data.panes) p.title="Same session";
  const sessions=rowKind(build(data),"session");
  assert.equal(sessions.length,2);
  unique(sessions);
  assert.deepEqual(sessions.map(r=>r.args.pane).sort(),["pane-one","pane-two"]);
  for (const r of sessions) assert.equal(r.command,"pane.focus");
});

test("multiple words match across the named tab, workspace and mixed-case pane title",()=>{
  const rows=build(splitFixture());
  const results=search(rows,"  项目    pAtCh  ReVIEW  ");
  assert.deepEqual(rowKind(results,"session").map(r=>r.args.pane),["pane-two"]);
  assert.deepEqual(rowKind(search(rows,"补丁复核"),"session").map(r=>r.args.pane),["pane-two"]);
  assert.deepEqual(search(rows,"no-result-7651234"),[]);
});

test("a verified team session is searchable by terminal title without an extra standalone hit",()=>{
  const data=fixture();
  data.spaces[0].tabs.push(tab("tab-a","工作台"));
  data.panes.push(pane("pane-role","tab-a","t2","文档检查"));
  const hits=search(build(data),"文档检查");
  assert.equal(hits.length,1);
  assert.equal(hits[0].kind,"role");
  assert.equal(hits[0].args.props.team,"tm-a2");
  assert.equal(hits[0].args.props.team_target.owner,"agent-two");
});

test("changing owner or reusing a pane with another terminal invalidates the old navigation key",()=>{
  for (const update of [{owner:"agent-replaced"},{terminal:"t7"}]) {
    const data=fixture();
    const old=byTeam(build(data),"role","tm-a1");
    Object.assign(data.teams[0].roles[0],update);
    data.terminals.push(terminal("t7","编译任务"));
    const now=build(data);
    assert.ok(!now.some(r=>r.key===old.key));
    assert.ok(byTeam(now,"role","tm-a1"));
  }
  const data=splitFixture();
  const old=rowKind(build(data),"session").find(r=>r.args.pane==="pane-one");
  data.panes[0].terminal="t9";
  data.terminals.push(terminal("t9","Dependencies"));
  assert.ok(!build(data).some(r=>r.key===old.key));
});

test("an offline role leads to its existing team feed and never launches a replacement",()=>{
  const data=fixture();
  Object.assign(data.teams[1].roles[0],{terminal:"",verified_terminal:false,status:"offline"});
  const rows=build(data);
  const r=byTeam(rows,"role","tm-a2");
  assert.equal(r.command,"tab.new");
  assert.equal(r.args.mod,"herdr-team");
  assert.equal(r.args.space,"sp-a");
  assert.equal(r.args.props.team_target,"feed");
  assert.ok(!("argv" in r.args));
  assert.ok(!("task" in r.args));
});

test("the last of a large number of sessions remains searchable including the full untruncated title",()=>{
  const data=fixture();
  const suffix="超长名称".repeat(100)+"回归用例末尾";
  for (let i=0;i<350;i++) {
    const name=i===349?suffix:"例行工作 "+i;
    data.spaces[0].tabs.push(tab("tab-"+i,name));
    data.panes.push(pane("pane-"+i,"tab-"+i,"t"+(100+i),name));
    data.terminals.push(terminal("t"+(100+i),name));
  }
  const rows=build(data);
  unique(rows);
  const hits=search(rows,"回归用例末尾");
  assert.equal(hits.length,1);
  assert.equal(hits[0].args.pane,"pane-349");
  assert.equal(hits[0].command,"pane.focus");
});

test("a listed extra shell opens only by its owning team, slot and terminal",()=>{
  const data=fixture();
  const t=data.teams[1];
  const member="@shell-"+"a".repeat(32);
  const shell={owner:member,terminal:"t9"};
  data.terminals.push(terminal("t9","部署终端"));
  data.views.push({id:t.id,page:"team",space:t.space,project:t.project,pane:"pt",tab:"tt",shells:{[member]:shell}});
  const rows=search(build(data),"部署终端");
  assert.equal(rows.length,1);
  assert.equal(rows[0].command,"tab.new");
  assert.equal(rows[0].args.props.team,t.id);
  assert.deepEqual(rows[0].args.props.team_target,{member,...shell});
  shell.owner="wrong";
  assert.deepEqual(search(build(data),"部署终端"),[]);
  shell.owner=member;
  data.views[0].project="/unrelated";
  assert.deepEqual(search(build(data),"部署终端"),[]);
});

test("a stopped role's replacement shell never impersonates the role and must match its owner",()=>{
  const data=fixture();
  const t=data.teams[1],r=t.roles[0];
  Object.assign(r,{terminal:"",verified_terminal:false,status:"offline"});
  const shell={owner:r.owner,terminal:"t9"};
  data.terminals.push(terminal("t9","调试命令行"));
  data.views.push({id:t.id,page:"team",space:t.space,project:t.project,pane:"pt",tab:"tt",shells:{[r.member]:shell}});
  assert.equal(byTeam(build(data),"role",t.id).args.props.team_target,"feed");
  const rows=search(build(data),"调试命令行");
  assert.equal(rows.length,1);
  assert.equal(rows[0].kind,"session");
  assert.deepEqual(rows[0].args.props.team_target,{member:r.member,...shell});
  shell.owner="wrong";
  assert.equal(search(build(data),"调试命令行").length,0);
});

test("historical team routes preserve the team's original project instead of the new workspace folder",()=>{
  const data=fixture();
  data.spaces[0].folder="/new-folder";
  const stale=build(data);
  assert.equal(byTeam(stale,"team","tm-a1"),undefined);
  assert.equal(byTeam(stale,"role","tm-a1"),undefined);
  const rows=build({...data,history:{"sp-a":["/demo/a"]}});
  for (const kind of ["team","role"]) {
    const r=byTeam(rows,kind,"tm-a1");
    assert.equal(r.args.props.project,"/demo/a");
    assert.equal(r.args.space,"sp-a");
    assert.match(r.detail,/\/demo\/a/);
  }
});

test("a matching workspace name or a historical folder of another workspace cannot authorize a jump",()=>{
  const data=fixture();
  data.spaces[0].folder="/new-folder";
  const rows=build({...data,history:{"sp-b":["/demo/a"]}});
  assert.equal(byTeam(rows,"role","tm-a1"),undefined);
  assert.equal(byTeam(rows,"team","tm-a1"),undefined);
  assert.ok(byTeam(rows,"role","tm-b1"));
});

test("identical titles remain distinct on screen, including same-project teams and roles",()=>{
  const data=fixture();
  data.terminals[0].title=data.terminals[1].title;
  const rows=build(data);
  for (const kind of ["team","role"]) {
    const a=byTeam(rows,kind,"tm-a1"), b=byTeam(rows,kind,"tm-a2");
    assert.notEqual(a.title+" "+a.detail,b.title+" "+b.detail);
  }
});

test("matching ID suffixes cannot make otherwise identical rows indistinguishable",()=>{
  const data=fixture();
  for (const t of data.teams) t.id+="-000000";
  data.terminals[0].title=data.terminals[1].title;
  const rows=build(data);
  for (const kind of ["team","role"]) {
    const a=byTeam(rows,kind,data.teams[0].id), b=byTeam(rows,kind,data.teams[1].id);
    assert.notEqual(a.title+" "+a.detail,b.title+" "+b.detail);
  }
});

test("a previously verified role loses its direct session link once its terminal exits",()=>{
  const data=fixture();
  const before=byTeam(build(data),"role","tm-a1");
  data.terminals[0].state="exited";
  const after=byTeam(build(data),"role","tm-a1");
  assert.notEqual(before.key,after.key);
  assert.equal(after.args.props.team_target,"feed");
  assert.equal(search(build(data),"编译任务").length,0);
});

test("localize static labels while user provided names and search terms remain intact",()=>{
  const data=fixture();
  data.teams[0].roles[0].status="offline";
  const rows=build({...data,en:true});
  const row=byTeam(search(rows,"开发者"),"role","tm-a1");
  assert.equal(row.title,"开发者");
  assert.equal(row.tag,"Team feed");
  assert.equal(byTeam(rows,"team","tm-a1").tag,"1 role");
});

test("an unverified stale terminal is not borrowed for the role, nor are prompts or command lines indexed",()=>{
  const data=fixture();
  data.teams[0].roles[0].verified_terminal=false;
  data.teams[0].roles[0].prompt="secret_123";
  data.terminals[0].argv=["secret_123"];
  const rows=build(data);
  assert.equal(byTeam(rows,"role","tm-a1").args.props.team_target,"feed");
  assert.equal(search(rows,"编译任务").length,0);
  assert.equal(search(rows,"secret_123").length,0);
});

test("an exact session name ranks before a partial title in the current workspace",()=>{
  const data=splitFixture();
  data.spaces[0].tabs.push(tab("tab-x","补丁复核历史"));
  data.panes.push(pane("sibling","tab-x","t12","历史","补丁复核历史"));
  data.terminals.push(terminal("t12","历史"));
  assert.equal(search(build(data),"补丁复核")[0].args.pane,"pane-two");
});

test("only live children of known parents get a preview, with no circular or duplicate roots",()=>{
  const data=splitFixture();
  data.terminals.push({...terminal("t7","独立子任务"),parent:"t5"},
    {...terminal("t8","嵌套子任务"),parent:"t7"},
    {...terminal("t9","无归属"),parent:"gone"},
    {...terminal("t10","环"),parent:"t11"},{...terminal("t11","环"),parent:"t10"});
  data.terminals.find(x=>x.address==="t6").parent="t5";
  const rows=build(data);
  assert.deepEqual(rows.filter(r=>r.command==="terminal.peek").map(r=>r.args.terminal),["t7","t8"]);
  assert.equal(rows.filter(r=>r.args.pane==="pane-two").length,1);
});
