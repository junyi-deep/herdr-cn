// Workspace tabs and the dock read the same Rust snapshot. Only user actions
// submit commands. Remounting a tab never creates a process or replays a message.
import { View, div } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { cn, checking, props, closeOverlay, run, theme, settings, spaces } from "herdr";
import { language } from "./locale.js";
import { row, column, text, label, button, fields } from "./controls.js";
import { sessions } from "./sessions.js";
import { forms } from "./forms.js";
import { activity } from "./activity.js";

const zh = {
  "Create a team":"创建智能小队", "Team name":"队伍名称", "Enter a team name.":"请输入队伍名称。",
  "Empty team":"空白小队", "Change template":"切换模板", "Search team templates":"搜索小队模板",
  "Role sessions":"角色会话", "Open a team in the workspace.":"从工作区选择一个小队。",
  "Reinitialize":"重新初始化", "Checked":"已核对", "Close role tab":"关闭角色标签",
  "View roles":"查看角色", "No roles yet":"还没有角色", "Back to activity":"返回动态",
  "Check the terminal before marking this message as checked.":"请先检查终端。核对后不会重发这条消息。",
  "Start the conversation":"发送第一条消息", "Switch role":"切换角色",
  "The workspace is unavailable.":"当前工作区不可用。", "Use template":"使用模板",
  "This role is not ready.":"此角色尚未就绪。", "New team":"新建小队",
  "Choose a member":"选择成员", "Back to latest":"回到最新消息",
  "Ctrl+Enter to send":"Ctrl+Enter 发送", "⌘ Enter to send":"⌘ Enter 发送",
};

export default class Workbench extends View {
  init(_props,cx) {
    this.options = props() || {};
    this.docked = !!this.options.docked;
    this.page = this.docked ? "roles" : this.options.page || "templates";
    this.scope = {space:this.options.space, project:this.options.project || ""};
    this.data = {crews:[]};
    this.preferences = {};
    this.handle = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    this.tabs = ScrollHandle.new();
    this.offset = this.cursor = 0;
    this.hidden = new Set();
    const {l} = this.words();
    if (this.page === "create") {
      this.entry = fields({query:"",name:""},[],{query:l("Search team templates"),name:l("Team name")});
      this.resultsScroll = ScrollHandle.new();
      this.entry.query.ref.on("change",(_e,cx) => {
        this.cursor=0; this.resultsScroll.scroll_to_item(0); cx.notify();
      });
      this.entry.query.ref.on("submit",(_e,cx) => { this.selectTemplate(this.results()[this.cursor] || null); cx.notify(); });
      this.entry.name.ref.on("submit",(_e,cx) => { this.create();cx.notify(); });
      // The workspace restores pane focus after mounting the mod.
      if (!checking()) cx.timer.after(60,() => {
        if (this.view?.active && this.choice===undefined && !this.entry.query.active)
          this.entry.query.ref.focus();
      });
    }
    if (this.page === "team") {
      this.chat = fields({body:""},["body"],{body:l("Message everyone or @mention a member…")});
      const ref = this.chat.body.ref;
      ref.set_auto_grow(2,6);
      ref.on("change",(_e,cx) => {
        this.composeError = "";
        cx.notify();
      });
      ref.on("submit",(event,cx) => {
        if (!event.secondary || event.shift || !this.data.team || !this.view?.active || this.view.terminal || this.form || this.showPeople) return;
        // Native multiline fields emit submit after inserting the line break.
        const pos = ref.selected_range().end;
        const value = ref.value();
        if (pos && value[pos-1]==="\n") {
          ref.set_value(value.slice(0,pos-1)+value.slice(pos));
          ref.set_selected_range({start:pos-1,end:pos-1});
        }
        this.sendNote();
        cx.notify();
      });
    }
  }

  words() {
    const pref = cn({op:"preferences"});
    this.preferences = pref;
    const lang = language(pref.locale);
    return {...lang, en:pref.locale==="en",l:key => pref.locale!=="en" && Object.hasOwn(zh,key) ? zh[key] : lang.l(key)};
  }

