import {h_flex} from "gpui-base";
import {cn, run} from "herdr";
import {button, column, label, text, agentIcon, time} from "./controls.js";
import {creationOrigin} from "./workspaces.js";
import {closeSearch, current, searchMenu, startSearch, toggleDetail} from "./search-picker.js";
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
    if (item.context!==context(view.scope,m)) {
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

// The native index is capped per response. Search it again only when the
// first result was truncated, keeping late replies bound to one panel.
function lookup(panel,scope,cx) {
  // A ticket can be polled only for its exact original search. Never write
  // it back to the base request used by the next filter change.
  const request={...scope};
  const list = panel.list = {};
  panel.items = [];
  panel.cursor = 0;
  const read = cx=>{
    if (!current(panel) || panel.list!==list) return;
    try {
      const result=cn(request);
      if (result.ticket) {
        request.ticket=result.ticket;
        cx.timer.after(90,read);
        return;
      }
      panel.remote ||= result.truncated;
      const options=result.sources || [];
      panel.items=options.map((item,index)=>({
        ...item,index,name:item.name?.trim() || "",
        search:[item.name,item.id].join("\n").toLowerCase(),
      }));
      Object.assign(list,{loaded:true,unknown:result.unknown,truncated:result.truncated});
      if (result.truncated && (request.query || "")!==panel.query) panel.changed(cx);
    } catch(e) {list.error=String(e.message ?? e);}
    cx.notify();
  };
  read(cx);
}

function busy(draft,index,agent,item) {
  return item.busy || [...(draft.sourceChoices ?? [])].some(([i,choice])=>
    i!==index && choice.agent===agent && choice.mode==="resume" && choice.id===item.id);
}

function busyHint(t,item) {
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
// The title button opens the entire original text in a scrollable field.
const preview = value => value.length>192 ? [...value].slice(0,186).join("")+"…" : value;

function sessionDetails(t,panel) {
  const item=panel.detail;
  return h_flex().w_full().min_w(0).gap(4).items_start()
    .child(column().id("cn-session-details").flex_1().min_w(0).h(92)
      .overflow_y_scrollbar().mode("hover").gap(3).p(5)
      .child(text(item.name,t.foreground).whitespace_normal().flex_none())
      .child(label(t,item.id).whitespace_normal().flex_none()))
    .child(button(t,"session-details-close",t.l("Close"),()=>{
      panel.detail=null;
      panel.view.filter.ref.focus();
    },"icon","x",t.en?"Close session details":"关闭会话详情"));
}

function openSession(view,t,draft,id,i,m,key,cx) {
  const creating=draft===view;
  const origin=creating && creationOrigin(view);
  if (creating && !origin) return view.fail(view.scope.project ? "The workspace is unavailable." : "Choose a working directory first.");
  const {agent,cwd,worktree}=m;
  const request={op:"team_sources",...view.scope,...(creating?{origin}:{}),
    member:creating ? {agent,cwd:"",worktree:""} : {agent,cwd,worktree}};
  const panel=startSearch(view,draft,id,[],(item,fork)=>{
    if (!current(panel) || key!==context(view.scope,m)) return;
    if (item && (panel.items[item.index]!==item || !item.search.includes(panel.query) ||
        (!fork && busy(draft,i,agent,item)))) return;
    view.review=null;
    closeSearch(panel);
    draft.sourceChoices ??= new Map();
    if (item) draft.sourceChoices.set(i,{id:item.id,name:item.name,agent,mode:fork?"fork":"resume",context:key});
    else draft.sourceChoices.delete(i);
  });
  panel.key=key;
  panel.peek=(item,cx)=>{
    const lookup={...request,peek:{id:item.id,key:item.retained}};
    panel.preview=lookup;
    const read=cx=>{
      if (!current(panel) || panel.preview!==lookup || panel.items[item.index]!==item || !item.retained ||
          key!==context(view.scope,m) || !item.search.includes(panel.query)) return;
      try {
        const {terminal,ticket}=cn(lookup);
        if (ticket) {
          lookup.ticket=ticket;
          cx.timer.after(90,read);
          return;
        }
        if (!terminal) throw Error(t.en?"Reopen the session list.":"请重新打开会话列表。");
        closeSearch(panel);
        run("terminal.peek",{terminal});
      } catch(e) { panel.list.error=String(e.message ?? e); }
      cx.notify();
    };
    read(cx);
  };
  panel.changed=cx=>{
    panel.preview=null;
    if (!panel.remote) return;
    const next=panel.list={};
    panel.items=[];
    cx.timer.after(200,cx=>{
      if (current(panel) && next===panel.list) lookup(panel,{...request,query:panel.query},cx);
    });
  };
  lookup(panel,request,cx);
}

export function sourcePickers(view,t,draft,members) {
  const en=t.en, heading=en?"Session source":"会话来源";
  const fresh=en?"New session":"新建会话", resume=en?"Resume":"继续", fork=en?"Fork":"分支";
  const prompt=en?"Search sessions by name or ID":"搜索会话名称或 ID";
  return column().gap(5).child(label(t,heading))
    .children(members.map((m,i)=>{
      const id="source-"+i, open=draft.menu===id;
      const key=context(view.scope,m), selection=draft.sourceChoices?.get(i);
      const name=m.display_name || "@"+m.id;
      const identity=m.display_name ? name+" · @"+m.id : name;
      const stale=selection && selection.context!==key;
      const caption=!selection ? fresh : stale ? (en?"Choose again":"重新选择") :
        (selection.mode==="resume" ? resume:fork)+" · "+(selection.name || "…"+selection.id.slice(-8));
      const toggle=cx=>{
        if(open) {closeSearch(view.search);return;}
        openSession(view,t,draft,id,i,m,key,cx);
      };
      const tip=heading+" · "+identity+" · "+preview(caption)+(selection ? " · "+selection.id:"");
      const stacked=view.smallRoles && selection && !stale;
      const trigger=h_flex().w_full().min_w(0).items_center().gap(8)
        .when(stacked,el=>el.flex_col().gap(4))
        .child(h_flex().min_w(0).items_center().gap(8).when(stacked,el=>el.w_full()).when(!stacked,el=>el.flex_1())
        .child(agentIcon(m.agent))
        .child(h_flex().flex_1().min_w(0).items_center().gap(6).tooltip(identity)
          .child(text(name,t.foreground).truncate())
          .when(m.display_name && name!==m.id && !view.smallRoles,el=>el.child(label(t,"@"+m.id).max_w("46%").truncate()))))
        .child(button(t,id,caption,toggle,open?"on":"plain","chevron-down",tip)
          .px(8).when(stacked,el=>el.w_full().justify_start()).when(!stacked,el=>el.max_w("64%"))
          .rounded(8).border_color(open?t.accent:t.border)
          .when(selection?.name && !stale && !view.narrowRoles,el=>el.child(label(t,selection.id.slice(-8)).flex_none()))
          .when(stale,el=>el.text_color(t.blocked)));
      return picker(draft,t,id,trigger,()=>{
        const panel=view.search;
        if (!current(panel) || panel.key!==key)
          return label(t,en?"Reopen the list after changing folders.":"目录或智能体已变更，请重新打开列表。");
        const list=panel.list;
        const note=list.error || (!list.loaded ? t.l("Loading…") :
          !panel.items.length ? (panel.query?t.l("No matches"):en?"No saved sessions in this folder.":"此目录没有可用的本地会话。") :
          list.unknown ? (en?"Unidentified running session. Fork only.":"存在未识别的运行中会话，仅可分支。") :
          list.truncated ? (en?"Latest 256 matches. Type to refine.":"显示最近 256 项，输入关键词继续筛选。") :
          (en?"Enter to resume · Shift+Enter to fork":"回车继续 · Shift+回车创建独立分支"));
        const before=panel.detail ? sessionDetails(t,panel) : button(t,id+"-new",fresh,()=>panel.choose(),selection?"plain":"on","plus")
          .aria_selected(!selection).w_full().justify_start().rounded(8).px(8);
        const after=label(t,note).px(7).py(3).whitespace_normal().when(list.error,el=>el.text_color(t.blocked));
        return searchMenu(t,panel,prompt,(item,focused)=>{
          const title=item.name || (en?"Untitled session":"未命名会话");
          const detail=preview(title)+" · "+item.id+" · "+time(item.updated);
          const action=(caption,mode)=>{
            const selected=selection?.id===item.id && selection.mode===mode;
            return button(t,id+"-"+mode+"-"+item.index,caption,()=>panel.choose(item,mode==="fork"),
              selected?"on":"plain",null,caption+" · "+detail)
              .aria_selected(selected).px(6).flex_none();
          };
          return h_flex().id(id+"-row-"+item.id).w_full().min_w(0).items_center().gap(3).px(5).rounded(8)
            .when(focused,b=>b.bg(t.hover)).when(selection?.id===item.id,b=>b.bg(t.selected))
            .child(button(t,id+"-detail-"+item.index,title,()=>toggleDetail(panel,item),
              "icon",null,(en?"Show full title and ID":"查看完整名称和 ID")+" · "+detail)
              .flex_1().flex_col().gap(0).h(46).px(0).items_start()
              .child(text(title,t.foreground,12.5).font_medium().truncate())
              .child(label(t,item.id.slice(-8)+" · "+time(item.updated)).truncate()))
            .child(item.retained ? button(t,id+"-peek-"+item.index,en?"View":"查看",cx=>panel.peek(item,cx),"plain",null,
              (en?"View the running terminal from the deleted team. Exit the CLI to resume.":"查看已删除小队仍占用此会话的终端。退出原 CLI 后可继续。")+" · "+detail).px(6).flex_none()
              : busy(draft,i,m.agent,item) ? label(t,en?"In use":"占用中").tooltip(busyHint(t,item)).flex_none():action(resume,"resume"))
            .child(action(fork,"fork"));
        },{before,after,height:50});
      },view.narrowRoles?258:view.smallRoles?316:410);
    }));
}
