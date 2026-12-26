// The board owns only ephemeral search, gesture and undo state. Each change
// goes through the dropdown's assignment path; only team_create starts a CLI.
import { div, svg } from "gpui-kit";
import { h_flex, Input, ScrollHandle } from "gpui-base";
import { agentName, button, column, fields, label, text, time } from "./controls.js";
import { teamAssets } from "./identity.js";
import { increments, pageSize, pageWindow, searchItems } from "./list-model.js";
import { pager } from "./pagination.js";
import { avatar } from "./portraits.js";
import { creationOrigin } from "./workspace-scope.js";
import { swapLaunchDraft } from "./launch-args.js";
import { assignSource, busyHint, connectSources, preview, refreshButton, sessionDetails } from "./session-sources.js";

const nameOf=m=>m.display_name || "@"+m.id;
const titleOf=(t,item)=>item.name || (t.en?"Untitled session":"未命名会话");
const modeOf=(t,fork)=>fork?(t.en?"Fork":"分支"):(t.en?"Resume":"继续");
const results=b=>searchItems(b.items,b.query);
const inside=(p,r)=>p && r && p.x>=r.x && p.y>=r.y && p.x<r.x+r.width && p.y<r.y+r.height;
const same=(x,y)=>x?.item===y.item && x.fork===y.fork;

function reservations(b) {
  const used=new Map();
  for (const [i,choice] of b.view.sourceChoices || [])
    if (choice.agent===b.agent && choice.mode==="resume") used.set(choice.id,i);
  return used;
}

function valid(b,pick) {
  if (!pick || !b.alive() || b.view.menu) return false;
  const {item,fork}=pick;
  return b.items[item.index]===item && item.search.includes(b.query) &&
    (fork || (!item.busy && !reservations(b).has(item.id)));
}

function jump(b,index) {
  b.cursor=pageWindow(results(b).length,index).index;
  b.scroll.scroll_to_item(b.cursor%pageSize);
}

function select(b,pick) {
  if (!valid(b,pick)) return;
  b.selected=same(b.selected,pick)?null:pick;
  b.note="";
}

function switchAgent(b,agent,cx,focus=true) {
  if (!b.alive() || !b.agents.includes(agent)) return;
  b.cancel();
  b.detail=b.preview=null;
  b.agent=agent;
  b.query="";
  if (b.filter.ref.value()) b.filter.ref.set_value("");
  if (!b.origin) {
    b.items=[];
    b.list={};
    return;
  }
  connectSources(b,{op:"team_sources",...b.scope,origin:b.origin,member:{agent,cwd:"",worktree:""}},cx);
  if (focus) b.filter.ref.focus();
}

export function initBatch(view,cx,origin) {
  const {choice,scope,t}=view;
  const {filter}=fields({filter:""},[],{filter:t.en?"Search name or ID":"搜索会话名称或 ID"});
  const b=view.batch={view,scope,origin,choice,filter,items:[],query:"",cursor:0,
    agents:["claude","codex"],original:(view.template || choice).members.slice(),
    scroll:ScrollHandle.new(),roles:ScrollHandle.new()};
  b.alive=()=>view.batch===b && view.scope===b.scope && view.choice===choice && !view.created;
  b.cancel=()=>{b.drag=b.selected=b.preview=null;b.note="";};
  b.beforePeek=b.cancel;
  b.close=()=>{
    if (view.batch!==b) return;
    b.cancel();
    view.batch=null;
    filter.ref.release();
    b.scroll.release?.();
    b.roles.release?.();
  };
  b.retarget=cx=>{
    b.scope=view.scope;
    b.origin=creationOrigin(view);
    b.undo=null;
    switchAgent(b,b.agent,cx,false);
  };
  b.reset=()=>{
    const used=reservations(b);
    jump(b,results(b).findIndex(item=>!item.busy && !used.has(item.id)));
  };
  filter.ref.on("change",(_e,cx)=>{
    if (!b.alive() || !b.origin) return;
    const query=filter.ref.value().trim().toLowerCase();
    if (query===b.query) return;
    b.cancel();
    b.query=query;
    b.changed(cx);
    b.reset();
    cx.notify();
  });
  filter.ref.on("submit",(e,cx)=>{
    const item=results(b)[b.cursor];
    if (item) select(b,{item,fork:!!e.shift});
    cx.notify();
  });
  switchAgent(b,choice.members[0].agent,cx,false);
}

