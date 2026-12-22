// Review is local to Settings. A confirmation is single-use and includes
// the exact snapshot so the window can reject ownership changes.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";

export function modeSettings(view,t,mode,cn) {
  const en=view.preferences.locale==="en", l=(zh,eng)=>en?eng:zh;
  const enabled=mode.enabled!==false;
  const button=(id,name,fn,kind)=>view.button(t,"st-team-"+id,name,(_e,cx)=>{
    try {view.modeError="";fn();} catch(e) {view.modeError=String(e.message ?? e);}
    cx.notify();
  },kind);
  const review=action=>{
    const expected=cn({op:"team_mode"});
    if (expected.enabled!==enabled || !!expected.suspended!==!!mode.suspended) {
      view.modeReview=null;
      throw Error(l("状态已变更，请重新选择。","State changed. Choose again."));
    }
    view.modeReview={action,expected};
  };
  const rows=[view.row(t,l("小队功能","Teams"),enabled?l("已开启","Enabled"):l("已关闭","Disabled"),
    button("toggle",enabled?l("关闭…","Disable…"):l("开启…","Enable…"),()=>review(enabled?"disable":"enable")))];
  if (enabled && mode.suspended) rows.push(view.row(t,l("已暂停的小队","Paused teams"),
    l("可恢复仍在原位的分屏。","Restore splits that remain in place."),
    button("resume",l("检查恢复…","Review…"),()=>review("resume"))));
  const current=view.modeReview;
  if (current && current.expected.enabled===enabled && !!current.expected.suspended===!!mode.suspended) {
    const {expected,action}=current, off=action==="disable", exit=action==="exit";
    const teams=expected.teams.filter(g=>off || exit ? !g.suspended : g.suspended);
    const list=v_flex().w_full().min_w(0).gap(8).px(14).py(12);
    const message=(body,color=t.muted)=>div().text_color(color).text_size(12.5).line_height("18px")
      .max_w_full().whitespace_normal().child(body);
    if (off || exit) {
      list.child(message(l("关闭后隐藏小队入口并暂停自动派发。保留的会话转为普通分屏，原有权限不变。未发消息不会自动重发。",
        "Disabling hides teams and pauses dispatch. Kept sessions become regular splits with the same permissions. Unsent messages won’t be replayed.")));
    } else {
      list.child(message(l("恢复前将核对原工作区、分屏位置和会话归属。移动过或无法核对的分屏会保留，所属小队继续暂停。",
        "Restoring checks each workspace, split and session. Moved or unverified splits stay in place and their teams stay paused.")));
    }
    const states={idle:"空闲",working:"工作中",done:"已完成",offline:"离线",unverified:"待核对",exited:"已退出",
      running:"运行中",blocked:"等待处理",failed:"启动失败",unreported:"忙闲未知",waiting_startup:"启动中"};
    let count=0, unknown=false;
    for (const team of teams) {
      const rows=[...team.roles,...(expected.shells || []).filter(s=>s.id===team.id)];
      const names=rows.map(r=>{
        if (r.terminal) count++;
        if (r.status==="unverified") unknown=true;
        return [r.member,r.agent,r.terminal,en?r.status:states[r.status] || r.status,
          r.permission==="full"?l("完全授权","Full access"):""].filter(Boolean).join(" · ");
      });
      const title=team.name+" · "+team.project+" · "+team.space;
      list.child(div().text_color(t.foreground).text_size(13).font_semibold().max_w_full().truncate().child(title).tooltip(title));
      for (const name of names) list.child(message(name));
    }
    const apply=which=>{
      if (view.modeReview!==current) return;
      view.modeReview=null;
      cn({op:"team_mode_apply",confirmed:true,action:which,expected});
    };
    if (unknown && off) list.child(message(l("部分会话的归属无法核对，只能保留。","Some sessions are unverified. Only keeping is available.")));
    const actions=h_flex().w_full().flex_wrap().gap(8).justify_end()
      .child(button("cancel",l("取消","Cancel"),()=>view.modeReview=null));
    if (exit) {
      list.child(message(l("将结束上列 "+count+" 个终端，正在执行的任务会中断。保留历史和磁盘文件。",
        "End the "+count+" terminals above? Running tasks will stop. History and files are kept."),t.danger));
      actions.child(button("exit",l("确认结束并关闭","End sessions and disable"),()=>apply("exit"),"confirm"));
    } else if (off) {
      if (count && !unknown) actions.child(button("end",l("结束会话…","End sessions…"),
        ()=>view.modeReview={action:"exit",expected},"danger"));
      actions.child(button("keep",count?l("保留会话并关闭","Keep sessions and disable"):l("确认关闭","Disable"),()=>apply("keep"),"primary"));
    } else {
      if (action==="enable") actions.child(button("enable",teams.length?l("仅开启，暂不恢复","Enable without restoring"):l("确认开启","Enable"),()=>apply("enable")));
      if (teams.length) actions.child(button("restore",enabled?l("恢复小队","Restore teams"):
        l("开启并恢复小队","Enable and restore"),()=>apply("restore"),"primary"));
    }
    rows.push(list.child(actions));
  }
  if (view.modeError) rows.push(view.notice(t,view.modeError));
  return view.group(t,l("协作","Collaboration"),rows);
}