  read() {
    const views = cn({op:"team_views"}) || [];
    const opt = this.options;
    this.view = views.find(v => this.docked ? v.active && v.page==="team" :
      v.space===opt.space && v.page===this.page && (v.id || "")===(opt.team || ""));
    if (this.page==="team" && (!this.view || this.view.project !== this.scope.project)) {
      this.cache = this.current = null;
      this.data = {crews:[]};
      this.unavailable = this.t.l("The workspace is unavailable.");
      return;
    }
    const id = this.docked ? this.view?.id : opt.team;
    if (this.docked) {
      if (this.current !== id) this.switchDraft(this.view);
      if (this.current !== id) { this.error = ""; this.notice = ""; }
      this.scope = {space:this.view?.space,project:this.view?.project};
    }
    this.current = id;
    const key = JSON.stringify([cn({op:"revision"}),id,this.scope,this.offset]);
    if (key === this.cache) return;
    this.data = {crews:[]};
    try {
      if (this.page === "team" || this.docked) {
        if (id) {
          const next = cn({op:"team_snapshot",...this.scope,id,page:this.offset,size:50});
          if (next.team.id !== id || next.team.space !== this.scope.space || next.team.project !== this.scope.project)
            throw Error(this.t.l("The workspace is unavailable."));
          if (!this.docked && !this.showPeople && !this.form) {
            const incoming = !this.offset && this.latest !== next.feed[0]?.id;
            if (this.sent || !this.cache || (incoming && this.nearBottom())) {
              this.scroll.scroll_to_item(1);
              this.unread = false;
            } else if (incoming) this.unread = true;
            this.latest = next.feed[0]?.id;
          }
          this.sent = false;
          this.data = next;
        }
      } else this.data = cn({op:"templates"});
      this.unavailable = "";
    } catch(e) { this.unavailable = String(e.message ?? e); }
    this.cache = key;
  }

  nearBottom() {
    return this.scroll.offset().y + this.scroll.viewport_size().height >= this.scroll.content_size().height - 40;
  }

  switchDraft(view) {
    // Keep unfinished role forms in this dock only. A draft belongs to a
    // specific workspace, project, team and membership snapshot.
    this.drafts ??= new Map();
    if (this.form) {
      this.form.menu = null;
      this.drafts.set(this.current,this.form);
      this.form = null;
    }
    const draft = this.drafts.get(view?.id);
    if (draft && draft.target.space===view.space && draft.target.project===view.project) {
      this.form = draft;
      this.drafts.delete(view.id);
    }
    if (this.drafts.size > 4) {
      const oldest = this.drafts.keys().next().value;
      this.releaseForm(this.drafts.get(oldest));
      this.drafts.delete(oldest);
    }
    this.scroll.scroll_to_item(0);
  }

  fail(message) { this.error = this.t.l(message); }

  mutate(request,done) {
    this.error = this.notice = "";
    const intent = JSON.stringify(request);
    if (this.pending?.intent !== intent)
      this.pending = {intent,id:"ui-"+Date.now()+"-"+Math.random().toString(36).slice(2)};
    try {
      const result = cn({...request,operation_id:this.pending.id});
      this.pending = null;
      done?.(result);
    } catch(e) { this.error = String(e.message ?? e); }
    this.cache = null;
  }

  finishForm() {
    this.releaseForm();
    this.error = "";
    this.scroll.scroll_to_item(0);
  }

  backButton(t) {
    return button(t,"form-back",t.l("Back"),() => this.finishForm(),"icon","chevron-left");
  }

  back() {
    if (this.form?.menu) this.form.menu = null;
    else if (this.form) this.finishForm();
    else if (this.page === "create" && this.choice !== undefined) this.resetChoice();
    else if (this.options.overlay) closeOverlay(this.options.overlay);
    else if (this.docked) run("layout.hide",{id:"panel"});
    else if (this.view?.terminal) this.showRole(null);
    else if (this.view?.tab) run("tab.close",{id:this.view.tab});
  }

