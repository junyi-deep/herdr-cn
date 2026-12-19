import { run, window, layout } from "herdr";
import { div } from "gpui-kit";
import { h_flex, v_flex, Textarea } from "gpui-base";
import { row, column, text, label, title, badge, stateColor, button, time, agentIcon, agentName } from "./controls.js";

// Mirrored 5x5 identicons are deterministic across reloads, including for
// Chinese handles. No remote avatar service or personal identifiers leave the app.
const inks = ["#3783c8","#a76127","#11866c","#8a5bc8","#c44371","#567c36","#327c90","#c05237"];
function signature(id) {
  let bits = 2166136261;
  for (const c of id) bits = Math.imul(bits ^ c.codePointAt(0),16777619);
  bits = Math.imul(bits ^ (bits >>> 16),0x85ebca6b);
  bits ^= bits >>> 13;
  return {bits,color:inks[(bits >>> 16) % inks.length]};
}
export const actorColor = id => signature(id).color;
export function avatar(id) {
  const {bits,color} = signature(id);
  return v_flex().flex_none().size(30).rounded(8).bg(color+"1c").items_center().justify_center()
    .children([0,1,2,3,4].map(y => h_flex().children([0,1,2,1,0].map(x =>
      div().size(5).bg((bits >>> (y*3+x)) & 1 || (x===2 && y===2) ? color : "#00000000")))));
}

export function recipients(body,members) {
  const names = new Set(members.map(m => m.id));
  const found = new Set();
  // Treat ambiguous addresses as invalid instead of silently broadcasting.
  for (const match of body.matchAll(/[@＠]([\p{L}\p{N}._-]*)/gu)) {
    const name = match[1];
    if (!names.has(name)) return null;
    found.add(name);
  }
  if (found.size) return [...found];
  return ["*"];
}

// A broadcast is one user action. Keep its per-recipient receipts together
// without merging repeats, older records or identical message text.
export function groupMessages(feed) {
  const rows = [], groups = new Map();
  for (const msg of [...feed].reverse()) {
    if (msg.group && msg.sender==="user") {
      if (!groups.has(msg.group)) {
        groups.set(msg.group,[]);
        rows.push(groups.get(msg.group));
      }
      groups.get(msg.group).push(msg);
    } else rows.push([msg]);
  }
  return rows;
}

function diagnostic(t,body) {
  const separator = body.indexOf(" / ");
  if (separator<0 || !/[\u4e00-\u9fff]/u.test(body.slice(0,separator))) return body;
  const left = body.slice(0,separator), right = body.slice(separator+3);
  const actor = left.match(/^@[^ ]+ · /)?.[0] || "";
  if (t.en) return actor+right;
  return left;
}

function rolePanel(node) {
  if (!node || node.hidden) return false;
  if (node.id==="panel-body") return node.active==="herdr-cn";
  return (node.children ?? []).some(rolePanel);
}

// Textarea.set_value resets the selection to the start on Windows.
function compose(ref,value) {
  ref.set_value(value);
  ref.focus();
  ref.set_selected_range({start:value.length,end:value.length});
}

const state = r => r.status === "failed" ? "init_failed" : r.status;
const who = (t,name) => ["user","system"].includes(name) ? t.state(name) : name==="*" ? t.l("Everyone") : "@"+name;

