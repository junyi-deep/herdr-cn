import {div, svg} from "gpui-kit";
import {h_flex} from "gpui-base";
import {cn, run} from "herdr";
import {button, column, label, text, agentIcon, time} from "./controls.js";
import {closeSearch, current, resetCursor, searchMenu, startSearch, toggleDetail} from "./search-picker.js";
import {picker, overrides} from "./members.js";

// A form draft owns the selections. They never become template fields.
function context(scope,m) {
  return JSON.stringify([scope.space,scope.project,m.agent,m.cwd || "",m.worktree || "",m.cli || ""]);
}

export function sourceArgs(view,draft,members) {
  const items=[];
  for (const [i,m] of members.entries()) {
    const item=draft.sourceChoices?.get(i);
    if (!item) continue;
    if (item.context!==context(view.scope,m) || (draft===view && item.member!==m.id)) {
      view.fail(view.t.en ? "The agent or folder changed. Select the session again." : "智能体或目录已变更，请重新选择会话。");
      return null;
    }
    items.push([m.id,{mode:item.mode,id:item.id}]);
  }
  return items.length ? {sources:Object.fromEntries(items)} : {};
}

export function addSourcePicker(view,t,f) {
  const m=f.rows[0], n=m.input;
  return sourcePickers(view,t,f,[{id:n.id.ref.value().trim(),display_name:n.display_name.ref.value().trim(),
    agent:m.agent,cwd:n.cwd.ref.value().trim(),worktree:n.worktree.ref.value().trim(),cli:overrides(m).cli.trim()}]);
}

// Both the per-role dropdown and the assignment board use the same ticket
// protocol. The current request is private to one open panel and agent.
export function connectSources(panel,request,cx) {
  panel.peek=(item,cx)=>{
    const lookup={...request,peek:{id:item.id,key:item.retained}};
    panel.preview=lookup;
    const read=cx=>{
      if (!panel.alive() || panel.preview!==lookup || panel.items[item.index]!==item || !item.retained ||
          !item.search.includes(panel.query)) return;
      try {
        const {terminal,ticket}=cn(lookup);
        if (ticket) {
          lookup.ticket=ticket;
          cx.timer.after(90,read);
          return;
        }
        if (!terminal) throw Error(panel.view.t.en?"Reopen the session list.":"请重新打开会话列表。");
        panel.beforePeek?.();
        run("terminal.peek",{terminal});
      } catch(e) { panel.list.error=String(e.message ?? e); }
      cx.notify();
    };
    read(cx);
  };
  panel.remote=false;
  panel.refresh=cx=>{
    if (!panel.alive()) return;
    panel.remote=!!panel.query;
    lookup(panel,{...request,query:panel.query},cx);
    panel.filter.ref.focus();
  };
  panel.changed=cx=>{
    panel.detail=panel.preview=null;
    if (!panel.remote) return;
    const next=panel.list={};
    panel.items=[];
    cx.timer.after(200,cx=>{
      if (panel.alive() && next===panel.list) lookup(panel,{...request,query:panel.query},cx);
    });
  };
  lookup(panel,request,cx);
}

function lookup(panel,scope,cx) {
  // A ticket can be polled only for its exact original search. Never write
  // it back to the base request used by the next filter change.
  const request={...scope};
  const list = panel.list = {};
  panel.detail = panel.preview = null;
  panel.scroll.scroll_to_item(0);
  panel.items = [];
  panel.cursor = 0;
  const read = cx=>{
    if (!panel.alive() || panel.list!==list) return;
    try {
      const result=cn(request);
      if (result.ticket) {
        request.ticket=result.ticket;
        cx?.timer.after(90,read);
        return;
      }
      panel.remote ||= result.truncated;
      const options=result.sources || [];
      panel.items=options.map((item,index)=>({
        ...item,index,name:item.name?.trim() || "",
        search:[item.name,item.id].join("\n").toLowerCase(),
      }));
      panel.reset();
      Object.assign(list,{loaded:true,unknown:result.unknown,truncated:result.truncated});
      if (result.truncated && (request.query || "")!==panel.query) panel.changed(cx);
    } catch(e) {list.error=String(e.message ?? e);}
    cx?.notify();
  };
  read(cx);
}

