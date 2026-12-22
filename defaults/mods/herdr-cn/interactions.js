import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { row, column, text, label, button, field, fields, release, time, actions, stateColor } from "./controls.js";
import { avatar } from "./avatars.js";
import { roleUpdateCard, validRoleUpdate } from "./role-update.js";

function belongs(view,card) {
  const {team,conversations,interactions} = view.data;
  return !!team && view.view?.active && view.view.id===team.id && !view.view.terminal
    && !view.showPeople && !view.form && view.scope.space===team.space && view.scope.project===team.project
    && conversations.some(c=>c.member===card.member && c.owner===card.owner)
    && interactions?.some(c=>c.id===card.id && c.owner===card.owner && c.kind===card.kind && !!c.live===!!card.live);
}

function answerField() {
  const custom=fields({body:""},["body"]);
  custom.body.ref.on("change",(_e,cx)=>cx.notify());
  return custom;
}

function questionDraft(view,card) {
  view.answerDrafts ??= new Map();
  if (!view.answerDrafts.has(card.id))
    view.answerDrafts.set(card.id,card.questions.map(()=>({selected:[],custom:null})));
  return view.answerDrafts.get(card.id);
}

function forget(view,id) {
  for (const part of view.answerDrafts?.get(id) || []) release(part.custom);
  view.answerDrafts?.delete(id);
}

function valid(draft) {
  return draft?.every(d=>d.selected.length || d.custom?.body.ref.value().trim());
}

function choiceMark(t,multi,on) {
  return h_flex().size(16).flex_none().items_center().justify_center()
    .rounded(multi?4:8).border_1().border_color(on?t.accent:t.input)
    .when(on && multi,el=>el.child(svg("mods/workspace-chrome/check.svg").size(13).text_color(t.accent)))
    .when(on && !multi,el=>el.child(div().size(8).rounded_full().bg(t.accent)));
}

