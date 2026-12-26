// One transient editor for team creation and the live team's dialog. Do
// not pass CLI arguments in overlay props, shared storage or a template.
import { openTeamOverlay } from "./identity.js";
import { cn, pickFiles, run } from "herdr";
import { h_flex } from "gpui-base";
import { actions, button, column, field, fields, label, release, text, title, agentIcon, agentName } from "./controls.js";
import { currentPermission } from "./permissions.js";
import { launchOptions, launchText, mergeLaunch, parseLaunch, same } from "./launch-options.js";

const caption = t=>t.en?"Launch arguments":"启动参数";
const nameOf = member=>[member.display_name || member.role,"@"+member.id].filter(Boolean).join(" · ");
const example = agent=>agent==="claude"?"--settings ~/.claude/settings_inter.json":"--profile work";
const supported = agent=>agent==="claude"?"--settings  --model  --effort  --agent  --verbose":
  "--profile  --model  --no-daemon  --no-alt-screen  --search";
const closed = r=>r.closed || ["offline","exited","failed","closed"].includes(r.status);
const changed = (draft,member)=>draft.changes.get(member.id) || member;

export function launchHint(t,agent) {
  return (t.en?"Example":"示例")+"  "+example(agent)+(t.en?
    '  ·  Quote paths with spaces. Never enter credentials.':'  ·  含空格的路径请加引号。请勿输入凭据。');
}

function dropEdit(draft) {
  release(draft?.edit?.input);
  if (draft) draft.edit=null;
}

export function resetLaunch(view) {
  dropEdit(view.launchDraft);
  view.launchDraft=null;
}

// Two agents per role. Only the active CLI's draft can be submitted. Keep the
// other set of arguments local to this editor until the workspace changes.
export function swapLaunchDraft(view,id) {
  const d=view.launchDraft;
  if (!d) return;
  d.parked ??= new Map();
  const active=d.changes.get(id), saved=d.parked.get(id);
  if (active) d.parked.set(id,active); else d.parked.delete(id);
  if (saved) d.changes.set(id,saved); else d.changes.delete(id);
}

export function backLaunch(view) {
  const d=view.launchDraft;
  if (!d?.edit && !d?.review) return false;
  dropEdit(d);
  d.review=null;
  view.error="";
  return true;
}

export function creationLaunch(view) {
  const d=view.launchDraft;
  if (d?.edit) {
    view.fail(view.t.en?"Apply or cancel the pending argument edit first.":"请先应用或取消正在编辑的启动参数。");
    return null;
  }
  return d?.changes.size ? {launch_args:[...d.changes.values()].map(({id:member,args})=>({member,args}))} : {};
}

function newDraft(members) {
  return {members,changes:new Map(),open:true,review:null};
}

function startEdit(view,d,agent,member) {
  if (view.closed || view.launchDraft!==d || d.edit || d.review) return;
  if (member && !d.members.includes(member)) return;
  view.menu=view.review=null;
  view.error="";
  const previous=member ? launchText(launchOptions(changed(d,member))) : "";
  const input=fields({args:previous},["args"],{args:example(agent)});
  d.edit={agent,member,input};
  input.args.ref.focus();
}

function editError(view,e) {
  const en=view.t.en;
  if (e.message==="locked") return view.fail(en?"This role already has protected settings. Edit other roles individually.":
    "此角色已有受保护的设置。请逐个修改其他角色。");
  view.fail(en?"Check the option names, values and quotes. Use each option once.":"请核对参数名、值和引号，同一参数只能填写一次。");
}

function applyEdit(view,d,edit) {
  if (view.closed || view.launchDraft!==d || d.edit!==edit) return;
  const {agent,member,input}=edit, raw=input.args.ref.value();
  if (!member && !raw.trim()) return view.fail(view.t.en?"Enter the options to apply.":"请输入要统一设置的启动参数。");
  try {
    const patch=parseLaunch(agent,raw);
    const targets=member ? [member] : d.members.filter(m=>m.agent===agent);
    // Finish validation for the whole group before changing any draft.
    const updates=targets.map(original=>mergeLaunch(changed(d,original),patch,!member));
    for (const [i,item] of updates.entries()) {
      if (same(item.args,targets[i].args || [])) d.changes.delete(item.id);
      else d.changes.set(item.id,item);
    }
    view.error="";
    dropEdit(d);
  } catch(e) { editError(view,e); }
}

