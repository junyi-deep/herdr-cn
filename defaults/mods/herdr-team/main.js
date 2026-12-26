// Workspace tabs and the dock read the same Rust snapshot. Only user actions
// submit commands. Remounting a tab never creates a process or replays a message.
import { teamMod } from "./identity.js";
import { View, div } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { cn, checking, props, closeOverlay, run, theme, settings, spaces } from "herdr";
import { language } from "./locale.js";
import { column, text, label, button, fields, dialogSurface } from "./controls.js";
import { increments } from "./list-model.js";
import { initSearch, closeSearch, current } from "./search-picker.js";
import { viewData } from "./view-data.js";
import { sessions } from "./sessions.js";
import { backLaunch } from "./launch-args.js";
import { backBatch } from "./session-batch.js";
import { batchDialog, reviewBatch } from "./team-batch.js";
import { initLibrary, templateLibrary } from "./template-library.js";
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
    if (this.page==="templates") initLibrary(this);
    if (this.page === "create") {
      this.permission = "collaboration";
      this.entry = fields({query:"",name:""},[],{query:l("Search team templates"),name:l("Team name")});
      this.resultsScroll = ScrollHandle.new();
      cx.bind_keys?.(Object.keys(increments).map(key=>({
        keystroke:key, action:"team_templates_"+key, context:"TeamTemplates > Input",
      })));
      this.entry.query.ref.on("change",(_e,cx) => {
        this.cursor=0; this.resultsScroll.scroll_to_item(0); cx.notify();
      });
      this.entry.query.ref.on("submit",(_e,cx) => {
        if (this.menu || this.choice!==undefined) return;
        const options=this.results();
        if (this.cursor>options.length) {
          this.seekTemplate(0);
          cx.notify();
          return;
        }
        this.selectTemplate(options[this.cursor] || null,cx);
        cx.notify();
      });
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
    return language(pref.locale);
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
    if (current(this.search)) closeSearch(this.search);
    else if (this.menu) this.menu = null;
    else if (this.composerReview || this.commandList) { this.composerReview=null; this.commandList=false; }
    else if (this.review) this.review = null;
    else if (this.form?.menu) this.form.menu = null;
    else if (this.edit?.menu) this.edit.menu = null;
    else if (backLaunch(this)) return;
    else if (backBatch(this)) return;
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
        if (s) run("tab.new",{mod:teamMod,name:l("New team"),space:s.id,props:{page:"create",space:s.id,project:s.folder}});
        else run("space.new");
      },"","team"));
    if (this.page === "create") return this.creation(t);
    if (this.page === "templates") return templateLibrary(this,t);
    if (!this.data.team) return div();
    return this.showPeople ? this.memberCards(t) : this.feed(t);
  }

  render(cx) {
    const colors = theme();
    const t = this.t = {...colors,rail:colors.canvas || colors.hover,zoom:settings().zoom || 1,...this.words()};
    if (this.inactive || !teamsEnabled()) {
      this.batch?.cancel();
      this.cache=this.review=this.view=null;
      if (this.docked) return div().size_full();
      const id=this.options.overlay;
      return column().bg(t.surface).p(16).child(label(t,t.en?"Teams are disabled.":"小队功能已关闭。"))
        .when(!!id,el=>el.child(button(t,"disabled-close",t.l("Close"),()=>closeOverlay(id))));
    }
    if (!checking()) this.read(cx);
    if (this.batch && (!this.view?.active || this.menu)) this.batch.cancel();
    // Outside clicks or a dock switch detach the popup. Drop its response,
    // query and pending ticket closures rather than pinning another form.
    if (this.search && !current(this.search)) this.search=null;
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
        else { this.moveTemplate(e.key,cx); return; }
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
        .when(this.page==="create" && !this.batch,el => el.child(div().flex_1().max_h(150)))
        .child(column().items_center().max_w(team || this.batch ? 950 : 780)
          .px(this.docked ? 10 : overlay ? (this.compactChat ? 16 : 22) : this.wide ? 26 : 14)
          .py(this.docked ? 9 : overlay ? 20 : 18).when(editFooter,el=>el.pt(t.shortEditor?12:20).pb(6)).child(this.pageBody(t)))
        .when(team,el => el.child(div().h(1).flex_none())))
      .when(editFooter,el=>el.child(this.roleEditActions(t).flex_none().px(this.compactChat?16:22)
        .pt(t.shortEditor?7:11).pb(t.shortEditor?12:20)))
      .when(team && !this.showPeople && this.data.team.crew.members.length>0,el => el.child(this.chatBox(t)));
  }
}

Object.assign(Workbench.prototype,viewData,forms,sessions,activity,permissions,dialogs,mentions,interactions,teamLayout,roleActions);
