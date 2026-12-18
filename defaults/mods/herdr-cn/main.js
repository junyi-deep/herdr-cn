// herdr-cn • One native view per panel. Only Rust owns dispatch, recovery and message delivery.
import { View, div, image } from "gpui-kit";
import { h_flex, v_flex, ScrollHandle } from "gpui-base";
import { cn, checking, nextCommand, props, closeOverlay, run, theme, focused } from "herdr";
import { language } from "./locale.js";
import { row, column, title, text, button } from "./controls.js";
import { forms } from "./forms.js";
import { board } from "./board.js";

const blank = () => ({crews:[],missions:[],mission:null,tasks:[],feed:[],questions:[],unresolved:[]});
const defaults = () => ({page:0,kind:"",task:"",size:24});

export default class Workbench extends View {
  init(_props,cx) {
    this.data = blank();
    this.preferences = {};
    this.handle = cx.focus_handle();
    this.scroll = ScrollHandle.new();
    this.mode = "tasks";
    this.query = defaults();
    this.generation = 0;
    if (checking()) return;
    this.selected = localStorage.getItem("mission");
    if (props()?.overlay) this.handle.focus();
    cx.spawn(async () => {
      for (;;) if (await nextCommand() === "focus") this.handle.focus();
    });
  }

  // The host invalidates this view on each committed revision, even after mod reload.
  // Layout and hover redraws read the cache; this function never issues a mutation.
  readSnapshot() {
    try {
      const revision = cn({op:"revision"});
      const key = JSON.stringify([revision,this.generation,this.selected,this.query]);
      if (this.cache === key) return;
      this.preferences = cn({op:"preferences"});
      this.data = cn({op:"snapshot",mission:this.selected ?? "",...this.query});
      this.selected = this.data.mission?.id;
      this.cache = JSON.stringify([revision,this.generation,this.selected,this.query]);
      this.unavailable = "";
    } catch(e) {
      this.unavailable = String(e.message ?? e);
    }
  }

  clear() {
    this.confirm = null;
    this.error = this.notice = "";
  }

  fail(message) {
    this.error = this.t.l(message);
  }

  ask(prompt,action) {
    this.clear();
    this.confirm = {prompt,action};
  }

  mutate(request,done) {
    this.clear();
    const intent = JSON.stringify(request);
    // A failed bridge call may have committed. Repeating the same intent must reuse its key.
    if (this.pending?.intent !== intent)
      this.pending = {intent,id:"ui-"+Date.now()+"-"+Math.random().toString(36).slice(2)};
    try {
      const result = cn({...request,operation_id:this.pending.id});
      this.pending = null;
      done?.(result);
    } catch(e) {
      this.error = String(e.message ?? e);
    }
    this.generation++;
  }

  selectMission(id) {
    this.selected = id;
    localStorage.setItem("mission",id);
    this.details = false;
    this.go("tasks");
  }

  go(mode) {
    this.clear();
    this.releaseForm();
    this.mode = mode;
    this.taskId = this.expanded = this.preview = null;
    this.filter = false;
    this.query = defaults();
    this.scroll.scroll_to_item(0);
  }

  showTask(id) {
    this.go("tasks");
    this.taskId = id;
  }

  showFeed(id) {
    this.go("feed");
    this.query.task = id;
  }

  filterBy(query) {
    this.query = {...this.query,page:0,...query};
    this.expanded = null;
    this.scroll.scroll_to_item(0);
  }

  copy(cx,value) {
    cx.write_to_clipboard(value);
    this.notice = this.t.l("Copied");
  }

  back(close = false) {
    if (this.confirm) { this.clear(); return; }
    if (this.form) {
      this.ask(this.t.l("Close this editor and discard unsaved changes?"),() => {
        this.releaseForm();
        if (close) this.back(true);
      });
      return;
    }
    if (!close && (this.mode !== "tasks" || this.taskId)) { this.go("tasks"); return; }
    if (props()?.overlay) closeOverlay(props().overlay);
    else if (props()?.docked) run("layout.hide",{id:"panel"});
    else if (props()?.pane) run("pane.close",{pane:props().pane});
  }

  content(t) {
    const {l} = t;
    const m = this.data.mission;
    if (this.form) {
      if (this.form.type === "message") return this.messageForm(t);
      if (this.form.type === "bind") return this.bindForm(t);
      return this.editor(t);
    }
    if (this.mode === "history") return this.history(t);
    if (this.mode === "crews") return this.templates(t);
    if (m) return this[this.mode](t,m);
    if (this.data.crews.length) return this.templates(t);
    return this.welcome(t);
  }

