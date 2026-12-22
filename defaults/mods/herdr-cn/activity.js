import { cn, run, layout } from "herdr";
import { div } from "gpui-kit";
import { h_flex, v_flex, Textarea } from "gpui-base";
import { row, column, text, label, title, badge, stateColor, button, time, agentIcon, agentName } from "./controls.js";
import { avatar } from "./avatars.js";
import { addresses, hasMessage, composerWidth } from "./mentions.js";
import { layoutOf, leaves } from "./team-layout.js";
import { openLaunch } from "./launch-args.js";
import { batchControls } from "./team-batch.js";
import { extras, review, special, tools } from "./composer.js";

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
function identicon(t,id) {
  const {bits,color} = signature(id);
  const ink = id==="user" ? t.foreground : id==="system" ? t.muted : color;
  return v_flex().flex_none().size(30).rounded(8).bg(t.selected).items_center().justify_center()
    .children([0,1,2,3,4].map(y => h_flex().children([0,1,2,1,0].map(x =>
      div().size(4).bg((bits >>> (y*3+x)) & 1 || (x===2 && y===2) ? ink : "#00000000")))));
}

export function recipients(body,members,requireRecipient=false) {
  const {selected,invalid}=addresses(body,members);
  if (invalid) return null;
  if (selected.size) return [...selected];
  if (requireRecipient) return [];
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

// Seen turns affect presentation only. Confirmation requests still compare
// the original role.status with the current CLI state and route.
function state({status,display_status}) {
  if ((status==="idle" || status==="done") && (display_status==="idle" || display_status==="done"))
    return display_status;
  return status==="failed" ? "init_failed" : status==="exited" ? "offline" : status;
}

// Keep the indicator in step with sheet-side's teamStatus, independent of
// the member that will receive focus when the tab is opened.
const priority = {
  waiting_permission:6,waiting_input:6,blocked:6,waiting_auth:6,
  uncertain:5,init_failed:5,disconnected:5,error:5,
  working:4,running:4,waiting_startup:4,initializing:4,recovering:4,
  done:3,idle:1,ready:1,
};
function groupState(group) {
  let top="idle";
  for (const role of group) {
    const next=state(role);
    if ((priority[next] ?? 2) > (priority[top] ?? 2)) top=next;
  }
  return top;
}
const who = (t,name) => ["user","system"].includes(name) ? t.state(name) : name==="*" ? t.l("Everyone") : "@"+name;

export const activity = {
  role(id) {
    return this.data.conversations.find(r => r.member===id) || {member:id,status:"initializing"};
  },

  layoutGroups() {
    return layoutOf(this.data.team).map(tab=>leaves(tab).map(id=>{
      const r=this.role(id);
      const shell=this.view?.shells?.[id];
      if (id.startsWith("@shell-") || (!r.closed && ["offline","exited"].includes(r.status) && shell?.owner===r.owner))
        return {member:id,shell:true,terminal:shell?.terminal,owner:shell?.owner,status:shell?"ready":"offline"};
      return r;
    }).filter(r=>!r.closed));
  },

  memberName(id) {
    if (id.startsWith("@shell-")) return this.t.l("Terminal");
    const member = this.data.team.crew.members.find(p=>p.id===id);
    return member?.display_name || "@"+id;
  },

  showRole(role,openShell=false) {
    if (!this.view) return;
    this.showPeople = false;
    this.error = "";
    const pane = this.view.pane;
    if (!role) {
      run("terminal.show",{pane});
      this.scroll.scroll_to_item(1);
    } else if (role.shell || (!role.closed && ["offline","exited"].includes(role.status))) {
      try {
        const id=this.current, {member,owner}=role;
        const view=cn({op:"team_views"}).find(v=>v.active && v.page==="team" && v.pane===pane && v.id===id &&
          v.space===this.scope.space && v.project===this.scope.project);
        if (!view || !owner) return this.fail("This role is not ready.");
        const shell=view.shells?.[member];
        let terminal=shell?.owner===owner && shell.terminal;
        if (!shell && openShell && ["exited","offline"].includes(role.status) && !role.shell) {
          const current=cn({op:"team_snapshot",...this.scope,id,size:1}).conversations.find(r=>r.member===member);
          if (current?.owner!==owner || current.status!==role.status || current.closed)
            return this.fail("Role changed. Reopen the editor.");
          terminal=cn({op:"team_shell",...this.scope,id,member,owner})?.terminal;
        }
        if (!terminal) return this.fail("This role is not ready.");
        this.hidden.delete(role.member);
        run("terminal.show",{pane,terminal});
      } catch(e) {
        this.error=String(e.message ?? e)+(this.t.en?" · Check the terminal before trying again.":" · 请核对终端后再手动点击。");
      }
    } else if (role.terminal) {
      // A stale tab or card can outlive a role replacement. Check the
      // clicked member/owner in addition to the host's live Core labels.
      const id=this.current;
      try {
        const visible=cn({op:"team_views"}).some(v=>v.active && v.id===id && v.pane===pane &&
          v.space===this.scope.space && v.project===this.scope.project);
        const sessions=visible && cn({op:"team_snapshot",...this.scope,id,size:1}).conversations;
        if (!role.owner || !sessions || !sessions.some(r=>r.member===role.member &&
            r.owner===role.owner && r.terminal===role.terminal)) {
          this.cache=null;
          return this.fail("This role is not ready.");
        }
      } catch(e) { this.cache=null;return this.fail(String(e.message ?? e)); }
      this.hidden.delete(role.member);
      run("terminal.show",{pane,terminal:role.terminal});
    } else {
      this.showPeople = !this.docked && !rolePanel(layout());
      if (this.showPeople && this.view.terminal) run("terminal.show",{pane});
    }
  },

  retry(role,review) {
    this.launch({op:"team_retry",...this.scope,id:this.current,member:role.member,owner:role.owner},review);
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
    const layoutKey=JSON.stringify(layoutOf(this.data.team),["axis","a","b"]);
    if (this.tabsLayout && layoutKey!==this.tabsLayout) this.hidden.clear();
    this.tabsLayout=layoutKey;
    const isActive = r => active && r.terminal===active;
    const groups = this.layoutGroups().map((group,i)=>({group,tabName:this.data.team.tab_names?.[i]}))
      .filter(({group}) => group.some(r => !this.hidden.has(r.member) || isActive(r)));
    const selected = groups.findIndex(({group})=>group.some(isActive))+1;
    if (selected!==this.tabIndex) {this.tabIndex=selected;this.tabs.scroll_to_item(selected);}
    return h_flex().h(44).w_full().flex_none().items_center().px(this.compactChat?6:10).gap(4).border_b(1).border_color(t.border)
      .child(h_flex().id("cn-role-tabs").min_w(0).flex_1().items_center().gap(4)
        .overflow_x_scrollbar().mode("hover").track_scroll(this.tabs)
        .child(button(t,"feed",l("Feed"),() => this.showRole(null),!active && !this.showPeople?"on":"plain")
          .aria_selected(!active && !this.showPeople).flex_none())
        .children(groups.map(({group,tabName}) => {
          const key = group[0].member;
          const current = group.find(isActive);
          const r = current || group.find(role=>role.terminal) || group[0];
          const on = !!current;
          const name = tabName || group.map(role=>this.memberName(role.member)).join(" + ");
          const detail = group.map(role=>(role.shell ? this.memberName(role.member) : "@"+role.member)+" · "+t.state(state(role))).join("  /  ");
          const tip = tabName ? tabName+" · "+detail : detail;
          return h_flex().items_center().rounded(8).flex_none().pr(2).when(on,e=>e.bg(t.selected))
            .child(button(t,"role-"+key,name,() => this.showRole(r,true),"plain",group.length>1?"layout-grid":"terminal",tip)
              .aria_selected(on).max_w(this.compactChat?124:group.length>1?254:168)
              .pl(8).pr(4).text_color(on?t.foreground:t.muted)
              .child(div().size(6).flex_none().rounded_full().bg(stateColor(t,groupState(group)))))
            .child(button(t,"hide-"+key,l("Close"),() => {
              for (const item of group) this.hidden.add(item.member);
              if (on) this.showRole(null);
            },"icon","x",l("Close role tab")+" · "+name).size(26).px(3).flex_none());
        })))
      .when(active && this.error,el=>el.child(text(this.error,t.blocked,11).max_w(144).truncate().tooltip(this.error)))
      .when(!rolePanel(layout()) || this.showPeople,el=>el.child(button(t,"people",l("View roles"),() => {
        const show = !this.showPeople;
        if (active) this.showRole(null);
        this.showPeople = show;
        this.scroll.scroll_to_item(0);
      },"icon","team").when(this.showPeople,el => el.bg(t.selected))));
  },

  // Measure the clipped viewport and the unwrapped label independently.
  // Native GPUI moves only overflowing text and stops when the view is hidden.
  roleName(t,p,r,status) {
    const name = this.memberName(p.id), handle = "@"+p.id;
    const key = this.data.team.id+"-"+p.id;
    if (this.namesTeam!==this.data.team.id) {
      this.namesTeam=this.data.team.id;
      this.nameSizes=new Map();
    }
    // A rename can change only the text width. Keep the viewport measurement
    // since GPUI does not send a size change for an unchanged parent.
    let bounds = this.nameSizes.get(key);
    if (!bounds) {
      bounds = {};
      this.nameSizes.set(key,bounds);
    }
    const measure = part => ({width},cx) => {
      const w = Math.round(width/(t.zoom || 1));
      if (w>0 && bounds[part]!==w) { bounds[part]=w;cx.notify(); }
    };
    const overflow = Math.max(0,(bounds.label || 0)-(bounds.view || Infinity));
    const slide = overflow>1 && !this.preferences.reduce_motion;
    return button(t,"show-"+p.id,name,()=>this.showRole(r,true),"icon",null,
      (p.display_name?name+" · ":"")+handle+" · "+status)
      .justify_start().text_color(t.foreground).text_size(13).font_semibold().px(1).h(24).flex_1().min_w(0)
      .child(h_flex().id("role-view-"+key).flex_1().min_w(0).overflow_hidden().items_center()
        .on_size_change(measure("view"))
        .child(div().id("role-name-"+key).relative().flex_none().whitespace_nowrap().left(0)
          .on_size_change(measure("label"))
          .when(slide,el=>el.loop("left",{from:0,to:-overflow,period:Math.max(5200,overflow*105),easing:"ease-in-out"}))
          .child(name)));
  },

  memberCards(t) {
    const {l} = t, team = this.data.team, members = team.crew.members;
    const small = this.smallRoles, narrow = this.narrowRoles;
    const wrapDefault = t.en ? !this.wide : small;
    const teamControl = this.permissionMenu(t,null,null,true);
    const action = (id,name,glyph,fn,tip=name) =>
      button(t,id,name,fn,"icon",glyph,tip).size(26).px(4).rounded(8).flex_none();
    return column().gap(8)
      .child(h_flex().w_full().items_center().gap(6)
        .child(title(t,l("Role sessions")).truncate().tooltip(l("Role sessions")))
        .child(label(t,members.length).flex_none())
        .when(!wrapDefault,el=>el.child(teamControl))
        .child(h_flex().flex_1())
        .child(h_flex().flex_none().gap(1)
          .when(members.length>0,el=>el
            .child(action("launch-settings",l("CLI arguments"),"terminal",() => openLaunch(this,team)))
            .child(action("layout-edit",l("Edit layout"),"layout-grid",() => this.openLayout(team))))
          .child(action("save-as-template",l("Save as template"),"layers",() => this.openTeamDialog()))
          .when(members.length<64,el => el.child(action("live-add",l("Add role"),"plus",() => this.addToSession(team))))
          .child(action("hide-people",l(this.docked?"Hide panel":"Back to activity"),"x",() => {
            this.review = null;
            if (this.docked) run("layout.hide",{id:"panel"}); else this.showPeople=false;
          }))))
      .when(wrapDefault,el=>el.child(h_flex().w_full().gap(6).items_center().justify_between()
        .child(label(t,l("Team permissions")).truncate().tooltip(l("Team permissions"))).child(teamControl)))
      .when(this.review?.request.op==="team_permission",el=>el.child(this.teamConfirmation(t)))
      .when(members.length>0,el=>el.child(batchControls(this,t,team)))
      .when(!members.length,el => el.child(label(t,l("No roles yet"))))
      .children(members.map(p => {
        const r = this.role(p.id), active = r.terminal && this.view?.terminal===r.terminal;
        const handle = "@"+p.id, status = t.state(state(r));
        const edit = () => this.openTeamDialog(p);
        const icon = button(t,"avatar-"+p.id,l("Edit role"),edit,"icon",null,
          (t.en?"Edit avatar":"编辑头像")+" · "+handle)
          .size(narrow?32:38).px(0).flex_none().rounded(10).child(avatar(t,p,narrow?28:34));
        const tools = h_flex().items_center().gap(1).flex_none()
          .child(action("edit-role-"+p.id,l("Edit role"),"square-pen",edit,l("Edit role")+" · "+handle))
          .when(!!r.session,el=>el.child(action("copy-"+p.id,l("Copy session ID"),"files",
            cx=>cx.write_to_clipboard(r.session),l("Copy session ID")+" · "+r.session)))
          .when(!!r.terminal,el=>el.child(action("open-"+p.id,l("Terminal"),"terminal",
            ()=>this.showRole(r,true),l("Open terminal")+" · "+handle)));
        // Give the second row the full card width on narrow docks. Otherwise
        // the avatar spans the two lines and the action buttons stay aligned.
        const statusRow=h_flex().id("cn-role-status-"+p.id).items_center().w_full().min_h(26).pl(2).gap(6)
          .child(label(t,p.role).flex_1().min_w(0).truncate().tooltip(p.role))
          .child(badge(t,state(r)).max_w(small?"42%":"48%").min_w(0).tooltip(status))
          .when(!!r.owner && !["initializing","stopping","closing"].includes(r.status),
            el=>el.child(this.roleControls(t,r,action)));
        const normalExit=r.status==="exited" && r.error==="角色已停止，可重新初始化 / Role stopped. Initialize again";
        return column().id("cn-card-"+p.id).gap(4).px(small?8:10).py(8).border_1().rounded(12)
          .border_color(active?t.accent:t.border).when(active,el=>el.bg(t.accent.slice(0,7)+"09"))
          .child(h_flex().gap(narrow?4:8).w_full().items_center()
            .child(icon)
            .child(v_flex().flex_1().min_w(0)
              .child(h_flex().id("cn-identity-"+p.id).w_full().items_center().gap(4)
                .child(this.roleName(t,p,r,status))
                .child(tools))
              .when(!narrow,el=>el.child(statusRow))))
          .when(narrow,el=>el.child(statusRow))
          .child(h_flex().id("cn-role-access-"+p.id).w_full().items_center().gap(6).justify_between()
            .child(h_flex().items_center().gap(6).min_w(0).flex_1().pl(3)
              .child(agentIcon(p.agent))
              .when(!small,el=>el.child(label(t,agentName(p.agent)).truncate()))
              .when(!!p.display_name,el=>el.child(label(t,handle).min_w(0).truncate().tooltip(handle))))
            .child(this.permissionMenu(t,p,r)))
          .when(this.review?.request.op==="team_edit" && this.review.request.member===p.id,
            el => el.child(this.replaceConfirmation(t)))
          .when(!!r.error && !normalExit,el=>el.child(text(diagnostic(t,r.error),r.status==="exited"?t.muted:t.blocked,12).tooltip(r.error)))
          .when(r.retryable && r.status==="failed" && !r.needs_new,el=>el.child(button(t,"retry-"+p.id,l("Reinitialize"),() => this.retry(r),"","play",l("Reinitialize")+" · @"+p.id)))
          .when(this.review?.request.op==="team_retry" && this.review.request.member===p.id,
            el => el.child(this.fullConfirmation(t,review => this.retry(r,review))));
      }));
  },

  deliveryStatus(t,items) {
    const status = m => {
      if (m.state!=="written") return m.state;
      const role = this.role(m.recipient);
      return m.owner && role.owner===m.owner && ["waiting_permission","waiting_input","waiting_auth","working"].includes(role.status)
        ? role.status : "written";
    };
    if (!items[0].group) return badge(t,status(items[0]));
    const ok = items.filter(m => ["processed","received"].includes(m.state)).length;
    const details = items.map(m => "@"+m.recipient+" · "+t.state(status(m))).join("\n");
    const problem = items.find(m => ["failed","uncertain","cancelled"].includes(m.state));
    const waiting = items.find(m => m.state==="written" && ["waiting_permission","waiting_input","waiting_auth"].includes(status(m)))
      || items.find(m => m.state==="written");
    const summary = problem?.state || (waiting ? status(waiting) : ok===items.length ? "processed" : "delivering");
    return h_flex().items_center().gap(6).max_w_full().tooltip(details)
      .child(badge(t,summary))
      .child(label(t,ok+"/"+items.length));
  },

  deliveryIssue(t,m,mine) {
    const {l} = t, role = this.role(m.recipient), id = this.data.team.id;
    const detail = m.error ? diagnostic(t,m.error) : t.state(m.state);
    return column().gap(6).pt(4).when(mine,el=>el.items_end())
      .child(text("@"+m.recipient+" · "+detail,t.blocked).max_w_full().tooltip(m.error || detail))
      .when(m.state==="uncertain",el=>el
        .child(label(t,l("Check the terminal before marking this message as checked.")).max_w_full())
        .child(row().w_full().when(mine,r=>r.justify_end())
          .when(!!m.owner && role.owner===m.owner && !!role.terminal,
            r=>r.child(button(t,"locate-"+m.id,l("Open terminal"),()=>{
              const current=this.role(m.recipient);
              if(current.owner===m.owner && current.terminal) this.showRole(current);
            },"plain","terminal",l("Open terminal")+" · @"+m.recipient)))
          .child(button(t,"ack-"+m.id,l("Checked"),()=>this.mutate({
            op:"team_ack",...this.scope,id,message:m.id,
          }),"","check"))));
  },

  feed(t) {
    const {l} = t, {team,feed,more} = this.data;
    const page = n => { this.offset=n; this.scroll.scroll_to_item(1); };
    return column().gap(this.compactChat?14:20)
      .when(more || this.offset,el=>el.child(row().justify_center()
        .when(more,r=>r.child(button(t,"older",l("Earlier"),() => page(this.offset+1),"plain","chevron-left")))
        .when(this.offset,r=>r.child(button(t,"newer",l("Later"),() => page(this.offset-1),"plain","chevron-right")))))
      .children(groupMessages(feed.filter(m=>m.kind!=="question" || !this.data.interactions?.some(c=>c.id===m.id))).map(items => {
        const msg = items[0], stamp = time(msg.created);
        const today = stamp.slice(0,10) === time(Date.now()/1000).slice(0,10);
        const clock = () => label(t,today ? stamp.slice(-8,-3) : stamp.slice(0,-3)).flex_none().tooltip(stamp);
        if (msg.sender==="system" && msg.kind==="event") {
          const parts = msg.body.split(" / ");
          return row().gap(8).justify_center().child(clock()).child(label(t,parts[t.en?1:0] || parts[0]).max_w_full().text_center());
        }
        const mine = msg.sender==="user", incoming = !mine && msg.sender!=="system";
        const question = msg.kind==="question";
        const to = msg.broadcast ? l("Everyone") : items.map(m=>who(t,m.recipient)).join(" ");
        const sender = incoming && team.crew.members.find(p=>p.id===msg.sender);
        const name = incoming ? this.memberName(msg.sender) : who(t,msg.sender);
        const face = sender ? avatar(t,sender,30) : identicon(t,msg.sender);
        const fill = mine ? t.accent.slice(0,7)+"18" : question ? t.working.slice(0,7)+"14" : t.hover;
        // Align the whole turn, including delivery receipts, but keep the text
        // inside a multiline bubble in its natural reading direction.
        return h_flex().items_start().gap(this.compactChat?8:10).w_full().min_w(0).flex_none()
          .when(mine,el=>el.justify_end())
          .when(!mine,el=>el.child(face))
          .child(v_flex().min_w(0).flex_1().max_w(this.wide?"82%":"100%").gap(4)
            .when(mine,el=>el.items_end()).when(!mine,el=>el.items_start())
            .child(h_flex().w_full().min_w(0).items_center().min_h(24).gap(6).when(mine,el=>el.justify_end())
              .child(text(name,t.foreground,13).font_semibold().max_w("48%").truncate()
                .tooltip(sender?.display_name ? name+" · @"+msg.sender : name))
              .child(label(t,"→ "+to).truncate().tooltip(to))
              .when(!mine && !this.compactChat,e=>e.child(clock()))
              .when(incoming,e=>e.child(button(t,"reply-"+msg.id,l("Reply"),()=>{
                const ref=this.chat.body.ref;
                const body=ref.value();
                compose(ref,recipients(body,team.crew.members)?.includes(msg.sender) ? body : "@"+msg.sender+" "+body);
              },"icon","reply",l("Reply")+" · @"+msg.sender).size(24).px(3).flex_none())))
            .child(text(msg.sender==="system" ? diagnostic(t,msg.body) : msg.body,t.foreground,14)
              .whitespace_normal().max_w_full().bg(fill).px(12).py(8).rounded(12)
              .when(mine,el=>el.rounded_tr(4)).when(!mine,el=>el.rounded_tl(4)))
            .when(mine || this.compactChat || question,el=>el.child(row().w_full().gap(8).when(mine,e=>e.justify_end())
              .when(mine || this.compactChat,e=>e.child(clock()))
              .when(question,e=>e.child(badge(t,["answered","cancelled"].includes(msg.state)?msg.state:"question")))
              .when(mine,e=>e.child(this.deliveryStatus(t,items)))))
            .children(items.filter(m=>m.state!=="written" && (m.error || ["failed","uncertain","cancelled"].includes(m.state)))
              .map(m=>this.deliveryIssue(t,m,mine))))
          .when(mine,el=>el.child(face));
      }))
      .child(this.interactionCards(t))
      .when(!team.crew.members.length,el=>el.child(row().justify_center().pt(48)
        .child(button(t,"invite",l("Add role"),() => this.addToSession(team),"","plus"))));
  },

  sendNote(fromButton=false) {
    const {team} = this.data, ref = this.chat.body.ref, body = ref.value().trim();
    if (!team || !this.view?.active || this.view.id!==team.id || this.view.terminal || this.form || this.showPeople) return;
    if (this.menu==="recipients") {
      this.menu=null;
      if (!fromButton) { ref.focus(); return; }
    }
    if (special(this,body)) { review(this); return; }
    if (!body) { ref.focus(); return; }
    const to = recipients(body,team.crew.members,this.requireRecipient);
    if (!to) { this.composeError = this.t.l("Check the @member name."); ref.focus(); return; }
    if (!to.length || !hasMessage(body)) { ref.focus(); return; }
    this.mutate({op:"team_chat",...this.scope,id:team.id,expected_crew:team.crew,body,recipients:to},() => {
      this.requireRecipient=false;
      ref.set_value("");
      this.sent = true; this.offset = 0;
    });
    ref.focus();
  },

  chatBox(t) {
    const {l} = t, n = this.chat.body, ref = n.ref, body = ref.value(), members = this.data.team.crew.members;
    const guarded = special(this,body);
    const to = recipients(body,members,this.requireRecipient || guarded);
    const menu = this.mentionAtCaret();
    const missing = l(!to && !menu ? "Check the @member name." : "Choose a member");
    const target = this.composeError || (!to?.length ? missing : to[0] === "*" ? l("Everyone")
      : to.length===1 ? "@"+to[0] : t.en ? "Some members" : "部分成员");
    const shortcut = guarded && !menu ? (t.en?"Review before sending":"发送前需确认") :
      l(menu ? "↑ ↓ to choose · Enter to insert" : "Enter to send · Shift+Enter for a new line");
    const enabled = to?.length && (hasMessage(body) || this.files.length);
    return column().gap(8).px(this.compactChat?12:18).pb(this.compactChat?12:16).pt(6).items_center()
      .when(this.offset>0 || this.unread,el=>el.child(button(t,"latest",l("Back to latest"),() => {
        this.unread=false; this.offset=0; this.scroll.scroll_to_item(1);
      },"","chevron-down")))
      .child(this.mentionPopup(t,column().id("cn-composer").max_w(composerWidth).gap(8).p(this.compactChat?8:10).rounded(12).bg(t.surface)
        .border_1().border_color(n.active?t.accent:t.input).shadow_sm()
        .on_size_change(({width},cx)=>{
          const w = Math.round(width / t.zoom);
          if (w>0 && this.chatWidth!==w) {this.chatWidth=w;cx.notify();}
        })
        .when(!!menu,el=>el.key_context("HerdrMention")
          .on_action("herdr_mention_up",(_e,cx)=>this.mentionMove("up",cx))
          .on_action("herdr_mention_down",(_e,cx)=>this.mentionMove("down",cx))
          .on_action("herdr_mention_escape",(_e,cx)=>this.mentionMove("escape",cx)))
        .when(this.commandList || this.files.length>0 || !!this.composerReview,el=>extras(this,t,el))
        .child(Textarea.new(ref).w_full().min_h(48).px(6).py(4).text_size(14).text_color(t.foreground).accessibility_label(l("Message")))
        .child(tools(this,t,h_flex().w_full().min_w(0).items_center().gap(this.compactChat?3:8)
          .child(this.recipientPicker(t,target,to,(!to?.length && !menu) || this.composeError,guarded)))
          .when(!this.compactChat && !(t.en && this.chatWidth<490),el=>el.child(label(t,shortcut).truncate()))
          .child(button(t,"team-send",guarded?(t.en?"Review":"核对"):l("Send"),() => this.sendNote(true),"primary","corner-down-left",l("Send")+" · "+target+" · "+shortcut)
            .flex_none().when(!enabled,el=>el.opacity(0.45)))),menu));
  },
};