  pageBody(t) {
    const {l} = t;
    if (this.form) return this.editor(t);
    if (this.docked) return this.data.team ? this.memberCards(t) : column().p(8).child(label(t,l("Open a team in the workspace.")))
      .child(button(t,"start",l("New team"),() => {
        const s = spaces().find(s => s.active && !s.machine);
        if (s) run("tab.new",{mod:"herdr-cn",name:l("New team"),space:s.id,props:{page:"create",space:s.id,project:s.folder}});
        else run("space.new");
      },"","team"));
    if (this.page === "create") return this.creation(t);
    if (this.page === "templates") return column().gap(14)
      .child(row().justify_end()
        .child(button(t,"agent-settings",l("Agent settings"),() => run("app.settings",{section:"look"}),"plain","settings"))
        .child(button(t,"backup",l("Database backup"),() => this.mutate({op:"backup"},r => this.notice=r.path),"icon","archive"))
        .when(!!this.options.overlay,el => el.child(button(t,"close",l("Close"),() => this.back(),"icon","x"))))
      .child(this.templates(t));
    if (!this.data.team) return div();
    return this.showPeople ? this.memberCards(t) : this.feed(t);
  }

  render() {
    const colors = theme();
    const t = this.t = {...colors,rail:colors.canvas || colors.hover,zoom:settings().zoom || 1,...this.words()};
    if (!checking()) this.read();
    const {l} = t;
    const team = this.page==="team" && !!this.data.team && !this.form;
    const message = this.unavailable || this.error || this.data.diagnostic || this.notice;
    const root = v_flex().id("cn-root").size_full().min_w(0).min_h(0).bg(t.surface).text_color(t.foreground)
      .track_focus(this.handle)
      .on_size_change((size,cx) => {
        const width = size.width / t.zoom;
        const wide = width >= 650, compactChat = width < 410;
        if (wide !== this.wide || compactChat !== this.compactChat) {
          this.wide = wide;
          this.compactChat = compactChat;
          cx.notify();
        }
      })
      .when(!!this.options.overlay,el => el.on_action("overlay.close",(_e,cx) => {this.back();cx.stop_propagation();cx.notify();}))
      .on_key_down((e,cx) => {
        if (e.key==="escape") this.back();
        else if (this.entry && this.choice===undefined && ["up","down"].includes(e.key)) {
          this.cursor = Math.max(0,Math.min(this.results().length,this.cursor+(e.key==="up"?-1:1)));
          this.resultsScroll.scroll_to_item(this.cursor);
        } else return;
        cx.stop_propagation();cx.notify();
      });
    if (team) {
      root.child(this.activityTabs(t));
      if (this.view?.terminal) return root;
    }
    return root
      .when(!!message, el => el.child(h_flex().gap(4).px(12).py(8).items_center()
        .child(text(String(message).slice(0,600),this.notice === message ? t.foreground : t.blocked).flex_1())
        .child(button(t,"dismiss",l(this.unavailable?"Refresh":"Dismiss"),() => {
          this.notice = this.error = ""; this.cache = null;
        },"icon","x"))))
      .child(v_flex().id("cn-scroll").flex_1().min_h(0).min_w(0).items_center()
        .overflow_y_scrollbar().mode("hover").track_scroll(this.scroll)
        .when(this.page==="create",el => el.child(div().flex_1().max_h(150)))
        .child(column().items_center().max_w(team ? 950 : 780).px(this.docked ? 12 : this.wide ? 26 : 14)
          .py(this.docked ? 12 : 18).child(this.pageBody(t)))
        .when(team,el => el.child(div().h(1).flex_none())))
      .when(team && !this.showPeople && this.data.team.crew.members.length>0,el => el.child(this.chatBox(t)));
  }
}

Object.assign(Workbench.prototype,forms,sessions,activity);