export function backBatch(view) {
  const b=view.batch;
  if (!b) return false;
  if (b.drag || b.selected) b.cancel();
  else if (b.detail) b.detail=null;
  else if (b.query) b.filter.ref.set_value("");
  else view.handle.focus();
  return true;
}

// Switching agents changes the launch profile and the source together.
// Keep the members array shared with the launch editor, replacing only
// the affected row so callbacks captured from the old row go stale.
function replaceRole(b,i,m,agent,pick) {
  const v=b.view;
  if (!b.alive() || b.choice.members[i]!==m || v.menu || creationOrigin(v)!==b.origin) return false;
  const changed=m.agent!==agent;
  if (changed && v.launchDraft?.edit) {
    b.cancel();
    v.fail(v.t.en?"Apply or cancel the pending argument edit first.":"请先应用或取消正在编辑的启动参数。");
    return false;
  }
  const original=b.original[i], previous=v.sourceChoices?.get(i);
  const next=!changed?m:agent===original.agent?{...original}:{...original,agent,cli:"",args:[]};
  b.choice.members[i]=next;
  if (!assignSource(v,v,i,next,pick?.item,pick?.fork)) {
    b.choice.members[i]=m;
    return false;
  }
  b.cancel();
  const source=v.sourceChoices?.get(i);
  if (changed) swapLaunchDraft(v,m.id);
  if (changed || source!==previous) {
    b.undo={i,member:next,oldMember:m,previous,source};
    v.review=null;
    v.error="";
  }
  return true;
}

function undo(b,step) {
  const v=b.view;
  if (!b.alive() || step!==b.undo || b.choice.members[step.i]!==step.member ||
      v.sourceChoices?.get(step.i)!==step.source || creationOrigin(v)!==b.origin) return;
  if (step.oldMember!==step.member) {
    if (v.launchDraft?.edit)
      return v.fail(v.t.en?"Apply or cancel the pending argument edit first.":"请先应用或取消正在编辑的启动参数。");
    swapLaunchDraft(v,step.member.id);
    b.choice.members[step.i]=step.oldMember;
  }
  b.cancel();
  b.undo=v.review=null;
  if (step.previous) v.sourceChoices.set(step.i,step.previous);
  else v.sourceChoices?.delete(step.i);
  b.note=v.t.en?"Last change undone.":"已撤销上一步。";
}

function bind(b,pick,m,i) {
  if (!valid(b,pick)) return;
  const replaced=b.view.sourceChoices?.has(i);
  if (!replaceRole(b,i,m,b.agent,pick)) return;
  const t=b.view.t;
  b.note=nameOf(m)+" · "+agentName(b.agent)+" · "+modeOf(t,pick.fork)+" · "+preview(titleOf(t,pick.item))+
    (replaced?(t.en?" · Replaced":" · 已替换"):"");
}

// GPUI delivers window observation before the hovered row. Recheck both
// the last hit rect and scroll offsets on release; never use the nearest row.
function offsets(b) {
  return [b.roles.offset().y,b.view.scroll.offset().y];
}
function track(b,e,cx) {
  const d=b.drag;
  if (!d) return;
  if (e.pressed_button!=="left") {b.cancel();cx.notify();return;}
  const p=e.position;
  if (!d.moved && p && Math.hypot(p.x-d.start.x,p.y-d.start.y)>=4) {
    d.moved=true;
    b.selected=null;
    cx.notify();
  }
  if (d.hit && !inside(p,d.hit.bounds)) {d.hit=null;cx.notify();}
  return d.moved && d;
}

function end(b,{position},cx) {
  const d=b.drag;
  b.drag=null;
  if (!d?.moved) return;
  // Returning to the source can also produce a native click.
  b.ignoreClick=d.pick;
  const hit=d.hit;
  if (hit && inside(position,hit.bounds) && offsets(b).every((y,i)=>y===hit.scroll[i]))
    bind(b,d.pick,hit.member,hit.i);
  cx.notify();
}