async function pickSettings(view,d,edit,cx) {
  const ref=edit.input.args.ref, previous=ref.value();
  const current=()=>!view.closed && view.launchDraft===d && d.edit===edit && ref.value()===previous;
  try {
    const path=(await pickFiles({prompt:view.t.en?"Choose trusted settings JSON":"选择可信的本机 JSON 设置文件"}))?.[0];
    if (!path || !current()) return;
    if (!/\.json$/i.test(path) || /[\u0000-\u001f\u007f]/.test(path))
      return view.fail(view.t.en?"Choose a local .json file.":"请选择本机 .json 文件。");
    const options=parseLaunch("claude",previous).filter(o=>o.key!=="--settings");
    const value=launchText([{key:"--settings",value:path},...options]);
    if (parseLaunch("claude",value)[0].value!==path) throw Error("quote");
    ref.set_value(value);
    ref.focus();
    view.error="";
  } catch(e) { if (current()) editError(view,e); }
  finally {cx.notify();}
}

function editor(view,t,d) {
  const {l,en}=t, edit=d.edit, {agent,member,input}=edit;
  const n=d.members.filter(m=>m.agent===agent).length;
  const who=member?nameOf(member):agentName(agent)+" · "+n+(en?" roles":" 个角色");
  const apply=member?(en?"Apply to role":"应用到此角色"):(en?"Apply to all ":"统一应用到 ")+n+(en?" roles":" 个角色");
  return column().gap(7).rounded(10).p(10).bg(t.rail)
    .child(field(t,input,"args",who,launchHint(t,agent)))
    .child(text(supported(agent),t.muted,11.5).whitespace_normal())
    .child(text(member?(en?"Clearing the field removes the listed options. Other arguments stay unchanged.":
      "清空输入会移除这里列出的参数，其他参数保持不变。"):
      (en?"Only options you enter will be replaced for this CLI.":"只替换此智能体下填写的同名参数，其他参数保持不变。"),t.muted,12))
    .when(agent==="claude",el=>el.child(text(en?"Choose a trusted local JSON file. ~/ and project-relative paths work. Collaboration and full access cannot merge permissions or hooks.":
      "仅选择可信的本机 JSON，支持 ~/ 和项目相对路径。协作与完全授权模式无法合并权限或钩子。",t.muted,12).whitespace_normal()))
    .child(actions()
      .when(agent==="claude",el=>el.child(button(t,"launch-file",l("Choose file"),
        cx=>cx.spawn(cx=>pickSettings(view,d,edit,cx)),"plain","file-text")))
      .child(button(t,"launch-cancel",l("Cancel"),()=>{
        if (d.edit===edit) { dropEdit(d); view.error=""; }
      }))
      .child(button(t,"launch-apply",apply,()=>applyEdit(view,d,edit),"confirm","check")));
}

function summary(t,m) {
  const options=launchOptions(m);
  const visible=launchText(options);
  const retained=options.some(item=>!item.key);
  if (!visible && !retained) return t.en?"Default":"默认";
  return [visible,retained?(t.en?"Other arguments retained":"已保留其他参数"):""].filter(Boolean).join(" · ");
}

function groups(view,t,d) {
  const {l,en}=t, reset=en?"Reset":"还原";
  const group=agent=>{
    const people=d.members.filter(m=>m.agent===agent);
    const bulk=en?"Set for all":"统一设置";
    return column().gap(5).rounded(11).border_1().border_color(t.border).p(9)
      .child(h_flex().w_full().min_w(0).gap(6).items_center()
        .child(agentIcon(agent))
        .child(title(t,agentName(agent)+" · "+people.length).flex_1().truncate())
        .when(!d.edit && people.length>1,el=>el.child(button(t,"launch-all-"+agent,bulk,
          ()=>startEdit(view,d,agent),"","layers",bulk+" · "+agentName(agent)))))
      .when(d.edit?.agent===agent && !d.edit.member,el=>el.child(editor(view,t,d)))
      .children(people.map(member=>{
        const name=nameOf(member), args=summary(t,changed(d,member)), pending=d.changes.has(member.id);
        if (member===d.edit?.member) return editor(view,t,d);
        return h_flex().w_full().min_w(0).gap(6).items_center().py(3)
          .child(column().flex_1().flex_shrink(1).gap(1)
            .child(text(name,pending?t.accent:t.foreground).font_medium().truncate().tooltip(name))
            .child(label(t,args).truncate().text_ellipsis_middle().tooltip(args)))
          .when(!d.edit && pending,el=>el.child(button(t,"launch-reset-"+member.id,reset,()=>{
            if (view.launchDraft!==d || d.edit || d.review) return;
            view.review=null;view.error="";d.changes.delete(member.id);
          },"plain",null,reset+" · "+name).flex_none()))
          .when(!d.edit,el=>el.child(button(t,"launch-edit-"+member.id,l("Edit"),()=>startEdit(view,d,agent,member),
            "icon","square-pen",l("Edit")+" · "+caption(t)+" · "+name).flex_none()));
      }));
  };
  return column().gap(8).children(["claude","codex"].filter(agent=>d.members.some(m=>m.agent===agent)).map(group));
}

