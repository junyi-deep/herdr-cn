// Workspace tabs and the dock read the same Rust snapshot. Only user actions
// submit commands. Remounting a tab never creates a process or replays a message.
import { View, div } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { cn, checking, props, closeOverlay, run, theme, settings, spaces } from "herdr";
import { language } from "./locale.js";
import { row, column, text, label, button, fields, dialogSurface } from "./controls.js";
import { initSearch } from "./search-picker.js";
import { readEntry } from "./workspaces.js";
import { sessions } from "./sessions.js";
import { backLaunch } from "./launch-args.js";
import { batchDialog, reviewBatch } from "./team-batch.js";
import { forms } from "./forms.js";
import { activity } from "./activity.js";
import { initComposer } from "./composer.js";
import { permissions } from "./permissions.js";
import { dialogs } from "./dialogs.js";
import { roleActions } from "./role-actions.js";
import { interactions } from "./interactions.js";
import { mentions } from "./mentions.js";
import { teamLayout } from "./team-layout.js";
import { layoutFrame } from "./layout-frame.js";

const teamsEnabled = () => checking() || cn({op:"team_enabled"})?.enabled!==false;

const zh = {
  "Session layout":"会话布局", "Edit layout":"编辑布局", "Reset":"重置", "Tab":"标签页",
  "Drag a card to move it. Drag a divider to resize, or double-click it to split equally.":"拖动卡片移动会话，拖动分隔线调整大小，双击分隔线恢复等分。",
  "Resize columns":"调整左右宽度", "Resize rows":"调整上下高度",
  "Resize layout editor width":"调整布局弹窗宽度", "Resize layout editor height":"调整布局弹窗高度",
  "Resize layout editor":"调整布局弹窗宽高",
  "Drag or use arrow keys. Double-click or press Enter to restore the default size.":"拖动或用方向键调整，双击或按回车恢复默认尺寸。",
  "Drag or use arrow keys. Double-click to split equally.":"拖动或用方向键微调，双击恢复等分。",
  "Rename tab":"重命名标签页", "Double-click to rename":"双击重命名", "Tab name":"标签页名称",
  "Move into tab":"移入标签页", "New tab":"新标签页", "Default layout":"默认布局",
  "Use at most 64 characters without control characters.":"标签页名称限 64 个字符，不能含控制字符。",
  "Sessions":"会话", "Terminal":"终端", "Apply layout":"应用布局", "Confirm tab name":"确认标签页名称",
  "Apply to draft":"应用到草稿", "Layout draft":"布局草稿",
  "Apply to the draft, then save the template to keep this layout.":"先应用到草稿，再点「保存模板」保留此布局。",
  "Check the layout and try again.":"请检查布局后重试。",
  "Move to a separate tab":"移到独立标签页", "Separate tab":"独立标签", "Move session":"移动会话",
  "Move to a new tab before":"独立成页并插入到此页之前", "Select a session, then place it":"点选目标卡片边缘放置，也可聚焦目标后按方向键。",
  "Left":"左侧", "Right":"右侧", "Above":"上方", "Below":"下方","Use at most 8 nested splits.":"分屏最多嵌套 8 层。",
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
  "Enter to send · Shift+Enter for a new line":"Enter 发送 · Shift+Enter 换行",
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
    this.t = this.words();
    if (this.options.overlay && !teamsEnabled()) { this.inactive=true;return; }
    const {l} = this.t;
    this.dialog = this.options.overlay && ["role-edit","template-copy","role-action","launch-args","team-batch"].includes(this.page);
    if (this.dialog && !checking()) {
      if(this.page==="role-action") this.initRoleAction();
      else if (this.page==="team-batch") reviewBatch(this);
      else this.initDialog();
    }
    this.layoutDialog = this.options.overlay && this.page==="layout-edit";
    if (this.layoutDialog && !checking()) this.initLayoutEditor();
    if (this.page==="create" || this.page==="team" || this.docked) initSearch(this,cx);
    if (this.page === "create") {
      this.permission = "collaboration";
      this.entry = fields({query:"",name:""},[],{query:l("Search team templates"),name:l("Team name")});
      this.resultsScroll = ScrollHandle.new();
      this.entry.query.ref.on("change",(_e,cx) => {
        this.cursor=0; this.resultsScroll.scroll_to_item(0); cx.notify();
      });
      this.entry.query.ref.on("submit",(_e,cx) => { this.selectTemplate(this.results()[this.cursor] || null); cx.notify(); });
      this.entry.name.ref.on("change",(_e,cx) => { this.review = null; cx.notify(); });
      this.entry.name.ref.on("submit",(_e,cx) => { this.create();cx.notify(); });
      // The workspace restores pane focus after mounting the mod.
      if (!checking()) cx.timer.after(60,() => {
        if (this.view?.active && !this.menu && this.choice===undefined && !this.entry.query.active)
          this.entry.query.ref.focus();
      });
    }
    if (this.page === "team") {
      this.initMentions(cx);
      this.chat = fields({body:""},["body"],{body:l("Message everyone or @mention a member…")});
      const ref = this.chat.body.ref;
      initComposer(this,ref);
      ref.set_auto_grow(2,6);
      ref.on("change",(_e,cx) => {
        this.composerReview=null;
        this.composeError = "";
        cx.notify();
      });
      ref.on("submit",(event,cx) => {
        // Listen to native submit so the IME can consume Enter for candidate selection.
        if (event.shift || !this.data.team?.crew.members.length || !this.view?.active || this.view.terminal || this.form || this.showPeople) return;
        // The textarea already inserted a newline. Undo just that edit before
        // sending, keeping the draft and caret intact if delivery fails.
        const pos = ref.selected_range().end;
        const value = ref.value();
        if (pos && value[pos-1]==="\n") {
          ref.set_value(value.slice(0,pos-1)+value.slice(pos));
          ref.set_selected_range({start:pos-1,end:pos-1});
        }
        const mention = this.mentionAtCaret();
        if (mention) this.acceptMention(mention);
        else this.sendNote();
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
    if (this.dialog || this.layoutDialog) return;
    const views = cn({op:"team_views"}) || [];
    const opt = this.options;
    this.view = views.find(v => this.docked ? v.active && v.page==="team" :
      v.space===opt.space && v.page===this.page && (v.id || "")===(opt.team || ""));
    if (this.page==="create") readEntry(this);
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
    // Looking at a turn can change its indicator without changing the team database.
    const key = JSON.stringify([cn({op:"revision",roles:true}),id,this.scope,this.offset]);
    if (key === this.cache) return;
    this.data = {crews:[]};
    try {
      if (this.page === "team" || this.docked) {
        if (id) {
          const next = cn({op:"team_snapshot",...this.scope,id,page:this.offset,size:50});
          if (next.team.id !== id || next.team.space !== this.scope.space || next.team.project !== this.scope.project)
            throw Error(this.t.l("The workspace is unavailable."));
          if (!this.docked && !this.showPeople && !this.form) {
            // A late receipt can remove a tall diagnostic, and a terminal
            // prompt can appear without a new message. Follow these layout
            // changes only if the reader was at the bottom before this update.
            const latest = JSON.stringify([next.feed[0]?.id,next.interactions?.map(c=>c.id),
              next.feed.filter(m=>m.error || ["uncertain","failed","cancelled"].includes(m.state)).map(m=>[m.id,m.state]),
              next.conversations.filter(r=>["waiting_permission","waiting_input","blocked","waiting_auth","waiting_startup"].includes(r.status))
                .map(r=>[r.owner,r.status])]);
            const incoming = !this.offset && this.latest !== latest;
            if (this.sent || !this.cache || (incoming && this.nearBottom())) {
              this.scroll.scroll_to_item(1);
              this.unread = false;
            } else if (incoming) this.unread = true;
            this.latest = latest;
          }
          this.sent = false;
          this.data = next;
        }
      } else this.data = cn({op:"templates",...(this.page==="create" ? this.scope : {})});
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
    this.menu = this.review = null;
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

  fail(message) { this.review = null; this.error = this.t.l(message); }

  mutate(request,done) {
    if (this.inactive || !teamsEnabled()) return;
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
    if (this.dialog) return this.closeDialog();
    this.review = null;
    this.releaseForm();
    this.error = "";
    this.scroll.scroll_to_item(0);
  }

  backButton(t) {
    if (this.dialog) return button(t,"form-back",t.l("Close"),() => this.closeDialog(),"icon","x");
    return button(t,"form-back",t.l("Back"),() => this.finishForm(),"icon","chevron-left");
  }

  back() {
    if (this.menu) this.menu = null;
    else if (this.composerReview || this.commandList) { this.composerReview=null; this.commandList=false; }
    else if (this.review) this.review = null;
    else if (this.form?.menu) this.form.menu = null;
    else if (this.edit?.menu) this.edit.menu = null;
    else if (backLaunch(this)) return;
    else if (this.dialog) this.closeDialog();
    else if (this.layoutDialog) this.closeLayout();
    else if (this.form) this.finishForm();
    else if (this.page === "create" && this.choice !== undefined) this.resetChoice();
    else if (this.options.overlay) closeOverlay(this.options.overlay);
    else if (this.docked) run("layout.hide",{id:"panel"});
    else if (this.view?.terminal) this.showRole(null);
    else if (this.view?.tab) run("tab.close",{id:this.view.tab});
  }

  pageBody(t) {
    const {l} = t;
    if (this.dialog && this.page==="role-action") return this.roleActionBody(t);
    if (this.dialog && this.page==="team-batch") return batchDialog(this,t);
    if (this.dialog) return this.dialogBody(t);
    if (this.form) return this.editor(t);
    if (this.docked) return this.data.team ? this.memberCards(t) : column().p(8).child(label(t,l("Open a team in the workspace.")))
      .child(button(t,"start",l("New team"),() => {
        if (!teamsEnabled()) return;
        const s = spaces().find(s => s.active && !s.machine);
        if (s) run("tab.new",{mod:"herdr-cn",name:l("New team"),space:s.id,props:{page:"create",space:s.id,project:s.folder}});
        else run("space.new");
      },"","team"));
    if (this.page === "create") return this.creation(t);
    if (this.page === "templates") return column().gap(12)
      .child(this.templates(t))
      .child(row().w_full().gap(4).pt(3)
        .child(button(t,"agent-settings",l("Agent settings"),() => run("app.settings",{section:"look"}),"plain","settings"))
        .child(div().flex_1())
        .child(button(t,"backup",l("Database backup"),() => this.mutate({op:"backup"},r => this.notice=r.path),"icon","archive")));
    if (!this.data.team) return div();
    return this.showPeople ? this.memberCards(t) : this.feed(t);
  }

  render() {
    const colors = theme();
    const t = this.t = {...colors,rail:colors.canvas || colors.hover,zoom:settings().zoom || 1,...this.words()};
    if (this.inactive || !teamsEnabled()) {
      this.cache=this.review=this.view=null;
      if (this.docked) return div().size_full();
      const id=this.options.overlay;
      return column().bg(t.surface).p(16).child(label(t,t.en?"Teams are disabled.":"小队功能已关闭。"))
        .when(!!id,el=>el.child(button(t,"disabled-close",t.l("Close"),()=>closeOverlay(id))));
    }
    if (!checking()) this.read();
    if (this.page==="create" || this.form?.target) this.syncLaunchPermission();
    if (this.review && !this.reviewCurrent()) this.review = null;
    const {l} = t;
    const team = this.page==="team" && !!this.data.team && (this.view?.terminal || !this.form);
    const message = this.unavailable || this.error || this.data.diagnostic || this.notice;
    const overlay = !!this.options.overlay, fit = overlay && !this.layoutDialog;
    const editFooter = this.dialog && this.page==="role-edit" && !!this.edit;
    const viewport = editFooter && globalThis.window?.viewport_size?.();
    t.shortEditor = !!viewport && viewport.height / t.zoom < 500;
    const root = v_flex().id("cn-root").w_full().min_w(0).min_h(0).text_color(t.foreground)
      .when(!fit, el => el.h_full()).when(fit, el => el.max_h_full())
      .when(overlay,el=>dialogSurface(el,t,fit)).when(!overlay,el=>el.bg(t.surface))
      .track_focus(this.handle)
      .on_size_change((size,cx) => {
        const width = size.width / t.zoom;
        const wide = width >= 650, compactChat = width < 410;
        const smallRoles = width < (t.en ? 400:340), narrowRoles = width < (t.en ? 330:280);
        if (wide !== this.wide || compactChat !== this.compactChat ||
            smallRoles !== this.smallRoles || narrowRoles !== this.narrowRoles) {
          this.smallRoles = smallRoles;
          this.narrowRoles = narrowRoles;
          this.wide = wide;
          this.compactChat = compactChat;
          cx.notify();
        }
      })
      .when(!!this.options.overlay,el => el.on_action("overlay.close",(_e,cx) => {this.back();cx.stop_propagation();cx.notify();}))
      .on_key_down((e,cx) => {
        if (this.chat?.body.active && !this.view?.terminal && !this.showPeople && this.data.team &&
            ["up","down","escape"].includes(e.key) && this.mentionAtCaret())
          return this.mentionMove(e.key,cx);
        if (e.key==="escape") this.back();
        else if (this.entry && !this.menu && this.choice===undefined && ["up","down"].includes(e.key)) {
          this.cursor = Math.max(0,Math.min(this.results().length,this.cursor+(e.key==="up"?-1:1)));
          this.resultsScroll.scroll_to_item(this.cursor);
        } else return;
        cx.stop_propagation();cx.notify();
      });
    if (this.layoutDialog) return layoutFrame(this,t,root.child(this.layoutEditor(t)));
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
      .child(v_flex().id("cn-scroll").w_full().min_h(0).min_w(0).items_center()
        .when(!fit,el=>el.flex_1()).when(fit,el=>el.flex_shrink(1))
        .overflow_y_scrollbar().mode("hover").track_scroll(this.scroll)
        .when(this.page==="create",el => el.child(div().flex_1().max_h(150)))
        .child(column().items_center().max_w(team ? 950 : 780)
          .px(this.docked ? 10 : overlay ? (this.compactChat ? 16 : 22) : this.wide ? 26 : 14)
          .py(this.docked ? 9 : overlay ? 20 : 18).when(editFooter,el=>el.pt(t.shortEditor?12:20).pb(6)).child(this.pageBody(t)))
        .when(team,el => el.child(div().h(1).flex_none())))
      .when(editFooter,el=>el.child(this.roleEditActions(t).flex_none().px(this.compactChat?16:22)
        .pt(t.shortEditor?7:11).pb(t.shortEditor?12:20)))
      .when(team && !this.showPeople && this.data.team.crew.members.length>0,el => el.child(this.chatBox(t)));
  }
}

Object.assign(Workbench.prototype,forms,sessions,activity,permissions,dialogs,mentions,interactions,teamLayout,roleActions);