function sourceButton(t,b,item,fork,detail) {
  const pick={item,fork}, mode=modeOf(t,fork);
  const selected=same(b.drag?.moved?b.drag.pick:b.selected,pick);
  return button(t,"batch-"+(fork?"fork-":"resume-")+item.index,mode,()=>{
    if (same(b.ignoreClick,pick)) {b.ignoreClick=null;return;}
    select(b,pick);
  },fork?"plain":"icon",null,mode+" · "+detail+(t.en?" · Drag or select, then choose a role":" · 拖到角色，或选中后点击角色"))
    .aria_selected(selected).cursor_grab().rounded(7).px(6)
    .when(selected,el=>el.bg(t.selected).border_color(t.accent))
    .on_mouse_down("left",(e,cx)=>{
      if (!valid(b,pick) || !e.position) return;
      b.ignoreClick=null;
      b.drag={pick,start:e.position};
      cx.stop_propagation();
    }).on_key_down(()=>{b.ignoreClick=null;});
}

function sourceRow(t,b,item,used,focused) {
  const title=titleOf(t,item), owner=b.choice.members[used.get(item.id)];
  const locked=item.busy || !!owner;
  const info=item.id.slice(-8)+" · "+time(item.updated).slice(5,-3);
  const detail=preview(title)+" · "+item.id+" · "+time(item.updated);
  const caption=owner?(t.en?"Assigned to ":"已分配给 ")+nameOf(owner):
    locked?(t.en?"In use":"占用中"):item.currentWorkspace?(t.en?"Here":"本工作区"):"";
  const main=locked ? h_flex().items_center().gap(6).px(6).tooltip(detail+" · "+busyHint(t,item)) :
    sourceButton(t,b,item,false,detail).justify_start();
  return h_flex().w_full().min_w(0).items_center().gap(3).h(53).flex_none().rounded(8)
    .when(focused,el=>el.bg(t.hover))
    .child(main.h(49).flex_1().min_w(0)
      .child(svg(teamAssets+"grip.svg").size(14).flex_none().text_color(locked?t.input:t.dim))
      .child(div().min_w(0).flex_1()
        .child(text(title,locked?t.muted:t.foreground,13).font_medium().truncate())
        .child(h_flex().min_w(0).items_center().gap(6)
          .when(!!caption,el=>el.child(text(caption,locked?t.muted:t.accent,11).max_w("50%").truncate()))
          .child(label(t,info).truncate()))))
    .when(item.retained,el=>el.child(button(t,"batch-peek-"+item.index,t.en?"View":"查看",cx=>b.peek(item,cx),
      "plain",null,(t.en?"View original terminal":"查看原终端")+" · "+detail).px(4).flex_none()))
    .when(!b.detail,el=>el.child(button(t,"batch-detail-"+item.index,title,()=>{
      if (b.alive() && b.items[item.index]===item && item.search.includes(b.query)) {
        b.cancel();
        b.cursor=results(b).indexOf(item);
        b.detail=item;
      }
    },"icon","file-text",(t.en?"Show full title and ID":"查看完整名称和 ID")+" · "+detail).w(24).px(0).flex_none()))
    .child(sourceButton(t,b,item,true,detail).text_color(t.accent).flex_none());
}

function searchBox(t,b) {
  const {scope,list}=b;
  const move=(key,cx)=>{
    if (!b.alive() || b.view.menu || b.scope!==scope) return;
    if (key==="escape") backBatch(b.view);
    else if (b.detail) b.detail=null;
    else jump(b,b.cursor+increments[key]);
    cx.stop_propagation();
    cx.notify();
  };
  let box=h_flex().key_context("HerdrSearch").w_full().min_w(0).items_center().gap(5)
    .on_key_down((e,cx)=>{if (e.key==="escape" || Object.hasOwn(increments,e.key)) move(e.key,cx);});
  for (const key of [...Object.keys(increments),"escape"])
    box=box.on_action("herdr_search_"+key,(_e,cx)=>move(key,cx));
  return box.child(h_flex().min_w(0).flex_1().items_center().px(8).gap(5).rounded(8).border_1()
    .border_color(b.filter.active?t.accent:t.input)
    .child(svg("mods/workspace-chrome/search.svg").size(14).text_color(t.muted).flex_none())
    .child(Input.new(b.filter.ref).h(32).flex_1().min_w(0).text_size(12.5).text_color(t.foreground)
      .accessibility_label(t.en?"Search sessions by name or ID":"搜索会话名称或 ID")))
    .child(refreshButton(t,"batch-refresh",cx=>{
      if (!b.alive() || b.scope!==scope || b.list!==list || creationOrigin(b.view)!==b.origin) return;
      b.cancel();
      b.refresh(cx);
    }));
}

