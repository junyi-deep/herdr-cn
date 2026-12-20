import {div} from "gpui-kit";
import {h_flex} from "gpui-base";
import {cn} from "herdr";
import {button, column, label, text, agentIcon, time} from "./controls.js";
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

export function sourcePickers(view,t,draft,members) {
  const en=t.en, heading=en?"Session source":"会话来源";
  const fresh=en?"New session":"新建会话", resume=en?"Resume":"继续", fork=en?"Fork":"分支";
  return column().gap(5).child(label(t,heading))
    .children(members.map((m,i)=>{
      const id="source-"+i, open=draft.menu===id;
      const key=context(view.scope,m), selection=draft.sourceChoices?.get(i);
      const name=m.display_name || "@"+m.id;
      const identity=m.display_name ? name+" · @"+m.id : name;
      const stale=selection && selection.context!==key;
      const caption=!selection ? fresh : stale ? (en?"Choose again":"重新选择") :
        (selection.mode==="resume" ? resume:fork)+" · "+selection.id.slice(-8);
      const toggle=cx=>{
        if(open) {draft.menu=null;return;}
        draft.menu=id;
        const {agent,cwd,worktree}=m;
        const query={op:"team_sources",...view.scope,member:{agent,cwd,worktree}};
        const list=draft.sourceList={key};
        const read=cx=>{
          if (draft.menu!==id || draft.sourceList!==list || (draft!==view && draft!==view.form)) return;
          try {
            const result=cn(query);
            if (result.ticket) {
              query.ticket=result.ticket;
              cx.timer.after(90,read);
              return;
            }
            draft.sourceList={...result,key};
          } catch(e) {draft.sourceList={key,error:String(e.message ?? e)};}
          cx.notify();
        };
        read(cx);
      };
      const choose=(item,mode)=>{
        if(draft.menu!==id || draft.sourceList?.key!==key) return;
        view.review=null;
        draft.menu=null;
        draft.sourceChoices ??= new Map();
        if (item) draft.sourceChoices.set(i,{id:item.id,agent:m.agent,mode,context:key});
        else draft.sourceChoices.delete(i);
      };
      const tip=heading+" · "+identity+" · "+caption+(selection ? " · "+selection.id:"");
      const trigger=h_flex().w_full().min_w(0).items_center().gap(8)
        .child(agentIcon(m.agent))
        .child(h_flex().flex_1().min_w(0).items_center().gap(6).tooltip(identity)
          .child(text(name,t.foreground).truncate())
          .when(m.display_name && name!==m.id && !view.smallRoles,el=>el.child(label(t,"@"+m.id).max_w("46%").truncate())))
        .child(button(t,id,caption,toggle,open?"on":"plain","chevron-down",tip)
          .px(8).max_w("64%").rounded(8).border_color(open?t.accent:t.border)
          .when(stale,el=>el.text_color(t.blocked)));
      return picker(draft,t,id,trigger,()=>{
        const result=draft.sourceList?.key===key ? draft.sourceList : {};
        const options=result.sources || [];
        const note=result.error || (!result.sources ? t.l("Loading…") :
          !options.length ? (en?"No saved sessions in this folder.":"此目录没有可用的本地会话。") :
          result.unknown ? (en?"A running session cannot be identified. Use a fork.":"当前目录有未识别的运行中会话，仅可分支。"):
          (en?"Resume only after exiting the original CLI. Fork starts a separate copy.":"退出原会话后再继续。分支会创建独立副本。"));
        return column().gap(4)
          .child(button(t,id+"-new",fresh,()=>choose(),selection?"plain":"on","plus")
            .aria_selected(!selection).w_full().justify_start().rounded(8).px(8))
          .child(label(t,note).px(7).py(3).when(result.error,el=>el.text_color(t.blocked)))
          .when(options.length,el=>el.child(column().id(id+"-items").gap(2).h(Math.min(4,options.length)*54-2)
            .overflow_y_scrollbar().mode("hover").children(options.map((item,index)=>{
              const busy=item.busy || [...(draft.sourceChoices ?? [])].some(([other,s])=>
                other!==i && s.agent===m.agent && s.mode==="resume" && s.id===item.id);
              const action=(caption,mode)=>{
                const selected=selection?.id===item.id && selection.mode===mode;
                return button(t,id+"-"+mode+"-"+index,caption,()=>choose(item,mode),
                  selected?"on":"plain",null,caption+" · "+item.id)
                  .aria_selected(selected).px(6).flex_none();
              };
              return h_flex().w_full().min_w(0).h(52).flex_none().items_center().gap(3).px(5).rounded(8)
                .when(selection?.id===item.id,b=>b.bg(t.hover))
                .child(div().flex_1().min_w(0).tooltip(item.id+" · "+time(item.updated))
                  .child(text("…"+item.id.slice(-12),t.foreground,12).font_medium().truncate())
                  .child(label(t,time(item.updated)).truncate()))
                .child(busy ? label(t,en?"In use":"占用中").flex_none():action(resume,"resume"))
                .child(action(fork,"fork"));
            }))));
      },view.narrowRoles?218:view.smallRoles?252:310);
    }));
}