function reservedByOthers(draft,index,agent) {
  const selected=new Set();
  if (draft.sourceChoices) for (const [i,choice] of draft.sourceChoices)
    if (i!==index && choice.agent===agent && choice.mode==="resume") selected.add(choice.id);
  return selected;
}

// A role assignment is always a draft. Its identity is checked again by
// sourceArgs at submit, then by the host before resuming the saved UUID.
export function assignSource(view,draft,i,m,item,fork=false) {
  if (draft===view && view.choice?.members[i]!==m) return false;
  if (item && !fork && (item.busy || reservedByOthers(draft,i,m.agent).has(item.id))) return false;
  const previous=draft.sourceChoices?.get(i);
  const next=item ? {id:item.id,name:item.name,member:m.id,agent:m.agent,mode:fork?"fork":"resume",context:context(view.scope,m)} : undefined;
  if (previous?.id===next?.id && previous?.mode===next?.mode && previous?.context===next?.context) return true;
  view.review=null;
  draft.sourceChoices ??= new Map();
  if (next) draft.sourceChoices.set(i,next);
  else draft.sourceChoices.delete(i);
  return true;
}

export function busyHint(t,item) {
  const en=t.en;
  if (!item.busy) return en?"Another role in this form already selected this session.":"本次创建的其他角色已选中此会话。";
  switch (item.busyReason) {
    case "terminal": return en?"Exit the original role terminal, then reopen this list.":"原终端仍在运行。退出原终端后，重新打开列表即可继续。";
    case "reserved": return en?"Another team role owns this session.":"其他小队角色已绑定此会话。";
    case "native": return en?"Exit the original CLI, then reopen this list.":"请先退出占用会话的 CLI，再重新打开列表。";
    default: return en?"Could not confirm the session is free.":"暂时无法确认会话已空闲。";
  }
}

// A long, unbroken native title can exceed the window even as a tooltip.
// A dedicated details action opens the original text in a scrollable field.
// At most 372 UTF-16 units can contribute to the first 186 code points.
export const preview = value => value.length>192 ? [...value.slice(0,372)].slice(0,186).join("")+"…" : value;

export function sessionDetails(t,panel,actions) {
  const item=panel.detail;
  return column().gap(4)
    .child(button(t,"session-details-close",t.en?"Back to sessions":"返回会话列表",()=>{
      panel.detail=null;
      panel.filter.ref.focus();
    },"plain","chevron-left").justify_start())
    .child(column().id("cn-session-details").h(92)
      .overflow_y_scrollbar().mode("hover").gap(3).p(5)
      .child(text(item.name || (t.en?"Untitled session":"未命名会话"),t.foreground).whitespace_normal().flex_none())
      .child(label(t,item.id).whitespace_normal().flex_none())
      .child(label(t,time(item.updated)).flex_none()))
    .child(actions);
}

function openSession(view,t,draft,id,i,m,key,cx) {
  const {agent,cwd,worktree}=m;
  const request={op:"team_sources",...view.scope,member:{agent,cwd,worktree}};
  const panel=startSearch(view,draft,id,[],(item,fork)=>{
    if (!current(panel) || key!==context(view.scope,m)) return;
    if (item && (panel.items[item.index]!==item || !item.search.includes(panel.query))) return;
    if (assignSource(view,draft,i,m,item,fork)) closeSearch(panel);
  });
  panel.key=key;
  // Other choices in this form cannot change without closing the picker.
  // Use a display index and still revalidate the live draft on selection.
  const selected=reservedByOthers(draft,i,agent);
  panel.unavailable=item=>item.busy || selected.has(item.id);
  panel.alive=()=>current(panel) && panel.key===context(view.scope,m);
  panel.scroll=view.filterScroll;
  panel.filter=view.filter;
  panel.reset=()=>resetCursor(panel);
  panel.beforePeek=()=>closeSearch(panel);
  connectSources(panel,request,cx);
}