function sourceList(t,b,height) {
  const {en}=t, list=b.list, used=reservations(b);
  const matches=results(b), page=pageWindow(matches.length,b.cursor);
  const empty=!b.origin?t.l(b.scope.project?"The workspace is unavailable.":"Choose a working directory first."):list.error || (!list.loaded?t.l("Loading…"):!matches.length?
    (b.query?t.l("No matches"):en?"No saved sessions here. Switch workspaces or start a new session.":
      "此目录暂无已保存的会话。可切换工作区或使用新会话。"):"");
  return column().gap(5)
    .child(h_flex().items_center().min_w(0).gap(5).h(30)
      .children(b.agents.map(agent=>
        button(t,"batch-agent-"+agent,agentName(agent),cx=>{
          if (agent!==b.agent) switchAgent(b,agent,cx);
          else if (b.origin && b.alive()) b.filter.ref.focus();
        },b.agent===agent?"on":"plain",agent,agentName(agent)+(en?" · Show native sessions":" · 显示原生会话"))
          .aria_selected(agent===b.agent).px(7).min_w(0)))
      .when(list.loaded && !b.view.smallRoles,el=>el.child(label(t,String(matches.length)+(list.truncated?"+":"")).flex_none())))
    .when(!!b.origin,el=>el.child(searchBox(t,b)))
    .when(!!empty,el=>el.child(text(empty,list.error?t.blocked:t.muted).whitespace_normal().p(8)))
    .when(!empty && !!b.detail,el=>el.child(sessionDetails(t,b,sourceRow(t,b,b.detail,used,false))))
    .when(!empty && !b.detail,el=>el.child(column().id("cn-batch-sessions").gap(0)
      .h(Math.min(height,53*(page.end-page.start))).overflow_y_scrollbar().mode("hover").track_scroll(b.scroll)
      .children(matches.slice(page.start,page.end).map((item,i)=>sourceRow(t,b,item,used,b.filter.active && i+page.start===b.cursor)))))
    .when(!b.detail && page.count>pageSize,el=>el.child(pager(t,"batch",page,index=>{if (b.alive()) jump(b,index);})))
    .when(list.truncated,el=>el.child(label(t,en?"First 256 matches. Type to refine.":"仅显示前 256 项，输入关键词继续筛选。")))
    .when(list.unknown,el=>el.child(label(t,en?"Unidentified session. Fork only.":"存在未识别的活动会话，仅可分支。")));
}

function roleRow(t,b,m,i) {
  const v=b.view, choice=v.sourceChoices?.get(i), name=nameOf(m);
  const pick=b.drag?.moved?b.drag.pick:b.selected;
  const hot=b.drag?.hit?.i===i;
  const show=hot?pick.item:choice;
  const mode=hot?modeOf(t,pick.fork):choice?modeOf(t,choice.mode==="fork"):"";
  const fresh=t.en?"New session":"新建会话";
  const caption=show?mode+" · "+titleOf(t,show):fresh;
  const tip=name+" · @"+m.id+" · "+agentName(m.agent)+" · "+preview(caption)+(show?" · "+show.id:"");
  const apply=cx=>{
    if (!b.alive() || b.drag || b.choice.members[i]!==m) return;
    if (b.selected) return bind(b,b.selected,m,i);
    if (b.agent!==m.agent) switchAgent(b,m.agent,cx);
    else if (b.origin) b.filter.ref.focus();
    b.note=t.en?"Choose a session, then click a role.":"先选择会话，再点击要绑定的角色。";
  };
  const agent=hot?b.agent:m.agent, other=m.agent==="claude"?"codex":"claude";
  const switchTip=name+" · "+agentName(m.agent)+(t.en?" · Switch to ":" · 切换为 ")+agentName(other)+
    (choice?(t.en?" and clear this binding":"，并解除当前绑定"):"");
  const flip=cx=>{
    if (v.sourceChoices?.get(i)!==choice || !replaceRole(b,i,m,other)) return;
    if (b.agent!==other) switchAgent(b,other,cx);
    b.note=name+" · "+agentName(other)+" · "+fresh;
  };
  const hover=(e,cx)=>{
    const drag=track(b,e,cx);
    if (!drag || !e.bounds || v.menu || b.choice.members[i]!==m) return;
    const previous=drag.hit;
    drag.hit={i,member:m,bounds:e.bounds,scroll:offsets(b)};
    if (previous?.i!==i) cx.notify();
  };
  return h_flex().items_center().min_w(0).w_full().gap(3).pr(6).h(59).flex_none().rounded(9)
    .border_1().border_color(hot?t.accent:t.border).when(hot,el=>el.bg(t.selected))
    .on_mouse_move(hover)
    .child(button(t,"batch-target-"+i,caption,apply,"icon",null,tip+" · "+(pick?
      (t.en?"Assign selected session":"绑定选中的会话")+" · "+agentName(b.agent):
      (t.en?"Search sessions for this agent":"搜索此智能体的会话")))
      .flex_1().min_w(0).h(55).px(7).justify_start().on_mouse_move(hover)
      .when(!v.narrowRoles,el=>el.child(avatar(t,m,27)))
      .child(div().flex_1().min_w(0)
        .child(h_flex().items_center().gap(5).min_w(0)
          .child(text(name,t.foreground,13).font_semibold().truncate())
          .when(!!m.display_name && !v.smallRoles,el=>el.child(label(t,"@"+m.id).truncate())))
        .child(h_flex().min_w(0).items_center().gap(4)
          .child(text(caption,show?t.accent:t.muted,11.5).truncate())
          .when(!!show && !v.smallRoles,el=>el.child(label(t,show.id.slice(-8)).flex_none())))))
    .when(!!choice,el=>el.child(button(t,"batch-clear-"+i,fresh,()=>{
      if (v.sourceChoices?.get(i)===choice && replaceRole(b,i,m,m.agent))
        b.note=name+" · "+agentName(m.agent)+" · "+fresh;
    },"icon","x",name+" · "+(t.en?"Clear and start a new session":"解除绑定，改用新会话")).w(25).px(0).flex_none()))
    .child(button(t,"batch-role-agent-"+i,agentName(agent),flip,v.smallRoles?"icon":"plain",agent,switchTip)
      .bg(hot?t.surface:t.hover).rounded(7).gap(5).px(7).flex_none()
      .child(svg(teamAssets+"swap.svg").size(13).text_color(hot?t.accent:t.muted).flex_none()));
}

