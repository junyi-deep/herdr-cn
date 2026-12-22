import { div, svg } from "gpui-kit";
import { h_flex, Popup, ScrollHandle } from "gpui-base";
import { column, button, label, text, agentName } from "./controls.js";
import { avatar } from "./avatars.js";

export const composerWidth=900;

// Give the handle its own share of the line. A long display name must not
// obscure which @address will actually be inserted into the draft.
function recipientName(t,p) {
  const handle="@"+p.id;
  return h_flex().flex_1().min_w(0).items_center().gap(6)
    .child(text(p.display_name || handle,t.foreground,12.5).font_medium().truncate())
    .when(!!p.display_name,el=>el.child(label(t,handle).max_w("48%").truncate()));
}

// Use the exact same tokens for the chooser, autocomplete and delivery.
// An incomplete or unknown address must never turn into a broadcast.
const mentionPattern=/[@＠]([\p{L}\p{N}._-]*)/gu;
export const hasMessage=body=>!!body.replace(mentionPattern,"").trim();

export function addresses(body,members) {
  const names = new Set(members.map(m=>m.id));
  const selected = new Set(), tokens = [];
  let invalid = false;
  for (const match of body.matchAll(mentionPattern)) {
    if (!names.has(match[1])) { invalid = true; continue; }
    selected.add(match[1]);
    tokens.push(match);
  }
  return {selected,tokens,invalid};
}

// Keep typed mentions in place. Only edit the chosen addresses, preserving
// line breaks, selection and any unresolved @token that still needs attention.
function toggleAddress(ref,tokens,id,remove) {
  let body=ref.value(), {start,end}=ref.selected_range();
  if (!remove) {
    const offset=body.match(/^(?:[@＠][\p{L}\p{N}._-]+ )*/u)[0].length;
    const prefix="@"+id+" ";
    body=body.slice(0,offset)+prefix+body.slice(offset);
    if (start>=offset) start+=prefix.length;
    if (end>=offset) end+=prefix.length;
  } else {
    for (const token of [...tokens].reverse()) {
      if (id && token[1]!==id) continue;
      const from=token.index;
      let until=from+token[0].length;
      if (body[until]===" " && (!from || body[from-1]===" ")) until++;
      body=body.slice(0,from)+body.slice(until);
      const shift=pos=>pos-Math.max(0,Math.min(pos,until)-from);
      start=shift(start);end=shift(end);
    }
  }
  if (body===ref.value()) return;
  ref.set_value(body);
  ref.set_selected_range({start,end});
}

const sizeKey="recipient-picker-size";
function savedSize(previous) {
  try {
    const size=JSON.parse(localStorage.getItem(sizeKey));
    if ((size?.width===null || Number.isFinite(size?.width)) && Number.isFinite(size?.height)) return size;
  } catch {}
  return previous || {width:null,height:4*36-2};
}

