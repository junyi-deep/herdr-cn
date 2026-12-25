import { svg } from "gpui-kit";
import { h_flex, Input } from "gpui-base";
import { button, column, fields, label, text } from "./controls.js";
import { picker } from "./members.js";
import { avatar, avatarPreset, portraits, validText } from "./portraits.js";
export { avatar, avatarPreset };

export function initAvatar(form,m,key) {
  const id=key+"-avatar";
  m.avatarInput=fields({body:m.avatar.startsWith("text:") ? m.avatar.slice(5) : ""},[],
    {body:"Aa / 🌱"});
  const ref=m.avatarInput.body.ref;
  m.applyAvatar=()=>{
    if(form.menu!==id) return;
    const value=ref.value().trim();
    if(!validText(value)) { ref.focus(); return; }
    m.avatar="text:"+value;
    form.menu=null;
  };
  ref.on("change",(_e,cx)=>cx.notify());
  ref.on("submit",(_e,cx)=>{m.applyAvatar();cx.notify();});
}

export function avatarPicker(t,form,m,key) {
  const id=key+"-avatar", open=form.menu===id;
  const profile={id:m.member?.id ?? m.input.id.ref.value().trim(),role:m.input.role.ref.value()};
  const name=t.en?"Avatar":"头像";
  const automatic=(t.en?"Auto · ":"自动 · ")+portraits.get(avatarPreset(profile))[t.en?1:0];
  const trigger=button(t,id,name,()=>form.menu=open?null:id,"icon",null,
    (t.en?"Change avatar":"更换头像")+" · @"+profile.id)
    .h(34).w_full().px(4).gap(4).rounded(10).bg(open?t.hover:t.surface).border_color(open?t.accent:t.input)
    .child(avatar(t,{...profile,avatar:m.avatar},26))
    .child(svg("mods/workspace-chrome/chevron-down.svg").size(12).flex_none());
  const choose=value=>{m.avatar=value;form.menu=null;};
  return column().gap(4).w(56).child(label(t,name))
    .child(picker(form,t,id,h_flex().w_full().child(trigger),()=>{
      const input=m.avatarInput.body;
      const value=input.ref.value().trim();
      const valid=validText(value);
      const apply=t.en?"Use custom avatar":"应用自定义头像";
      const error=t.en?"Use 1–8 characters without spaces, slashes or colons.":"请输入 1–8 个字符，不含空格、斜杠或冒号。";
      return column().p(3).gap(7)
        .child(button(t,id+"-auto",automatic,()=>choose(""),m.avatar?"plain":"on",m.avatar?null:"check")
          .aria_selected(!m.avatar).w_full().px(7).rounded(8).justify_start())
        .child(h_flex().flex_wrap().w_full().gap(4).children([...portraits].map(([slug,names])=>{
          const selected=m.avatar==="preset:"+slug;
          const title=names[t.en?1:0];
          return button(t,id+"-"+slug,title,()=>choose("preset:"+slug),"icon")
            .aria_selected(selected).size(44).p(3).flex_none().rounded(10)
            .when(selected,el=>el.bg(t.selected).border_color(t.input))
            .child(avatar(t,{avatar:"preset:"+slug},34));
        })))
        .child(label(t,t.en?"Custom text or emoji":"自定义文字或表情"))
        .child(h_flex().w_full().gap(4).items_center()
          .child(Input.new(input.ref).flex_1().min_w(0).h(32).px(8).text_size(13)
            .accessibility_label(t.en?"Custom avatar":"自定义头像").text_color(t.foreground)
            .bg(t.surface).border_1().border_color(input.active?t.accent:t.input).rounded(8))
          .when(valid,el=>el.child(avatar(t,{avatar:"text:"+value},28)))
          .child(button(t,id+"-apply",apply,m.applyAvatar,"icon","check")
            .flex_none().rounded(8).when(valid,el=>el.bg(t.selected).text_color(t.accent))))
        .when(value && !valid,el=>el.child(text(error,t.blocked,11.5)));
    },214));
}