function roleList(t,b,height) {
  const v=b.view, members=b.choice.members, step=b.undo;
  const count=(v.sourceChoices?.size || 0)+" / "+members.length;
  return column().gap(6)
    .child(h_flex().min_w(0).items_center().h(30).gap(7)
      .child(text(t.en?"Roles":"小队角色",t.foreground).font_semibold().truncate())
      .child(label(t,(t.en?"Bound ":"已绑定 ")+count).flex_1().truncate())
      .when(!!step,el=>el.child(button(t,"batch-undo",t.en?"Undo":"撤销",()=>undo(b,step),"plain",null,
        t.en?"Undo last role or session change":"撤销上一次智能体或会话变更").px(6).text_color(t.accent).flex_none())))
    .child(column().gap(6).id("cn-batch-roles").h(Math.min(height+42,65*members.length-6))
      .overflow_y_scrollbar().mode("hover").track_scroll(b.roles)
      .children(members.map((m,i)=>roleRow(t,b,m,i))));
}

export function batchBoard(view,t) {
  const b=view.batch, pick=b.drag?.moved?b.drag.pick:b.selected;
  const tip=pick?(agentName(b.agent)+" · "+modeOf(t,pick.fork)+" · "+preview(titleOf(t,pick.item))+" · "+
    (b.drag?.hit?(t.en?"Release to bind":"松开绑定"):(t.en?"Choose a role":"请选择角色"))):
    b.note || (t.en?"Drag a session to a role to switch its agent and resume. Drag Fork to start a separate session.":
      "拖动会话或「分支」到角色，智能体会自动切换。也可以依次点击会话和角色。");
  const height=view.wide?212:159;
  const wrap=part=>div().min_w(0).when(view.wide,el=>el.flex_1()).when(!view.wide,el=>el.w_full().flex_none()).child(part);
  return column().id("cn-batch-board").gap(9).rounded(12).p(10).border_1().border_color(t.border).bg(t.surface)
    .on_window_mouse_move((e,cx)=>track(b,e,cx)).on_window_mouse_up("left",(e,cx)=>end(b,e,cx))
    .child(h_flex().w_full().min_w(0).items_start().gap(14).when(!view.wide,el=>el.flex_col())
      .child(wrap(sourceList(t,b,height))).child(wrap(roleList(t,b,height))))
    .child(text(tip,pick?t.accent:t.muted,11.5).min_w(0).truncate().tooltip(tip));
}
