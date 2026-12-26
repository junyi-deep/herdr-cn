import { increments, pageWindow, searchCrews } from "./list-model.js";
import { pager } from "./pagination.js";
import { teamMod } from "./identity.js";
import { div, svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { run } from "herdr";
import { workspacePicker } from "./workspaces.js";
import { creationOrigin } from "./workspace-scope.js";
import { row, column, text, title, label, button, templateField } from "./controls.js";
import { sourceArgs } from "./session-sources.js";
import { batchBoard, initBatch } from "./session-batch.js";
import { creationLaunch, creationOptions, resetLaunch } from "./launch-args.js";

export const sessions = {
  results() {
    const query = this.entry.query.ref.value().trim().toLowerCase();
    return searchCrews(this.data.crews,query);
  },

  moveTemplate(key,cx) {
    if (!this.entry || this.menu || this.choice!==undefined || !Object.hasOwn(increments,key)) return false;
    this.seekTemplate(this.cursor+increments[key]);
    cx.stop_propagation();
    cx.notify();
    return true;
  },

  seekTemplate(index) {
    // The empty-team command follows the final template, even after filtering.
    const page=pageWindow(this.results().length+1,index);
    this.cursor=page.index;
    this.resultsScroll.scroll_to_item(page.index-page.start);
  },

  selectTemplate(crew,cx) {
    this.batch?.close();
    resetLaunch(this);
    this.error = "";
    this.review = null;
    this.menu = null;
    this.created = null;
    // The runtime compares the full stored template, then applies only
    // per-role overrides to the new team's private copy.
    this.template = crew;
    this.choice = crew && {...crew,members:crew.members.map(m=>({...m}))};
    this.sourceChoices = this.search = null;
    this.creationLayout = this.initPreview(crew);
    if (crew?.members.length) initBatch(this,cx,creationOrigin(this));
    const name = this.entry.name.ref;
    const initial = this.draftName ?? crew?.name ?? "";
    name.set_value(initial);
    name.focus();
    if (this.draftName === undefined && initial)
      name.set_selected_range({start:0,end:initial.length});
  },

  create(review) {
    if (this.created || this.choice === undefined) return;
    const name = this.entry.name.ref.value().trim();
    if (!name) return this.fail("Enter a team name.");
    if (!this.scope.project) return this.fail("Choose a working directory first.");
    // A pending input event can outlive the workspace or the originating pane.
    const pane = creationOrigin(this);
    if (!pane) return this.fail("The workspace is unavailable.");
    const template = this.template || undefined;
    const members = this.choice?.members || [];
    const overrides = members.filter((m,i)=>m.agent!==template.members[i].agent);
    const launch = creationLaunch(this);
    if (!launch) return;
    const sources = sourceArgs(this,this,members);
    if (!sources) return;
    const scope = this.scope;
    this.launch({op:"team_create",...scope,origin:pane,name,template,...sources,...launch,
      ...(overrides.length?{agent_overrides:Object.fromEntries(overrides.map(m=>[m.id,m.agent]))}:{}),
      ...this.creationLayoutArgs(),permission:this.permission},review,({id}) => {
      this.created = id;
      this.batch?.close();
      resetLaunch(this);
      const same = this.options.space===scope.space;
      if (!same) {
        // Keep the original tab usable. It must never submit the previous
        // destination or a previous role's session when the user returns.
        this.scope = {space:this.options.space,project:this.options.project || ""};
        this.template = this.choice = this.draftName = undefined;
        this.sourceChoices = this.search = this.creationLayout = null;
        this.permission = "collaboration";
        this.entry.query.ref.set_value("");
      }
      run("tab.new",{space:scope.space,name,mod:teamMod,
        props:{page:"team",team:id,...scope,...(same?{origin:pane}:{})}});
    });
  },

  creation(t) {
    const {l} = t, naming = this.choice !== undefined, crew = this.choice, scope = this.scope;
    const input = naming ? this.entry.name : this.entry.query;
    const prompt = l(naming ? "Team name" : "Search team templates");
    const options = naming ? [] : this.results();
    const page=pageWindow(options.length+1,this.cursor);
    const currentPage=()=>this.choice===undefined && !this.menu && options===this.results() &&
      page.start===pageWindow(options.length+1,this.cursor).start;
    const jump=index=>{
      if (!currentPage()) return;
      this.seekTemplate(index);
      this.entry.query.ref.focus();
    };
    const rowHeight = 46, gap = 2;
    const resultHeight = Math.min(page.end-page.start,5)*(rowHeight+gap)-gap;
    const select = (id,caption,icon,action,selected,detail) =>
      button(t,id,caption,action,"icon",icon,detail ? caption+" · "+detail : caption)
        .aria_selected(selected).justify_start().h(rowHeight).w_full().flex_none().px(10).gap(10).rounded(8)
        .when(selected,el=>el.bg(t.selected).text_color(t.foreground))
        .child(div().min_w(0).flex_1()
          .child(text(caption,t.foreground,13).font_medium().truncate())
          .when(detail,el=>el.child(label(t,detail).truncate())))
        .child(svg("mods/workspace-chrome/chevron-right.svg").size(14).flex_none().text_color(t.muted));
    const summary = members => {
      const names = members.slice(0,3).map(m=>m.display_name || "@"+m.id);
      if (members.length>names.length) names.push("+"+(members.length-names.length));
      return names.join(" · ");
    };
    const choice = crew?.name || l("Empty team");
    return column().max_w(this.batch?900:526).gap(this.batch?8:14)
      .when(!this.batch,el=>el.child(row().justify_center().gap(9)
        .child(svg("mods/workspace-chrome/team.svg").size(22).flex_none().text_color(t.foreground))
        .child(title(t,l("Create a team")).text_size(20).line_height("30px"))))
      .when(naming,el => el.child(h_flex().w_full().min_w(0).items_center().gap(8)
        .child(button(t,"change",choice,() => this.resetChoice(),"plain","chevron-left",l("Change template")+" · "+choice).px(6))
        .when(crew?.members.length && !this.smallRoles,el=>el.child(label(t,l("Members")+" · "+crew.members.length).flex_none()))))
      .child(column().gap(6)
        .child(templateField(t,input,prompt,naming)
          .when(!naming,el=>{
            el.key_context("TeamTemplates");
            for (const key of Object.keys(increments))
              el.on_action("team_templates_"+key,(_e,cx)=>this.moveTemplate(key,cx));
            return el;
          })
          .when(naming,el => el.child(button(t,"create",l("Create team"),() => { if (this.scope===scope) this.create(); },"primary",
            this.smallRoles?null:"check").flex_none())))
        .child(workspacePicker(this,t))
        .when(crew?.members.some(m=>m.cwd || m.worktree),el=>el.child(label(t,t.en?
          "Roles will start in this workspace. Saved template paths stay unchanged.":
          "角色将在所选工作区启动，原模板中的目录和工作树保持不变。").whitespace_normal())))
      .when(naming,el => el.child(this.permissionPicker(t)))
      .when(crew?.members.length,el=>el.child(creationOptions(this,t,crew.members)))
      .when(!!this.batch,el=>el.child(batchBoard(this,t)))
      .when(crew?.members.length,el => el.child(this.layoutPreview(t,this.creationLayout,crew.members)))
      .when(!naming,el => el.child(column().gap(4).p(5).rounded(12).border_1().border_color(t.border)
        .when(!options.length,box => box.child(label(t,this.data.crews.length ? l("No matches") : l("No template yet.")).p(8)))
        .child(column().id("cn-template-results").gap(gap).h(resultHeight).overflow_y_scrollbar().mode("hover").track_scroll(this.resultsScroll)
        .children(options.slice(page.start,page.end).map((c,i) =>
          select("choose-"+c.id,c.name,"team",cx => {
            if (!currentPage()) return;
            this.cursor=page.start+i;
            this.selectTemplate(c,cx);
          },page.index===page.start+i,summary(c.members))))
        .when(page.end>options.length,list=>list.child(select("empty",l("Empty team"),"plus",() => {
          if (!currentPage()) return;
          this.cursor=options.length;
          this.selectTemplate(null);
        },page.index===options.length))))
        .when(page.count>page.size,list=>list.child(pager(t,"templates",page,jump)))
        .child(div().h(1).mx(7).bg(t.border))
        .child(button(t,"manage",l("Team templates"),() => run("mod.open",{name:teamMod}),"plain","layers")
          .w_full().justify_start().px(10).gap(10).h(34).text_color(t.muted))));
  },

  resetChoice() {
    this.batch?.close();
    resetLaunch(this);
    this.review = null;
    this.menu = null;
    this.permissionScope = null;
    const entered = this.entry.name.ref.value();
    this.draftName = entered && entered !== this.choice?.name ? entered : undefined;
    this.template = this.choice = undefined;
    this.sourceChoices = this.search = this.creationLayout = null;
    this.seekTemplate(this.cursor);
    this.error = "";
    this.entry.query.ref.focus();
  },
};