export function creationOptions(view,t,members) {
  const draft=view.launchDraft, open=draft?.open;
  const count=draft?.changes.size || 0;
  const heading=caption(t)+(count?" · "+count+(t.en?" changed":" 项修改"):"");
  const toggle=()=>{
    if (view.closed || view.choice?.members!==members || view.launchDraft!==draft) return;
    if (draft?.edit) return creationLaunch(view);
    view.menu=view.review=null;
    if (!draft) view.launchDraft=newDraft(members);
    else draft.open=!open;
  };
  return column().gap(6).child(button(t,"launch-options",heading,toggle,"plain",open?"chevron-down":"chevron-right",
      t.l(open?"Collapse":"Expand")+" · "+caption(t)).w_full().justify_start().px(6))
    .when(open,el=>el.child(label(t,t.en?"This team only. The template is unchanged.":"仅对本次创建生效，原模板保持不变。"))
      .child(groups(view,t,draft)));
}

function reviewRows(d,data,t) {
  const rows=[];
  for (const member of d.members) {
    if (!d.changes.has(member.id)) continue;
    const r=data.conversations.find(row=>row.member===member.id);
    if (!r?.owner) throw Error(t.l("Role changed. Reopen the editor."));
    const restart=!closed(r);
    if (restart && (!r.terminal || !["idle","done","unreported"].includes(r.status)))
      throw Error("@"+member.id+" · "+(t.en?"Wait for the role to be idle.":"请先等待角色空闲。"));
    if (restart && !r.session)
      throw Error("@"+member.id+" · "+(t.en?"The original session ID is not available. No role was restarted.":
        "尚未取得原会话 ID，未重启任何角色。"));
    const permission=currentPermission(data.team,r);
    rows.push({member:member.id,owner:r.owner,expected_status:r.status,permission,terminal:r.terminal,
      session:r.session,closed:r.closed,restart,args:d.changes.get(member.id).args});
  }
  return rows;
}

function reviewChanges(view,d,review=null) {
  if (view.closed || view.launchDraft!==d || d.edit || !d.changes.size || d.review!==review) return;
  const {t}=view;
  let rows;
  try {
    const now=view.dialogTeam();
    if (!now || !same(view.data.team.crew,now.team.crew)) throw Error(t.l("Role changed. Reopen the editor."));
    rows=reviewRows(d,now,t);
    if (!same(rows,review?.rows ?? reviewRows(d,view.data,t))) throw Error(t.l("Role changed. Reopen the editor."));
  } catch(e) { d.review=null;return view.fail(String(e.message ?? e)); }
  view.error="";
  if (!review) {
    d.review={rows,checked:new Set()};
    view.scroll.scroll_to_item(0);
    return;
  }
  if (rows.some(r=>r.expected_status==="unreported" && !review.checked.has(r.member)))
    return view.fail(t.en?"Confirm each unreported role is idle first.":"请逐个确认忙闲未知的角色已空闲。");
  const changes=rows.map(({member,owner,permission,expected_status,args})=>({
    member,owner,permission,expected_status,args,...(expected_status==="unreported"?{confirm_idle:true}:{})
  }));
  d.review=null;
  const {team,pane}=view.options;
  view.mutate({op:"team_launch_args",...view.scope,id:team,expected_crew:view.data.team.crew,changes,
    confirm_replace:true,confirm_resume:true,...(rows.some(r=>r.permission==="full")?{confirm_full:true}:{})},result=>{
      const current=cn({op:"team_views"}).find(v=>v.active && v.page==="team" && v.pane===pane &&
        v.id===team && v.space===view.scope.space && v.project===view.scope.project);
      if (current?.terminal && rows.some(r=>r.terminal===current.terminal && result.replaced?.includes(r.member)))
        run("terminal.show",{pane});
      view.closeDialog();
    });
}