  welcome(t) {
    const {l} = t;
    const project = focused()?.cwd;
    const agents = [["claude","Claude Code"],["codex","Codex CLI"]];
    return column().pt(12).gap(14)
      .child(title(t,l("Set up your team")).text_size(18))
      .child(text(l("Add a coder and reviewer, then choose a project and define their tasks."),t.muted))
      .when(!!project,el => el.child(column().gap(3)
        .child(text(l("Current folder"),t.dim,11.5))
        .child(text(project,t.foreground).truncate().tooltip(project))))
      .child(column().gap(0).border_1().border_color(t.border).rounded(8).bg(t.background)
        .children(agents.map(([id,name],i) => {
          const path = this.preferences[id];
          const error = this.preferences.cli_errors?.[id];
          return h_flex().items_center().gap(9).min_w(0).p(11)
            .when(i > 0,el => el.border_t(1).border_color(t.border))
            .child(image("icons/"+id+".svg").size(21).flex_none())
            .child(v_flex().min_w(0).flex_1().gap(2)
              .child(text(name,t.foreground,13).font_medium())
              .child(text(error || path || l("No executable selected"),path && !error ? t.muted : t.blocked,11.5)
                .truncate().when(!!path, el => el.tooltip(error || path))));
        })))
      .child(row()
        .child(button(t,"begin",l("Create crew"),() => this.editCrew(),"primary","plus"))
        .child(button(t,"configure",l("Check agent configuration"),() => this.settings(),"plain","settings")))
      .child(text(l("The CLI manages sign-in. A detected executable does not confirm the account is ready."),t.dim,11.5));
  }

  settings() {
    if (props()?.overlay) closeOverlay(props().overlay);
    run("app.settings",{section:"look"});
  }

  header(t) {
    const {l} = t;
    const need = this.data.missions.reduce((sum,m)=>sum+(m.attention || 0),0);
    const history = l("Missions")+(need ? " · "+need : "");
    return column().gap(6).px(11).py(9).border_b(1).border_color(t.border)
      .child(h_flex().items_center().gap(3)
        .when(!this.form, el => el.child(button(t,"history",history,() => this.go("history"),
          this.mode === "history" ? "on" : "plain","layers",l("Mission history")+(need ? " · "+l("Needs attention")+" "+need : ""))))
        .when(this.form, el => el.child(title(t,l("Missions"))))
        .child(div().flex_1())
        .when(!this.form, el => el
          .child(button(t,"add",l("New mission"),() => this.go("crews"),"icon","plus"))
          .child(button(t,"backup",l("Database backup"),() => this.mutate({op:"backup"},r => this.notice=r.path),"icon","archive"))
          .child(button(t,"settings",l("Agents and language"),() => this.settings(),"icon","settings")))
        .when(props()?.docked || props()?.overlay || props()?.pane, el => el.child(button(t,"close",l(props()?.docked ? "Hide panel" : "Close"),
          () => this.back(true),"icon","x"))))
      .when(!this.form && (this.data.mission || this.data.crews.length), el => el.child(row().gap(3)
        .children([["tasks","Tasks"],["team","Team"],["feed","Feed"],["crews","Crew"]]
          .filter(([mode]) => this.data.mission || mode === "crews")
          .map(([mode,key]) => button(t,"nav-"+mode,l(key),() => this.go(mode),this.mode===mode ? "on":"plain")))));
  }

  render() {
    if (!checking()) this.readSnapshot();
    const t = this.t = {...theme(),...language(this.preferences.locale)};
    const {l} = t;
    const message = this.unavailable || this.error || this.data.diagnostic || this.notice;
    return v_flex().id("cn-root").size_full().min_w(0).min_h(0).bg(t.surface).text_color(t.foreground)
      .track_focus(this.handle)
      .on_key_down((e,cx) => {
        if (e.key === "escape") this.back();
        else if (this.handle.is_focused() && !this.form && this.data.mission && /^[1-4]$/.test(e.keystroke))
          this.go(["tasks","team","feed","crews"][+e.key-1]);
        else return;
        cx.stop_propagation();
        cx.notify();
      })
      .when(!this.confirm, el => el.child(this.header(t)))
      .when(!!message && !this.confirm, el => el.child(column().px(12).py(8)
        .child(text(String(message).slice(0,640),this.notice === message ? t.foreground : t.blocked))
        .child(row().child(button(t,"recover",l(this.unavailable ? "Refresh":"Dismiss"),() => {
          this.clear();
          if (this.unavailable) { this.selected = null; this.releaseForm(); this.go("tasks"); }
          this.generation++;
        })))))
      .when(this.confirm, el => el.child(column().p(16)
        .child(text(this.confirm.prompt,t.foreground,14))
        .child(row().child(button(t,"no",l("Cancel"),() => this.clear()))
          .child(button(t,"yes",l("Confirm"),() => {
            const {action} = this.confirm;
            this.clear();
            action();
          },"primary")))))
      .when(!this.confirm && !this.unavailable, el => el.child(v_flex().id("cn-scroll").flex_1().min_h(0)
        .overflow_y_scrollbar().mode("hover").track_scroll(this.scroll)
        .child(column().px(15).pt(13).pb(26).child(this.content(t)))));
  }
}

Object.assign(Workbench.prototype,forms,board);
