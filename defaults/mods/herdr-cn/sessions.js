import { div, svg } from "gpui-kit";
import { h_flex, Input } from "gpui-base";
import { cn, run, pickFolder, spaces } from "herdr";
import { row, column, text, title, label, button } from "./controls.js";
import { sourceArgs, sourcePickers } from "./session-sources.js";

export const sessions = {
  results() {
    const query = this.entry.query.ref.value().trim().toLowerCase();
    return this.data.crews.filter(c => [c.name,...c.members.flatMap(p => [p.id,p.display_name || "",p.role,p.agent])]
      .some(value => value.toLowerCase().includes(query)));
  },

  selectTemplate(crew) {
    this.error = "";
    this.review = null;
    this.menu = null;
    this.choice = crew;
    this.sourceChoices = this.sourceList = null;
    this.creationLayout = this.initPreview(crew);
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
    const pane = this.view?.pane;
    const local = spaces().find(s => s.id===this.scope.space && s.active && !s.machine);
    if (!pane || !local || (local.folder && local.folder!==this.scope.project) ||
        !cn({op:"team_views"}).some(v => v.active && v.page==="create" &&
          v.space===local.id && v.pane===pane && (!v.project || v.project===this.scope.project)))
      return this.fail("The workspace is unavailable.");
    const template = this.choice || undefined;
    const sources = sourceArgs(this,this,template?.members || []);
    if (!sources) return;
    this.launch({op:"team_create",...this.scope,name,template,...sources,...this.creationLayoutArgs(),permission:this.permission},review,({id}) => {
      this.created = id;
      run("tab.new",{space:this.scope.space,name,mod:"herdr-cn",
        props:{page:"team",team:id,...this.scope,origin:pane}});
    });
  },

  creation(t) {
    const {l} = t, naming = this.choice !== undefined, crew = this.choice;
    const input = naming ? this.entry.name : this.entry.query;
    const prompt = l(naming ? "Team name" : "Search team templates");
    const project = this.scope.project;
    const folder = project?.split(/[\\/]/).filter(Boolean).pop() || project;
    const options = this.results();
    const rowHeight = 46, gap = 2;
    const resultHeight = Math.min(options.length+1,5)*(rowHeight+gap)-gap;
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
    return column().max_w(526).gap(14)
      .child(row().justify_center().gap(9)
        .child(svg("mods/workspace-chrome/team.svg").size(22).flex_none().text_color(t.foreground))
        .child(title(t,l("Create a team")).text_size(20).line_height("30px")))
      .when(naming,el => el.child(h_flex().w_full().min_w(0).items_center().gap(8)
        .child(button(t,"change",choice,() => this.resetChoice(),"plain","chevron-left",l("Change template")+" · "+choice).px(6))
        .when(crew?.members.length,el=>el.child(label(t,l("Members")+" · "+crew.members.length).flex_none()))))
      .child(column().gap(6)
        .child(h_flex().w_full().min_w(0).h(46).flex_none().pl(12).pr(naming?7:12).items_center().gap(8).rounded(12).bg(t.surface)
          .border_1().border_color(input.active ? t.accent : t.input)
          .when(!naming,el => el.child(svg("mods/workspace-chrome/search.svg").size(16).flex_none().text_color(t.muted)))
          .child(Input.new(input.ref).flex_1().h(36).min_w(0).text_size(14).text_color(t.foreground).accessibility_label(prompt))
          .when(naming,el => el.child(button(t,"create",l("Create team"),() => this.create(),"primary",
            this.smallRoles?null:"check").flex_none())))
        .child(h_flex().gap(6).px(5).items_center().min_w(0)
          .child(svg("mods/workspace-chrome/folder.svg").size(14).flex_none().text_color(t.muted))
          .child(label(t,folder || l("Choose a working directory first.")).truncate().flex_1().tooltip(project || l("Project")))
          .when(!project,el => el.child(button(t,"folder",l("Choose folder"),cx => cx.spawn(async cx => {
            this.review = null;
            try { this.scope.project = await pickFolder({prompt:l("Choose folder")}) || ""; }
            catch(e) { this.error = String(e.message ?? e); }
            cx.notify();
          }),"plain").flex_none()))))
      .when(naming,el => el.child(this.permissionPicker(t)))
      .when(crew?.members.length,el=>el.child(sourcePickers(this,t,this,crew.members)))
      .when(crew?.members.length,el => el.child(this.layoutPreview(t,this.creationLayout,crew.members)))
      .when(!naming,el => el.child(column().gap(4).p(5).rounded(12).border_1().border_color(t.border)
        .when(!options.length,box => box.child(label(t,this.data.crews.length ? l("No matches") : l("No template yet.")).p(8)))
        .child(column().id("cn-template-results").gap(gap).h(resultHeight).overflow_y_scrollbar().mode("hover").track_scroll(this.resultsScroll)
        .children(options.map((c,i) =>
          select("choose-"+c.id,c.name,"team",() => this.selectTemplate(c),this.cursor===i,summary(c.members))))
        .child(select("empty",l("Empty team"),"plus",() => this.selectTemplate(null),this.cursor===options.length)))
        .child(div().h(1).mx(7).bg(t.border))
        .child(button(t,"manage",l("Team templates"),() => run("mod.open",{name:"herdr-cn"}),"plain","layers")
          .w_full().justify_start().px(10).gap(10).h(34).text_color(t.muted))));
  },

  resetChoice() {
    this.review = null;
    this.menu = null;
    if (this.permission==="full") this.permission = "collaboration";
    const entered = this.entry.name.ref.value();
    this.draftName = entered && entered !== this.choice?.name ? entered : undefined;
    this.choice = undefined;
    this.error = "";
    this.entry.query.ref.focus();
  },
};