function confirmation(view,t,d) {
  const {l,en}=t, review=d.review, {rows,checked}=review;
  const restart=rows.some(r=>r.restart);
  const full=rows.some(r=>r.restart && r.permission==="full");
  const heading=restart?(en?"Save and restart":"保存并重启"):l("Save");
  const btn=full?(en?"Keep full access and restart":"保留完全授权并重启"):heading;
  return column().gap(8)
    .child(text(restart?(en?"Only the listed online roles will restart with their original sessions. Save unsent input first.":
      "只有下列在线角色会重启并继续原会话。请先保存未发送的输入。"):
      (en?"These roles will stay offline.":"这些角色将保持离线。"),t.foreground))
    .when(full,el=>el.child(text(l("New roles may run commands without approval. Codex also runs outside its sandbox. Organization policies still apply."),t.blocked)))
    .children(rows.map(r=>{
      const m=d.changes.get(r.member), original=d.members.find(o=>o.id===r.member);
      const effect=r.restart?(en?"Resume original session":"重启并继续原会话"):(en?"Save only":"仅保存");
      const name=nameOf(m)+" · "+effect;
      const before=(en?"Current":"当前")+"  "+summary(t,original);
      const after=(en?"New":"修改后")+"  "+summary(t,m);
      return column().gap(3).p(9).border_1().border_color(t.border).rounded(9)
        .child(text(name,t.foreground).font_medium().whitespace_normal())
        .child(label(t,before).truncate().text_ellipsis_middle().tooltip(before))
        .child(text(after,t.foreground).truncate().text_ellipsis_middle().tooltip(after))
        .when(r.permission==="full",el=>el.child(text(l("Full access"),t.blocked,12)))
        .when(r.expected_status==="unreported",el=>{
          const checkedNow=checked.has(r.member);
          const ack=en?"I checked that this terminal is idle":"已核对该终端空闲";
          return el.child(button(t,"launch-idle-"+r.member,ack,()=>{
            if (d.review!==review) return;
            view.error="";
            if (checkedNow) checked.delete(r.member); else checked.add(r.member);
          },checkedNow?"on":"",checkedNow?"circle-check":"square",ack+" · @"+r.member).aria_selected(checkedNow));
        });
    }))
    .child(actions()
      .child(button(t,"launch-back",l("Back"),()=>{if (d.review===review) {view.error="";d.review=null;}}))
      .child(button(t,"launch-confirm",btn,()=>reviewChanges(view,d,review),full?"danger":"confirm")));
}

export function openLaunch(view,team) {
  if (!view.view?.active || view.current!==team.id || view.scope.space!==team.space ||
      view.scope.project!==team.project || cn({op:"team_enabled"})?.enabled===false)
    return view.fail("The workspace is unavailable.");
  view.menu=view.review=null;
  openTeamOverlay(598,{...view.scope,page:"launch-args",team:view.current,pane:view.view.pane});
}

export function launchDialog(view,t) {
  const {l,en}=t, d=view.launchDraft;
  const box=column().gap(10).child(h_flex().w_full().min_w(0).items_center().gap(7)
    .child(title(t,caption(t)).text_size(17).flex_none())
    .child(label(t,view.data.team?.name || "").flex_1().truncate())
    .child(button(t,"dialog-close",l("Close"),()=>view.closeDialog(),"icon","x")));
  if (!d) return box;
  if (d.review) return box.child(confirmation(view,t,d));
  return box
    .child(label(t,en?"Review your changes before restarting. Unchanged roles will keep running.":
      "确认后只重启参数有变动的在线角色。其他角色不受影响。").whitespace_normal())
    .child(groups(view,t,d))
    .when(!d.edit,el=>el.child(actions()
      .child(button(t,"launch-dismiss",l("Cancel"),()=>view.closeDialog()))
      .when(d.changes.size>0,bar=>bar.child(button(t,"launch-review",
        (en?"Review changes":"核对变更")+" · "+d.changes.size,()=>reviewChanges(view,d),"confirm","check")))));
}

export function initLaunch(view) {
  view.launchDraft=newDraft(view.data.team.crew.members);
}
