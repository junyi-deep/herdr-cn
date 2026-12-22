// A batch belongs to the pane that opened it. Only a confirmation click
// consumes its review. Neither rendering nor refreshing issues a mutation.
import { cn, openOverlay } from "herdr";
import { h_flex } from "gpui-base";
import { actions, agentName, button, column, label, text, title } from "./controls.js";

const online = action => action==="online";
const actionable = r => !r.skip && !r.reason;
const caption = (t,action) => online(action) ? (t.en?"Start all":"全部上线") : (t.en?"Stop all":"全部下线");
const scope = v => ({...v.scope,id:v.options.team,action:v.options.action});

function open(v,team,action) {
  if (!v.view?.active || v.current!==team.id || v.scope.space!==team.space ||
      v.scope.project!==team.project || cn({op:"team_enabled"})?.enabled===false)
    return v.fail("The workspace is unavailable.");
  v.review=v.menu=null;
  openOverlay({mod:"herdr-cn",kind:"dialog",frame:"none",modal:true,width:530,
    props:{...v.scope,team:team.id,pane:v.view.pane,page:"team-batch",action}});
}

export function batchControls(v,t,team) {
  return h_flex().w_full().min_w(0).gap(6).children(["online","offline"].map(action=>{
    const name=caption(t,action);
    return button(t,"batch-"+action,name,()=>open(v,team,action),"",online(action)?"play":"power",
      name+" · "+team.name).px(5).flex_1();
  }));
}

function matches(review,data) {
  const members=data?.team?.crew.members;
  return Array.isArray(review?.roles) && members?.length===review.roles.length &&
    members.every(m=>review.roles.some(r=>r.member===m.id && r.agent===m.agent && r.owner &&
      data.conversations.some(c=>c.member===m.id && c.owner===r.owner)));
}

export function reviewBatch(v) {
  if (v.closed) return;
  v.batchReview=v.batchResult=null;
  v.error="";
  v.scroll.scroll_to_item(0);
  try {
    const route=scope(v);
    if (!["online","offline"].includes(route.action) || cn({op:"team_enabled"})?.enabled===false)
      return v.fail("The workspace is unavailable.");
    const data=v.dialogTeam();
    if (!data) return v.fail("The workspace is unavailable.");
    const review=cn({op:"team_batch_review",...route});
    if (!Object.keys(route).every(k=>route[k]===review?.[k]) || !matches(review,data))
      return v.fail("Role changed. Reopen the editor.");
    v.data=data;
    v.batchReview=review;
  } catch(e) { v.error=String(e.message ?? e); }
}

function confirm(v,review,full) {
  if (v.closed || !review || v.batchReview!==review) return;
  v.batchReview=null;
  v.scroll.scroll_to_item(0);
  try {
    const current=v.dialogTeam();
    if (!matches(review,current) || JSON.stringify(current.team.crew)!==JSON.stringify(v.data.team.crew) ||
        cn({op:"team_enabled"})?.enabled===false) return v.fail("Role changed. Reopen the editor.");
    v.mutate({op:"team_batch",...scope(v),expected:review,confirmed:true,confirm_full:full},result=>{
      if (result?.id!==review.id || result.action!==review.action || !Array.isArray(result.roles))
        throw Error(v.t.en?"Check the role panel for results.":"请到角色面板核对执行结果。");
      v.batchResult={review,roles:result.roles};
    });
  } catch(e) { v.error=String(e.message ?? e); }
}

export function batchDialog(v,t) {
  const {en,l}=t, result=v.batchResult, review=v.batchReview || result?.review;
  const action=v.options.action, start=online(action);
  const name=review?.name || v.data.team?.name || "";
  const box=column().gap(10).child(h_flex().w_full().min_w(0).items_center().gap(8)
    .child(title(t,caption(t,action)).text_size(17).flex_none())
    .child(label(t,name).flex_1().truncate().tooltip(name))
    .child(button(t,"batch-close",l("Close"),()=>v.closeDialog(),"icon","x")));
  const rows=review?.roles || [];
  const targets=rows.filter(actionable);
  const full=start && targets.some(r=>r.permission==="full");
  const skip=start?(en?"Already online · skipped":"已在线，跳过"):(en?"Already offline · skipped":"已离线，跳过");
  const states={offline:en?"Stopped":"已下线",starting:en?"Start requested":"已提交上线",skipped:skip,failed:en?"Failed":"失败"};
  if (result) {
    const note=start ? (en?"Check the role panel for startup progress.":"请在角色面板查看启动进度。") :
      (en?"Stopped roles keep their configuration and history.":"已下线角色保留配置和历史。");
    const retry=result.roles.some(r=>r.state==="failed");
    box.child(label(t,note+(retry?(en?" Review again to retry failed roles.":"失败的角色可以重新核对后重试。"):"")).whitespace_normal());
  }
  else if (review) box.child(text(start?
    (en?"Resume offline roles with their saved session IDs, permissions and CLI settings. Online roles keep running.":
      "使用原会话 ID、权限和启动配置恢复离线角色。已在线角色保持运行。"):
    (en?"Forcing these roles offline interrupts running tasks. Role settings and saved history are kept. Tasks will not be replayed.":
      "强制下线将中断正在运行的任务。保留角色配置和已保存的会话历史，任务不会自动重放。"),
    start?t.foreground:t.blocked).whitespace_normal());
  if (full && !result) box.child(text(l("New roles may run commands without approval. Codex also runs outside its sandbox. Organization policies still apply."),t.blocked).whitespace_normal());
  for (const r of rows) {
    const outcome=result?.roles.find(row=>row.member===r.member);
    const error=result ? outcome?.error : r.reason;
    const status=result ? states[outcome?.state] || (en?"Check terminal":"请核对终端") : r.skip ? skip : t.state(r.status);
    const info=[agentName(r.agent),r.terminal,r.permission==="full"?l("Full access"):""].filter(Boolean).join(" · ");
    const display=v.data.team?.crew?.members.find(m=>m.id===r.member)?.display_name;
    const handle=(display?display+" · ":"")+"@"+r.member;
    box.child(column().gap(3).border_b(1).border_color(t.border).pb(7)
      .child(h_flex().w_full().min_w(0).items_center().gap(6)
        .child(text(handle,t.foreground,13).font_medium().flex_1().truncate().tooltip(handle))
        .child(text(status,error?t.blocked:t.muted,12).max_w("55%").truncate().tooltip(status)))
      .child(label(t,info).truncate().tooltip(info))
      .when(!!error,el=>el.child(text(error,t.blocked,12).whitespace_normal())));
  }
  const submit=start ? full?(en?"Start with full access":"保留完全授权并上线"):(en?"Start roles":"确认上线"):
    (en?"Force offline":"确认强制下线");
  return box.child(actions()
    .child(button(t,"batch-cancel",l(result?"Close":"Cancel"),()=>v.closeDialog()))
    .child(button(t,"batch-refresh",en?"Review again":"重新核对",()=>reviewBatch(v)))
    .when(!result && targets.length>0,el=>el.child(button(t,"batch-confirm",submit+" · "+targets.length,
      ()=>confirm(v,review,full),!start || full?"danger":"confirm"))));
}