export const interactions = {
  resolveInteraction(card,decision) {
    if (!belongs(this,card)) return;
    const request={op:card.live?"team_respond":"team_answer",...this.scope,id:this.current,
      member:card.member,owner:card.owner,request:card.id};
    if (card.kind==="role_update") {
      // A button left over from a previous snapshot cannot decide a new
      // proposal, even if its submitting member is still connected.
      if (!this.data.interactions.includes(card) || !validRoleUpdate(this.data.team,card) ||
          !["allow","deny"].includes(decision)) return;
      request.kind="role_update";
      request.decision=decision;
    } else if (card.kind==="approval") {
      if (!card.live || !["allow","deny"].includes(decision)) return;
      request.decision=decision;
    } else {
      const draft=this.answerDrafts?.get(card.id);
      if (!valid(draft)) return;
      request.answers=draft.map(part=>({selected:part.selected,custom:part.custom?.body.ref.value().trim() || ""}));
    }
    this.mutate(request,()=>{
      forget(this,card.id);
      this.sent=true;
      this.offset=0;
      if (card.kind==="role_update") {
        this.data.interactions=this.data.interactions.filter(c=>c!==card);
        this.notice=this.t.en?"Role change decision submitted.":"已提交角色修改决定。";
        return;
      }
      if(card.live) this.notice=this.t.en?"Response submitted. Check the outcome in the terminal.":"已提交，执行结果请在原终端核对。";
    });
  },

  questionCard(t,card) {
    const en=t.en, draft=questionDraft(this,card);
    return column().gap(16)
      .children(card.questions.map((q,i)=>{
        const part=draft?.[i], key="qa-"+card.id+"-"+i;
        const custom=en?"Custom answer":"自定义回复";
        return column().gap(6)
          .child(text(q.question,t.foreground,14).font_medium().whitespace_normal())
          .when(q.multi,el=>el.child(label(t,en?"Choose one or more":"可多选")))
          .children(q.options.map((option,k)=>{
            const on=!!part?.selected.includes(k);
            return button(t,key+"-"+k,option,()=>{
              if(!belongs(this,card))return;
              const a=questionDraft(this,card)[i];
              if(!q.multi) {release(a.custom);a.custom=null;}
              a.selected=on?a.selected.filter(n=>n!==k):q.multi?[...a.selected,k]:[k];
            },"option",null,option).w_full().min_h(36).h_auto().py(8).gap(10).bg(on?t.selected:t.surface)
              .border_color(on?t.accent.slice(0,7)+"66":t.border).aria_selected(on).justify_start()
              .child(choiceMark(t,q.multi,on));
          }))
          .when(q.custom && !!q.options.length,el=>el.child(button(t,key+"-custom",custom,()=>{
            if(!belongs(this,card))return;
            const a=questionDraft(this,card)[i];
            if(a.custom) {release(a.custom);a.custom=null;return;}
            if(!q.multi)a.selected=[];
            a.custom=answerField();
            a.custom.body.ref.focus();
            // Keep the submit button visible when expanding the last answer.
            if(this.nearBottom() && this.data.interactions.at(-1)?.id===card.id &&
                i===card.questions.length-1) this.scroll.scroll_to_item(1);
          },part?.custom?"on":"plain",part?.custom?"check":"plus").aria_selected(!!part?.custom).justify_start()))
          // GPUI forbids creating text state in render. Mount free-text answers
          // after layout, without stealing focus from the message composer.
          .when(q.custom && !q.options.length && !part.custom,el=>el.child(
            column().id(key+"-mount").h(96).on_size_change((_size,cx)=>{
              if (part.custom || this.answerDrafts?.get(card.id)!==draft ||
                  !this.data.interactions?.some(c=>c.id===card.id && c.owner===card.owner)) return;
              part.custom=answerField();
              cx.notify();
            })))
          .when(!!part?.custom,el=>el.child(field(t,part.custom,"body",en?"Your answer":"你的回答")));
      }))
      .child(actions().child(button(t,"answer-"+card.id,en?"Submit answer":"提交回答",
        ()=>this.resolveInteraction(card),"confirm","corner-down-left",
        (en?"Send answer to @":"回复给 @")+card.member).when(!valid(draft),el=>el.opacity(0.5))));
  },

  interactionCards(t) {
    const {conversations=[],interactions=[],team}=this.data, en=t.en;
    const cards=interactions.filter(c=>conversations.some(r=>r.member===c.member && r.owner===c.owner)
      && (c.kind==="question" || (c.kind==="approval" && c.live) || validRoleUpdate(team,c)));
    for (const key of this.answerDrafts?.keys() || [])
      if(!cards.some(c=>c.id===key)) forget(this,key);
    const native=conversations.filter(r=>["waiting_permission","waiting_input","blocked","waiting_auth","waiting_startup"].includes(r.status)
      && r.terminal && !cards.some(c=>c.live && c.owner===r.owner));
    const open=(r,key)=>button(t,"inspect-"+key,en?"Open terminal":"打开终端",()=>{
      if(this.data.conversations.some(v=>v.owner===r.owner && v.terminal===r.terminal)) this.showRole(r);
    },this.compactChat?"icon":"plain","terminal",(en?"Open the terminal for @":"打开角色终端 @")+r.member).flex_none();
    const header=(r,heading,color,card)=>{
      const person=team.crew.members.find(p=>p.id===r.member);
      const handle="@"+r.member, name=person?.display_name || handle;
      return h_flex().w_full().items_center().gap(8)
        .child(avatar(t,person ?? {id:r.member},30))
        .child(column().flex_1().min_w(0).gap(2)
          .child(h_flex().items_center().gap(6)
            .child(text(name,t.foreground,13).font_semibold().truncate().tooltip(name))
            .when(!!person?.display_name,el=>el.child(label(t,handle).max_w("46%").truncate().tooltip(handle))))
          .child(row().gap(6)
            .child(text(heading,color,12).font_medium().max_w_full())
            .when(card?.live,el=>el.child(label(t,(en?"Expires at ":"有效至 ")+time(card.expires).slice(-8))))))
        .when(!!r.terminal,el=>el.child(open(r,card?.id || r.owner)));
    };
    return column().gap(12).self_start().max_w(this.wide?"82%":"100%")
      .children(native.map(r=>column().gap(8).p(12).bg(t.hover).rounded(12)
        .child(header(r,t.state(r.status),stateColor(t,r.status)))
        .when(r.status==="waiting_startup",el=>el.child(label(t,en
          ?"Messages are queued until Codex connects. Check the terminal for folder trust, hooks review or Windows sandbox setup."
          :"消息将在 Codex 连接小队工具后发送。请在终端查看目录信任、钩子审核或 Windows 沙盒设置提示。").w_full()))
        .when(r.status==="waiting_permission" && r.permission!=="inherit" &&
          team.crew.members.some(m=>m.id===r.member && m.agent==="codex"),el=>el.child(label(t,en
          ?"If approvals stay in Codex, review the team hook in /hooks."
          :"若审批只在 Codex 终端出现，可在 /hooks 中核对小队钩子。")))))
      .children(cards.map(card=>{
        const r=this.role(card.member);
        const approval=card.kind==="approval", change=card.kind==="role_update";
        const color=approval?t.blocked:t.accent;
        const heading=approval?(en?"Permission required":"请求授权"):
          change?(en?"Proposed role changes":"提议修改角色"):(en?"Question":"需要你回答");
        return column().gap(12).rounded(12).p(this.compactChat?12:16)
          .border_1().border_color(approval?color.slice(0,7)+"55":t.border).bg(t.surface)
          .child(header(r,heading,color,card).pb(10).border_b(1).border_color(t.border))
          .when(change,el=>el.child(roleUpdateCard(this,t,card)))
          .when(card.kind==="question",el=>el.child(this.questionCard(t,card)))
          .when(approval,el=>el
            .child(column().gap(6)
              .child(text(card.tool,t.foreground,13).font_semibold().whitespace_normal())
              .child(text(card.detail,t.foreground,13).whitespace_normal().p(10).bg(t.hover).rounded(8))
              .child(label(t,(en?"Working directory · ":"工作目录 · ")+card.cwd).whitespace_normal()))
            .child(actions()
              .child(button(t,"deny-"+card.id,en?"Deny":"拒绝",()=>this.resolveInteraction(card,"deny"),"danger","x",en?"Deny this request":"拒绝本次请求"))
              .child(button(t,"allow-"+card.id,en?"Allow once":"允许一次",()=>this.resolveInteraction(card,"allow"),"confirm","shield-check",en?"Allow this operation once only":"仅允许本次操作"))));
      }));
  },
};
