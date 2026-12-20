import { cn, openOverlay } from "herdr";
import { h_flex, v_flex } from "gpui-base";
import { actions, column, row, title, text, fields, field, button } from "./controls.js";
import { avatar } from "./portraits.js";
import { currentPermission } from "./permissions.js";
import { layoutOf } from "./team-layout.js";

const captions={
  rename:["Rename role","重命名角色"],remove:["Remove role","删除角色"],
  online:["Bring online","上线"],offline:["Take offline","下线"],close:["Close pane","关闭窗格"],
};
const stopped=r=>["offline","exited","failed"].includes(r.status);
const same=(a,b)=>JSON.stringify(a)===JSON.stringify(b);
const caption=(t,action)=>captions[action][t.en?0:1];
const canStop=r=>!!r.terminal && ["idle","done","unreported"].includes(r.status);

export const roleActions={
  roleControls(t,r,action){
    const tool=(op,icon)=>action(op+"-"+r.member,caption(t,op),icon,()=>{
      const role=this.role(r.member);
      if(!r.owner || role.owner!==r.owner || role.status!==r.status || role.terminal!==r.terminal)
        return this.fail("Role changed. Reopen the editor.");
      openOverlay({mod:"herdr-cn",kind:"dialog",frame:"none",modal:true,width:420,props:{
        page:"role-action",action:op,...this.scope,team:this.current,member:r.member,owner:r.owner}});
    },caption(t,op)+" · @"+r.member);
    return row().gap(0).flex_none()
      .when(stopped(r),el=>el.child(tool("online","play").text_color(t.done)))
      .when(!stopped(r),el=>el.child(tool("offline","power")))
      .when(!r.closed,el=>el.child(tool("close","x")))
      .child(tool("remove","trash"));
  },

  initRoleAction(){
    const {team:id,member,owner,action}=this.options;
    if(!Object.hasOwn(captions,action) || !owner) return this.fail("Role changed. Reopen the editor.");
    try {
      this.data=cn({op:"team_snapshot",...this.scope,id,size:1});
      const role=this.role(member);
      if (this.data.team.id!==id || role.owner!==owner) return this.fail("Role changed. Reopen the editor.");
      this.reviewed=role;
      const shell=cn({op:"team_views"}).find(v=>v.id===id && v.space===this.scope.space &&
        v.project===this.scope.project)?.shells?.[member];
      if(shell?.owner===owner) this.reviewedShell=shell.terminal;
      if (action==="rename") {
        const p=this.data.team.crew.members.find(m=>m.id===member);
        this.edit={input:fields({display_name:p.display_name || p.id})};
        const input=this.edit.input.display_name.ref;
        input.focus();
        input.set_selected_range({start:0,end:input.value().length});
        input.on("submit",(_e,cx)=>{this.confirmRoleAction();cx.notify()});
      }
    }catch(e){this.error=String(e.message ?? e);}
  },

  confirmRoleAction(){
    const {team:id,action,member,owner}=this.options;
    const r=this.reviewed;
    if(!r || this.closed || this.committing) return;
    const original=this.data.team;
    const req={...this.scope,id,member,owner,expected_status:r.status};
    const stale=()=>this.fail("Role changed. Reopen the editor.");
    let latest;
    try{latest=cn({op:"team_snapshot",...this.scope,id,size:1});}
    catch(e){return this.fail(String(e.message ?? e));}
    const live=latest.conversations.find(s=>s.member===member);
    if(!live || live.owner!==owner || live.status!==r.status || live.closed!==r.closed || live.needs_new!==r.needs_new ||
        live.terminal!==r.terminal || currentPermission(latest.team,live)!==currentPermission(original,r) ||
        !same(latest.team.crew,original.crew)) return stale();
    const done=result=>{
      if(result?.warning) {this.reviewed=null;this.error=result.warning;return;}
      this.closeDialog();
    };
    if(action==="rename"){
      const display_name=this.edit.input.display_name.ref.value().trim();
      if(!display_name || [...display_name].length>64) return this.fail("Use at most 64 characters for the display name.");
      return this.mutate({op:"team_edit",...req,expected_crew:original.crew,display_name},done);
    }
    if(action==="online"){
      if(!stopped(r)) return stale();
      const full=currentPermission(original,r)==="full";
      return this.mutate({op:"team_online",...req,...(r.needs_new?{confirm_new:true}:{}),...(full?{confirm_full:true}:{})},done);
    }
    if(action==="remove" && (!same(original.layout,latest.team.layout) || !same(original.tab_names,latest.team.tab_names)))
      return stale();
    if(!stopped(r) && !canStop(r)) return this.fail(this.t.en?"Wait for the role to be idle.":"请先等待角色空闲并处理未决消息。");
    const remove=()=>this.mutate({op:"team_remove",...req,expected_crew:original.crew,
      expected_layout:layoutOf(original),expected_tab_names:original.tab_names || layoutOf(original).map(()=>"")},done);
    if(action==="remove" && stopped(r)) return remove();
    if(r.closed || (stopped(r) && action==="offline")) return stale();
    this.committing=true;
    try {
      this.mutate({op:action==="offline"?"team_offline":"team_close",...req,
        ...(this.reviewedShell?{shell_terminal:this.reviewedShell}:{}),
        ...(r.status==="unreported"?{confirm_idle:true}:{})},result=>{
        if(action!=="remove" || result?.warning) return done(result);
        // A confirmed close invalidates the original status. Never repeat the
        // stop call if the second (metadata-only) transaction fails.
        this.reviewed=null;
        req.expected_status="offline";
        remove();
      });
    }finally{this.committing=false;}
  },

  roleActionBody(t){
    const {action,member}=this.options, r=this.reviewed, en=t.en;
    const label=Object.hasOwn(captions,action)?caption(t,action):t.l("Close");
    const full=r && action==="online" && currentPermission(this.data.team,r)==="full";
    const caution=r && !stopped(r) && r.status==="unreported" && ["remove","close","offline"].includes(action);
    const fresh=action==="online" && r?.needs_new;
    const notes={
      offline:en?"Stop this CLI and keep an independent shell here.":"退出此角色的 CLI，在原位置保留独立命令行。",
      close:en?"Stop the process and close this pane. You can bring the role online again.":"结束进程并关闭窗格。保留角色和历史，可再次上线。",
      remove:en?"Remove this role and its position. Its active CLI will stop. The team history is kept.":"从小队和布局中删除此角色，结束其在线进程。保留小队历史和独立命令行。",
      online:en?"Start the role with its current permissions. An existing shell moves to a workspace tab.":"按当前权限启动角色。如有独立命令行，将保留到普通工作区标签。",
    };
    const person=this.data.team?.crew.members.find(m=>m.id===member);
    const name=person?.display_name || "@"+member;
    const identity=name==="@"+member ? name : name+"  ·  @"+member;
    const destructive=["remove","close","offline"].includes(action) || full;
    const header=h_flex().w_full().min_w(0).items_center().gap(11)
      .when(!!person,el=>el.child(avatar(t,person,38)))
      .child(v_flex().flex_1().min_w(0).gap(1)
        .child(title(t,label).text_size(16).line_height("22px"))
        .child(text(identity,t.muted,12).truncate().tooltip(identity)));
    return column().gap(13)
      .child(header)
      .when(r && action==="rename",el=>el.child(field(t,this.edit.input,"display_name",t.l("Display name"))))
      .when(r && action!=="rename",el=>el.child(text(notes[action],t.foreground,13)))
      .when(caution,el=>el.child(text(en?"Activity unknown. Confirm only if idle.":"当前忙闲未知，请先确认终端空闲。",t.blocked)))
      .when(fresh,el=>el.child(text(en?"No verified session ID. Start a new conversation without previous context?":"未取得原会话 ID。将新建空白会话，无法继续原有上下文。",t.blocked)))
      .when(full,el=>el.child(text(en?"Full access can modify files and run commands without asking.":"完全授权可直接修改文件、执行命令，无需逐次确认。",t.blocked)))
      .child(actions().child(button(t,"role-cancel",t.l(r?"Cancel":"Close"),()=>this.closeDialog()).h(33).px(14))
        .when(r,el=>el.child(button(t,"role-confirm",caution?(en?"Idle, "+label:"已确认空闲，"+label):
          full?(en?"Grant full access and start":"完全授权并上线"):fresh?(en?"Start new":"新建并上线"):label,()=>this.confirmRoleAction(),
          destructive?"danger":"confirm"))));
  }
};