export const activity = {
  role(id) {
    return this.data.conversations.find(r => r.member===id) || {member:id,status:"initializing"};
  },

  showRole(role) {
    if (!this.view) return;
    this.showPeople = false;
    this.error = "";
    const pane = this.view.pane;
    if (!role) {
      run("terminal.show",{pane});
      this.scroll.scroll_to_item(1);
    } else if (role.terminal) {
      this.hidden.delete(role.member);
      run("terminal.show",{pane,terminal:role.terminal});
    } else {
      this.showPeople = !this.docked && !rolePanel(layout());
      if (this.showPeople && this.view.terminal) run("terminal.show",{pane});
    }
  },

  retry(role) {
    this.mutate({op:"team_retry",...this.scope,id:this.current,member:role.member,owner:role.owner});
  },

  activityTabs(t) {
    const {l} = t, active = this.view?.terminal;
    // The dock opens the same terminal from a separate view instance.
    // Reopening there also restores the tab after leaving the terminal.
    if (active && active !== this.lastTerminal) {
      const role = this.data.conversations.find(r => r.terminal === active);
      if (role) this.hidden.delete(role.member);
    }
    this.lastTerminal = active;
    const roles = this.data.team.crew.members.map(p => this.role(p.id))
      .filter(r => !this.hidden.has(r.member) || (active && active===r.terminal));
    const selected = roles.findIndex(r => active && active===r.terminal)+1;
    if (selected!==this.tabIndex) {this.tabIndex=selected;this.tabs.scroll_to_item(selected);}
    return h_flex().h(44).w_full().flex_none().items_center().px(9).gap(5).border_b(1).border_color(t.border)
      .child(h_flex().id("cn-role-tabs").min_w(0).flex_1().items_center().gap(4)
        .overflow_x_scrollbar().mode("hover").track_scroll(this.tabs)
        .child(button(t,"feed",l("Feed"),() => this.showRole(null),!active && !this.showPeople?"on":"plain").flex_none())
        .children(roles.map(r => {
          const on = active && active === r.terminal;
          const tip = "@"+r.member+" · "+t.state(state(r));
          return h_flex().items_center().rounded(9).flex_none().when(on,e=>e.bg(t.selected))
            .child(button(t,"role-"+r.member,"@"+r.member,() => this.showRole(r),"plain","terminal",tip)
              .max_w(152).pr(5).text_color(on?t.foreground:t.muted)
              .child(div().size(6).rounded_full().bg(stateColor(t,state(r)))))
            .child(button(t,"hide-"+r.member,l("Close"),() => {
              this.hidden.add(r.member);
              if (on) this.showRole(null);
            },"icon","x",l("Close role tab")+" · @"+r.member).px(3));
        })))
      .when(!rolePanel(layout()) || this.showPeople,el=>el.child(button(t,"people",l("View roles"),() => {
        const show = !this.showPeople;
        if (active) this.showRole(null);
        this.showPeople = show;
        this.scroll.scroll_to_item(0);
      },"icon","team").when(this.showPeople,el => el.bg(t.selected))));
  },

  memberCards(t) {
    const {l} = t, team = this.data.team, members = team.crew.members;
    return column().gap(10)
      .child(row().justify_between()
        .child(title(t,l("Role sessions")+" · "+members.length))
        .child(row().gap(3)
          .when(members.length<64,el => el.child(button(t,"live-add",l("Add role"),() => this.addToSession(team),"icon","plus")))
          .child(button(t,"hide-people",l(this.docked?"Hide panel":"Back to activity"),() => {
            if (this.docked) run("layout.hide",{id:"panel"}); else this.showPeople=false;
          },"icon","x"))))
      .when(!members.length,el => el.child(label(t,l("No roles yet"))))
      .children(members.map(p => {
        const r = this.role(p.id), active = r.terminal && this.view?.terminal===r.terminal;
        return column().gap(6).p(10).border_1().rounded(12).border_color(active ? t.accent:t.border)
          .child(h_flex().gap(7).items_center()
            .child(avatar(p.id))
            .child(v_flex().flex_1().min_w(0)
              .child(button(t,"show-"+p.id,"@"+p.id,() => this.showRole(r),"plain",null,"@"+p.id+" · "+t.state(state(r)))
                .justify_start().text_color(actorColor(p.id)).px(0).h(23))
              .child(badge(t,state(r))))
            .when(!!r.session,el=>el.child(button(t,"copy-"+p.id,l("Copy session ID"),cx => cx.write_to_clipboard(r.session),"icon","files",l("Copy session ID")+" · "+r.session)))
            .when(!!r.terminal,el => el.child(button(t,"open-"+p.id,l("Terminal"),() => this.showRole(r),"icon","terminal",l("Open terminal")+" · @"+p.id))))
          .child(row().child(agentIcon(p.agent)).child(label(t,agentName(p.agent))).child(label(t,p.role)))
          .when(!!r.error,el=>el.child(text(diagnostic(t,r.error),t.blocked,12).tooltip(r.error)))
          .when(r.retryable,el=>el.child(button(t,"retry-"+p.id,l("Reinitialize"),() => this.retry(r),"","play",l("Reinitialize")+" · @"+p.id)));
      }));
  },

  deliveryStatus(t,items) {
    const first = items[0];
    if (!first.group) return badge(t,first.state);
    const ok = items.filter(m => ["processed","written","received"].includes(m.state)).length;
    const details = items.map(m => "@"+m.recipient+" · "+t.state(m.state)).join("\n");
    const problem = items.find(m => ["failed","uncertain","cancelled"].includes(m.state));
    const summary = problem?.state || (ok===items.length ? "processed" : "delivering");
    return h_flex().items_center().gap(5).tooltip(details)
      .child(badge(t,summary))
      .child(label(t,ok+"/"+items.length));
  },

  feed(t) {
    const {l} = t, {team,feed,more} = this.data;
    const page = n => { this.offset=n; this.scroll.scroll_to_item(1); };
    return column().gap(18)
      .when(more || this.offset,el=>el.child(row().justify_center()
        .when(more,r=>r.child(button(t,"older",l("Earlier"),() => page(this.offset+1),"plain","chevron-left")))
        .when(this.offset,r=>r.child(button(t,"newer",l("Later"),() => page(this.offset-1),"plain","chevron-right")))))
      .children(groupMessages(feed).map(items => {
        const msg = items[0], stamp = time(msg.created);
        const today = stamp.slice(0,10) === time(Date.now()/1000).slice(0,10);
        const clock = () => label(t,today ? stamp.slice(-8,-3) : stamp.slice(0,-3)).tooltip(stamp);
        if (msg.sender==="system" && msg.kind==="event") {
          const parts = msg.body.split(" / ");
          return row().gap(8).justify_center().child(clock()).child(label(t,parts[t.en?1:0] || parts[0]));
        }
        const incoming = msg.sender!=="user" && msg.sender!=="system";
        const question = msg.kind==="question";
        const to = msg.broadcast ? l("Everyone") : items.map(m=>who(t,m.recipient)).join(" ");
        return h_flex().items_start().gap(12).w_full().min_w(0).flex_none().child(avatar(msg.sender))
          .child(column().flex_1().gap(5)
            .child(row().gap(8)
              .child(text(who(t,msg.sender),actorColor(msg.sender),13.5).font_semibold())
              .child(label(t,"→ "+to).truncate().tooltip(to)).child(clock())
              .when(question,e=>e.child(badge(t,"question")))
              .when(msg.sender==="user",e=>e.child(this.deliveryStatus(t,items)))
              .when(incoming,e=>e.child(button(t,"reply-"+msg.id,l("Reply"),()=>{
                const ref=this.chat.body.ref;
                const body=ref.value();
                compose(ref,recipients(body,team.crew.members)?.includes(msg.sender) ? body : "@"+msg.sender+" "+body);
              },"icon","square-pen",l("Reply")+" · @"+msg.sender).h(24).px(4))))
            .child(text(msg.sender==="system" ? diagnostic(t,msg.body) : msg.body,t.foreground,13.5).py(3)
              .when(question,el=>el.bg(t.working.slice(0,7)+"13").rounded(10).px(11).py(10)))
            .children(items.filter(m=>m.error || ["failed","uncertain","cancelled"].includes(m.state)).map(m=>
              column().gap(4)
                .child(text("@"+m.recipient+" · "+(m.error ? diagnostic(t,m.error) : t.state(m.state)),t.blocked).tooltip(m.error || t.state(m.state)))
                .when(m.state==="uncertain",el=>el.child(row()
                  .child(label(t,l("Check the terminal before marking this message as checked.")))
                  .child(button(t,"ack-"+m.id,l("Checked"),()=>this.mutate({op:"team_ack",...this.scope,id:team.id,message:m.id}),"","check")))))));
      }))
      .when(!team.crew.members.length,el=>el.child(row().justify_center().pt(48)
        .child(button(t,"invite",l("Add role"),() => this.addToSession(team),"","plus"))));
  },

  sendNote() {
    const {team} = this.data, ref = this.chat.body.ref, body = ref.value().trim();
    if (!team || !this.view?.active || this.view.id!==team.id || this.view.terminal || this.form || this.showPeople) return;
    if (!body) { ref.focus(); return; }
    const to = recipients(body,team.crew.members);
    if (!to) { this.composeError = this.t.l("Check the @member name."); ref.focus(); return; }
    this.mutate({op:"team_chat",...this.scope,id:team.id,expected_crew:team.crew,body,recipients:to},() => {
      ref.set_value("");
      this.sent = true; this.offset = 0;
    });
    ref.focus();
  },

  chatBox(t) {
    const {l} = t, n = this.chat.body, ref = n.ref, body = ref.value(), members = this.data.team.crew.members;
    const to = recipients(body,members);
    const tail = body.match(/[@＠]([\p{L}\p{N}._-]*)$/u);
    const matches = tail ? members.filter(p=>p.id.startsWith(tail[1])).slice(0,5) : [];
    const target = this.composeError || (!to ? l(matches.length?"Choose a member":"Check the @member name.") : to[0] === "*" ? l("Everyone") : to.map(id => "@"+id).join(" "));
    const shortcut = l(window()?.platform==="macos" ? "⌘ Enter to send":"Ctrl+Enter to send");
    const enabled = !!(body.trim() && to);
    return column().gap(7).px(16).pb(15).pt(6).items_center()
      .when(this.offset>0 || this.unread,el=>el.child(button(t,"latest",l("Back to latest"),() => {
        this.unread=false; this.offset=0; this.scroll.scroll_to_item(1);
      },"","chevron-down")))
      .when(matches.length,el => el.child(row().w_full().max_w(940).children(matches.map(p =>
        button(t,"mention-"+p.id,"@"+p.id,() => {
          compose(ref,body.slice(0,tail.index)+"@"+p.id+" ");
        },"",p.agent)))))
      .child(column().max_w(940).gap(6).p(10).rounded(16).bg(t.surface).border_1().border_color(n.active?t.accent:t.input)
        .child(Textarea.new(ref).w_full().min_h(47).px(5).py(4).text_size(13.5).text_color(t.foreground).accessibility_label(l("Message")))
        .child(h_flex().items_center().gap(8)
          .child(text(target,(!to && !matches.length) || this.composeError ? t.blocked : t.muted,12).flex_1().px(5).truncate().tooltip(target))
          .when(!this.compactChat,el=>el.child(label(t,shortcut)))
          .child(button(t,"team-send",l("Send"),() => this.sendNote(),"primary","play",l("Send")+" · "+target+" · "+shortcut)
            .when(!enabled,el=>el.opacity(0.45)))));
  },
};