export function refreshButton(t,id,refresh) {
  const tip=t.en?"Refresh sessions and check availability":"刷新会话列表和占用状态";
  return button(t,id,tip,refresh,"icon").w(30).px(0).flex_none()
    .child(svg("frame/settings/refresh.svg").size(15).flex_none());
}

function sessionMenu(view,t,id,key,selection,fresh,resume,fork) {
  const en=t.en, panel=view.search;
  if (!current(panel) || panel.key!==key)
    return label(t,en?"Reopen the list after changing folders.":"目录或智能体已变更，请重新打开列表。");
  const list=panel.list;
  const note=list.error || (!list.loaded ? t.l("Loading…") :
    !panel.items.length ? (panel.query?t.l("No matches"):en?"No saved sessions in this folder.":"此目录没有已保存的本地会话。") :
    list.unknown ? (en?"Unidentified running session. Fork only.":"存在未识别的运行中会话，仅可分支。") :
    list.truncated ? (en?"First 256 matches. Type to refine.":"显示前 256 项，输入关键词继续筛选。") :
    (en?"Enter to resume · Shift+Enter to fork":"回车继续 · Shift+回车创建独立分支"));
  const controls=h_flex().w_full().min_w(0).items_center().gap(4)
    .child(button(t,id+"-new",fresh,()=>panel.choose(),selection?"plain":"on","plus",
      en?"Start with a new session":"取消存量会话选择，使用新会话")
      .aria_selected(!selection).flex_1().justify_start().rounded(8).px(7))
    .child(refreshButton(t,id+"-refresh",panel.refresh));
  const row=(item,focused,details=false)=>{
    const title=item.name || (en?"Untitled session":"未命名会话");
    const detail=preview(title)+" · "+item.id+" · "+time(item.updated);
    const selected=selection?.id===item.id, locked=panel.unavailable(item);
    const resumed=selected && selection.mode==="resume";
    const badge=locked ? (en?"In use":"占用中") : resume;
    const summary=div().flex_1().min_w(0)
      .child(text(title,locked?t.muted:t.foreground).font_medium().truncate())
      .child(h_flex().items_center().gap(5).min_w(0)
        .when(item.currentWorkspace,b=>b.child(text(en?"Here":"本工作区",t.accent,11).flex_none()))
        .child(label(t,item.id.slice(-8)+" · "+time(item.updated).slice(0,-3)).truncate()));
    const action=locked
      ? h_flex().items_center().gap(4).px(6).tooltip(busyHint(t,item))
      : button(t,id+"-resume-"+item.index,resume,()=>panel.choose(item,false),details?"on":"icon",null,
        resume+" · "+detail).aria_selected(resumed).justify_start().px(6);
    // Only the actions that are available are buttons. A busy title cannot
    // silently change the selection or open a second copy of the session.
    return h_flex().w_full().min_w(0).items_center().gap(2).rounded(8)
      .when(focused,b=>b.bg(t.hover)).when(selected,b=>b.bg(t.selected))
      .child(action.flex_1().min_w(0).h(details?32:46)
        .when(!details,b=>b.child(summary))
        .when(locked || !details,b=>b.child(text(badge,locked?t.muted:t.accent,11.5).flex_none())))
      .when(item.retained,b=>b.child(button(t,id+"-peek-"+item.index,en?"View":"查看",cx=>panel.peek(item,cx),"plain",null,
        (en?"View the original terminal. Exit the CLI to resume.":"查看原终端，退出原 CLI 后可继续。")+" · "+detail).px(4).flex_none()))
      .child(button(t,id+"-fork-"+item.index,fork,()=>panel.choose(item,true),
        selected && selection.mode==="fork"?"on":"plain",null,
        (en?"Fork into a separate session":"继承内容，创建独立分支")+" · "+detail)
        .aria_selected(selected && selection.mode==="fork").px(5).flex_none())
      .when(!details,b=>b.child(button(t,id+"-detail-"+item.index,title,()=>toggleDetail(panel,item),
        "icon","file-text",(en?"Show full title and ID":"查看完整名称和 ID")+" · "+detail).px(4).flex_none()));
  };
  const before=panel.detail ? sessionDetails(t,panel,row(panel.detail,false,true)) : controls;
  const after=label(t,note).px(7).py(3).whitespace_normal().when(list.error,el=>el.text_color(t.blocked));
  return searchMenu(t,panel,en?"Search sessions by name or ID":"搜索会话名称或 ID",row,{before,after,height:50});
}