// The popup grows up and right from the composer. Keep preferred dimensions
// separate from the bounds imposed by a short list or a small workspace.
function recipientLayout(view,t,members,mention=false) {
  const step=mention ? 34:36, total=members.length*step-2;
  const names=members.map(p=>(p.display_name ? p.display_name+"  ":"")+"@"+p.id);
  const key=JSON.stringify([t.zoom,names]);
  if (view.recipientWidths?.key!==key) view.recipientWidths={key,values:[]};
  const widths=view.recipientWidths;
  // Use approximate glyph widths only for the first frame. A non-shrinking
  // label measures the actual font, including mixed CJK and proportional Latin.
  const natural=names.map((value,i)=>widths.values[i] ??
    [...value].reduce((n,c)=>n+(c.codePointAt(0)>255 ? 13:7),0));
  const auto=Math.min(360,Math.ceil(Math.max(...natural,0))+100);
  const measure=i=>div().absolute().left(0).top(0).opacity(0).h(0).overflow_hidden()
    .child(text(names[i],t.foreground,12.5).font_medium().whitespace_nowrap().flex_none()
      .id("cn-recipient-measure-"+i).on_size_change(({width},cx)=>{
        const actual=Math.ceil(width/t.zoom);
        if(view.recipientWidths===widths && actual>0 && widths.values[i]!==actual) {
          widths.values[i]=actual;cx.notify();
        }
      }));
  const maxWidth=Math.max(1,(view.chatWidth || 276)-16);
  const maxHeight=Math.max(34,Math.floor(view.scroll.viewport_size().height/t.zoom));
  const fit=({width,height})=>({
    width:Math.min(maxWidth,Math.max(width==null ? 168:190,Math.round(width ?? auto))),
    height:Math.min(total,maxHeight,Math.max(34,Math.round(height))),
  });
  view.recipientSize ??= savedSize();
  const size=fit({...view.recipientSize,height:mention && view.recipientSize.height===142 ? 4*34-2:view.recipientSize.height});
  const save=()=>{
    try { localStorage.setItem(sizeKey,JSON.stringify(view.recipientSize)); } catch {}
  };
  const resize=(start,dx,dy,cx)=>{
    const next=fit({width:dx===0 ? start.preferred.width:start.width+dx,height:start.height+dy});
    const preferred={
      width:next.width===start.width ? start.preferred.width : next.width,
      height:next.height===start.height ? start.preferred.height : next.height,
    };
    if (view.recipientSize.width===preferred.width && view.recipientSize.height===preferred.height) return;
    view.recipientSize=preferred;
    cx.notify();
  };
  const tip=t.en?"Drag or use arrow keys to resize recipients":"拖动或用方向键调整收件列表宽高";
  const grip=column().id("cn-recipient-resize").role("splitter").tab_index(0)
    .accessibility_label(tip).tooltip(tip).cursor_nesw_resize()
    .size(30).gap(2).items_end().justify_center().pr(7).rounded(8)
    .border_1().border_color("#00000000").focus(s=>s.border_color(t.accent)).hover(s=>s.bg(t.hover))
    .on_key_down(({key},cx)=>{
      const delta={left:[-24,0],right:[24,0],up:[0,36],down:[0,-36]}[key];
      if (!delta) return;
      cx.stop_propagation();
      resize({...size,preferred:view.recipientSize},...delta,cx);
      save();
    })
    .on_mouse_down("left",({position},cx)=>{
      view.recipientDrag={...position,...size,preferred:view.recipientSize};
      cx.stop_propagation();
    })
    .on_window_mouse_move(({position,pressed_button},cx)=>{
      const drag=view.recipientDrag;
      if (!drag) return;
      if (pressed_button!=="left") { view.recipientDrag=null; save(); return; }
      resize(drag,(position.x-drag.x)/t.zoom,(drag.y-position.y)/t.zoom,cx);
    })
    .on_window_mouse_up("left",()=>{
      if (view.recipientDrag) { view.recipientDrag=null; save(); }
    })
    .children([3,2,1].map(n=>h_flex().gap(2).children(
      Array.from({length:n},()=>div().size(3).rounded_full().bg(t.muted)))));
  return {...size,grip,measure,scroll:size.height<total};
}

