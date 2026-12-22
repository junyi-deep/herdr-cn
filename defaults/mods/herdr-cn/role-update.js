// The host supplies the immutable proposal. Render only the three editable
// profile fields as plain text, never as tool approval details or form inputs.
import { actions, button, column, label, text } from "./controls.js";

const fields=["display_name","role","prompt"];

export function validRoleUpdate(team,card) {
  const {target,before,after}=card;
  const person=team.crew.members.find(m=>m.id===target);
  if (!person || card.kind!=="role_update" || card.live!==true || !card.id || !card.owner ||
      !Number.isFinite(card.expires) || card.expires*1000<=Date.now() || !before || !after) return false;
  const keys=Object.keys(before);
  return keys.length>0 && keys.length===Object.keys(after).length && keys.every(k=>
    fields.includes(k) && typeof before[k]==="string" && typeof after[k]==="string" &&
    before[k]===(person[k] ?? "") && before[k]!==after[k]);
}

export function roleUpdateCard(view,t,card) {
  const {l,en}=t;
  const names={display_name:l("Display name"),role:l("Role"),prompt:l("Prompt")};
  const identity="@"+card.member+" → @"+card.target;
  const deny=en?"Decline":"拒绝修改", apply=en?"Apply changes":"确认修改";
  const value=(key,next)=>{
    const body=(next?card.after:card.before)[key];
    const placeholder=next?(en?"Clear":"清空"):(en?"Not set":"未设置");
    return column().gap(3).p(9).rounded(8).bg(next?t.selected:t.hover)
      .child(label(t,next?(en?"Proposed":"修改后"):(en?"Current":"当前")))
      .child(text(body || placeholder,body?t.foreground:t.muted,13).w_full().whitespace_normal());
  };
  return column().gap(10)
    .child(text(identity,t.foreground,14).font_semibold().w_full().whitespace_normal())
    .children(fields.filter(k=>Object.hasOwn(card.after,k)).map(k=>
      column().gap(5).child(text(names[k],t.foreground,13).font_medium())
        .child(value(k,false)).child(value(k,true))))
    .child(label(t,en?"Only these fields will change. Permissions and sessions stay the same.":
      "仅应用上方修改，权限与会话保持不变。").w_full().whitespace_normal())
    .child(actions()
      .child(button(t,"role-deny-"+card.id,deny,()=>view.resolveInteraction(card,"deny"),
        "","x",deny+" · "+identity))
      .child(button(t,"role-apply-"+card.id,apply,()=>view.resolveInteraction(card,"allow"),
        "confirm","check",apply+" · "+identity)));
}