function sourcePickers(view,t,draft,members) {
  return column().gap(5).child(label(t,t.en?"Session source":"会话来源"))
    .children(members.map((m,i)=>sourceField(view,t,draft,m,i)));
}

function sourceField(view,t,draft,m,i) {
  const en=t.en, heading=en?"Session source":"会话来源";
  const fresh=en?"New session":"新建会话", resume=en?"Resume":"继续", fork=en?"Fork":"分支";
  const id="source-"+i, open=draft.menu===id;
  const key=context(view.scope,m), selection=draft.sourceChoices?.get(i);
  const name=m.display_name || "@"+m.id;
  const identity=m.display_name ? name+" · @"+m.id : name;
  const stale=selection && selection.context!==key;
  const caption=!selection ? fresh : stale ? (en?"Choose again":"重新选择") :
    (selection.mode==="resume" ? resume:fork)+" · "+(selection.name || "…"+selection.id.slice(-8));
  const toggle=cx=>{
    if (key!==context(view.scope,m)) return;
    if(open) {closeSearch(view.search);return;}
    openSession(view,t,draft,id,i,m,key,cx);
    if (draft.menu===id && current(view.search)) {
      view.search.above=draft.sourceEdge?.id===id ? draft.sourceEdge.above : true;
      draft.sourceEdge=null;
    }
  };
  const tip=heading+" · "+identity+" · "+preview(caption)+(selection ? " · "+selection.id:"");
  const stacked=view.smallRoles;
  const trigger=button(t,id,caption,toggle,"icon",null,tip)
    .h(36).w_full().justify_start().px(9).border_color(open?t.accent:t.input)
    .on_mouse_up("left",e=>{
      const height=globalThis.window?.viewport_size?.().height;
      if (height && e.bounds) draft.sourceEdge={id,above:e.bounds.y+e.bounds.height/2>height/2};
    })
    .child(text(caption,stale?t.blocked:t.foreground).flex_1().truncate())
    .when(selection?.name && !stale && !view.narrowRoles,el=>el.child(label(t,selection.id.slice(-8)).flex_none()))
    .child(svg("mods/workspace-chrome/chevron-down.svg").size(14).flex_none());
  const measured=draft[id+"-width"]/(t.zoom || 1);
  const width=Math.min(460,Math.max(view.narrowRoles?240:278,measured || 0));
  const popup=picker(draft,t,id,div().w_full().min_w(0).child(trigger),
    ()=>sessionMenu(view,t,id,key,selection,fresh,resume,fork),width,open && view.search?.above);
  return h_flex().w_full().min_w(0).items_center().gap(8)
    .when(stacked,el=>el.flex_col().gap(4))
    .child(h_flex().min_w(0).items_center().gap(6).tooltip(identity)
      .when(stacked,el=>el.w_full()).when(!stacked,el=>el.w("30%").max_w(168).flex_none())
      .child(agentIcon(m.agent))
      .child(text(name,t.foreground).truncate())
      .when(m.display_name && name!==m.id && !stacked,el=>el.child(label(t,"@"+m.id).max_w("42%").truncate())))
    .child(div().min_w(0).when(stacked,el=>el.w_full()).when(!stacked,el=>el.flex_1())
      .child(popup));
}