// Native text offsets and JS slices both use UTF-16. Only replace the mention
// at the caret so that editing a previous paragraph keeps the rest of it.
export const mentions = {
  initMentions(cx) {
    this.mentionScroll = ScrollHandle.new();
    this.recipientScroll = ScrollHandle.new();
    cx.bind_keys?.(["up","down","escape"].map(key=>({
      keystroke:key,action:"herdr_mention_"+key,context:"HerdrMention > Input",
    })));
  },

  mentionAtCaret() {
    if (this.menu==="recipients") return;
    const ref = this.chat.body.ref, body = ref.value(), {start,end} = ref.selected_range();
    if (start!==end) return;
    const token = body.slice(0,end).match(/[@＠]([\p{L}\p{N}._-]*)$/u);
    if (!token) return;
    const query = token[1].toLowerCase();
    const matches = this.data.team.crew.members.filter(p=>[p.id,p.display_name,p.role]
      .some(s=>s && s.toLowerCase().includes(query)));
    if (!matches.length) return;
    // A completed address wins over another role that merely contains it.
    const exact = matches.findIndex(p=>p.id===token[1]);
    if (exact>0) matches.unshift(...matches.splice(exact,1));
    const key = JSON.stringify([body,end,matches.map(p=>p.id)]);
    if (this.mentionDismissed?.key===key) return;
    return {key,body,start:token.index,end,matches,index:this.mentionKey===key ? this.mentionIndex : 0};
  },

  recipientPicker(t,target,to,bad,explicitOnly=false) {
    const open=this.menu==="recipients", ref=this.chat.body.ref, body=ref.value();
    const team=this.data.team, members=team.crew.members;
    const names=to?.length>1 ? " · "+to.map(id=>"@"+id).join(" ") : "";
    const title=(t.en?"Choose recipients":"选择收件人")+" · "+target+names;
    // Both regions receive outside presses during capture. A press on either
    // the trigger or a row must still reach that control's click handler.
    let outside=0;
    const dismiss=(event,cx)=>{
      if (event.button==="left" && ++outside===2 && this.menu==="recipients") {
        this.menu=null;cx.notify();
      }
    };
    const trigger=button(t,"recipients",target,()=>{
      this.menu=open?null:"recipients";
      if (!open) {
        this.recipientSize=savedSize(this.recipientSize);
        this.recipientDrag=null;
        this.recipientScroll.scroll_to_item(0);
      }
    },open?"on":"plain",this.compactChat?null:"team",title).aria_selected(open).px(6).h(30).gap(4)
      .bg(open?t.selected:t.hover).text_color(bad?t.blocked:open?t.accent:t.foreground)
      .child(svg("mods/workspace-chrome/chevron-down.svg").size(13).flex_none())
      .when(open,el=>el.on_mouse_down_out(dismiss).on_window_mouse_up("left",()=>outside=0));
    const popup=Popup.new("cn-recipient-popup",trigger).anchor("bottom_left").max_w_full();
    if (open) {
      const {selected,tokens}=addresses(body,members);
      const choose=id=>{
        if (this.menu!=="recipients" || this.data.team!==team || ref.value()!==body) return;
        toggleAddress(ref,tokens,id,!id || selected.has(id));
        // Unchecking the last person does not grant permission to broadcast.
        this.requireRecipient=!!id;
        if (!id) { this.menu=null;ref.focus(); }
      };
      const mark=el=>el.bg(t.selected).child(svg("mods/workspace-chrome/check.svg").size(16).flex_none().text_color(t.accent));
      const everyone=to?.[0]==="*";
      const {width,height,grip,measure,scroll}=recipientLayout(this,t,members);
      const list=column().id("cn-recipient-list").gap(2).h(height)
        .when(scroll,el=>el.overflow_y_scrollbar().mode("always").track_scroll(this.recipientScroll).pr(9))
        .children(members.map((p,i)=>{
          const on=selected.has(p.id), handle="@"+p.id;
          const name=p.display_name || handle;
          const tip=(p.display_name?p.display_name+" · ":"")+handle+" · "+p.role;
          return button(t,"recipient-member-"+p.id,name,()=>choose(p.id),"icon",null,tip)
            .aria_selected(on).w_full().h(34).px(6).gap(6).flex_none().justify_start().relative().child(measure(i))
            .child(avatar(t,p,24)).child(recipientName(t,p))
            .when(!on,el=>el.pr(28)).when(on,mark);
        }));
      popup.content(column().w(width).mb(6).p(6).gap(4).rounded(12)
        .border_1().border_color(t.border).bg(t.popover || t.surface).shadow_md()
        .on_mouse_down_out(dismiss).on_scroll_wheel((_e,cx)=>cx.stop_propagation())
        .child(h_flex().gap(4).pb(4).border_b(1).border_color(t.border)
          .when(explicitOnly,el=>el.child(label(t,t.l("Choose a member")).flex_1().truncate()))
          .when(!explicitOnly,el=>el.child(button(t,"recipient-all",t.l("Everyone"),()=>choose(null),"plain","team")
            .aria_selected(everyone).flex_1().px(6).gap(4).child(h_flex().flex_1()).when(everyone,mark)))
          .child(grip))
        .child(list));
    }
    return h_flex().min_w(0).flex_1().child(popup);
  },

  mentionMove(key,cx) {
    const menu = this.mentionAtCaret();
    if (!menu) return;
    if (key==="escape") this.mentionDismissed = menu;
    else {
      this.mentionKey = menu.key;
      this.mentionIndex = Math.min(menu.matches.length-1,Math.max(0,menu.index+(key==="up" ? -1 : 1)));
      this.mentionScroll.scroll_to_item(this.mentionIndex);
    }
    cx.stop_propagation();
    cx.notify();
  },

  acceptMention(menu,index=menu.index) {
    const ref = this.chat.body.ref;
    if (ref.value()!==menu.body) return;
    const existing = menu.body.slice(menu.start+1).match(/^[\p{L}\p{N}._-]*/u)[0];
    const suffix = menu.body.slice(this.data.team.crew.members.some(p=>p.id===existing)
      ? menu.start+existing.length+1 : menu.end);
    const prefix = menu.body.slice(0,menu.start)+"@"+menu.matches[index].id;
    const space = /^\s/u.test(suffix) ? "" : " ";
    const caret = prefix.length+(space || suffix.startsWith(" ") ? 1 : 0);
    ref.set_value(prefix+space+suffix);
    ref.focus();
    ref.set_selected_range({start:caret,end:caret});
    this.mentionKey = this.mentionDismissed = null;
  },

  mentionPopup(t,editor,menu) {
    const popup = Popup.new("cn-mentions",editor).w_full().max_w(composerWidth).anchor("bottom_left");
    if (this.mentionDismissed && this.mentionDismissed.body!==this.chat.body.ref.value()) this.mentionDismissed = null;
    if (!menu) return popup;
    if (this.mentionKey!==menu.key) {
      this.mentionKey = menu.key;
      this.mentionIndex = 0;
      this.mentionScroll.scroll_to_item(0);
    }
    const {matches,index} = menu;
    const {width,height,grip,measure,scroll}=recipientLayout(this,t,matches,true);
    const list = column().id("cn-mentions-list").gap(2).h(height).flex_1().min_w(0)
      .when(scroll,el=>el.overflow_y_scrollbar().mode("always").track_scroll(this.mentionScroll).pr(9))
      .children(matches.map((p,i)=>{
        const name = (p.display_name ? p.display_name+"  " : "")+"@"+p.id;
        return button(t,"mention-"+p.id,name,()=>this.acceptMention(menu,i),
          "icon",p.agent,name+" · "+p.role+" · "+agentName(p.agent))
          .aria_selected(i===index).h(32).px(6).w_full().flex_none().justify_start().relative()
          .child(measure(i)).child(recipientName(t,p))
          .when(i===index,el=>el.bg(t.selected)
            .child(svg("mods/workspace-chrome/check.svg").size(14).flex_none().text_color(t.accent)))
          .when(i!==index,el=>el.pr(26));
      }));
    return popup.content(h_flex().items_start().w(width).mb(6).p(6).rounded(12)
      .border_1().border_color(t.border).bg(t.popover || t.surface).shadow_md()
      .on_mouse_down_out((_e,cx)=>{this.mentionDismissed=menu;cx.notify();})
      .on_scroll_wheel((_e,cx)=>cx.stop_propagation()).child(list).child(grip));
  },
};
