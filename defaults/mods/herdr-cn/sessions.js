import { div, svg } from "gpui-kit";
import { h_flex, Input } from "gpui-base";
import { run, pickFolder } from "herdr";
import { row, column, text, title, label, button, agentIcon } from "./controls.js";

export const sessions = {
  results() {
    const query = this.entry.query.ref.value().trim().toLowerCase();
    return this.data.crews.filter(c => [c.name,...c.members.flatMap(p => [p.id,p.role,p.agent])]
      .some(value => value.toLowerCase().includes(query)));
  },

  selectTemplate(crew) {
    this.error = "";
    this.choice = crew;
    const name = this.entry.name.ref;
    const initial = this.draftName ?? crew?.name ?? "";
    name.set_value(initial);
    name.focus();
    if (this.draftName === undefined && initial)
      name.set_selected_range({start:0,end:initial.length});
  },

  create() {
    if (this.created || this.choice === undefined) return;
    const name = this.entry.name.ref.value().trim();
    if (!name) return this.fail("Enter a team name.");
    if (!this.scope.project) return this.fail("Choose a working directory first.");
    const template = this.choice || undefined;
    this.mutate({op:"team_create",...this.scope,name,template},({id}) => {
      this.created = id;
      run("tab.new",{space:this.scope.space,name,mod:"herdr-cn",
        props:{page:"team",team:id,...this.scope,origin:this.view?.pane}});
    });
  },

  creation(t) {
    const {l} = t, naming = this.choice !== undefined, crew = this.choice;
    const input = naming ? this.entry.name : this.entry.query;
    const prompt = l(naming ? "Team name" : "Search team templates");
    const project = this.scope.project;
    const folder = project?.split(/[\\/]/).filter(Boolean).pop() || project;
    const options = this.results();
    const rowHeight = 37, gap = 2;
    const resultHeight = Math.min(options.length+1,6)*(rowHeight+gap)-gap;
    const select = (id,caption,icon,action,selected) =>
      button(t,id,caption,action,selected ? "on":"plain",icon).justify_start().h(rowHeight).w_full().flex_none();
    return column().max_w(526).gap(16)
      .child(row().justify_center().gap(9)
        .child(svg("mods/workspace-chrome/team.svg").size(23).text_color(t.foreground))
        .child(title(t,l("Create a team")).text_size(20).line_height("30px")))
      .when(naming,el => el.child(row()
        .child(button(t,"change",crew?.name || l("Empty team"),() => this.resetChoice(),"on","chevron-left",l("Change template")))
        .children((crew?.members ?? []).map(p => row().gap(4).child(agentIcon(p.agent)).child(label(t,"@"+p.id))))))
      .child(column().gap(6)
        .child(h_flex().h(46).px(12).items_center().gap(8).rounded(14).bg(t.surface)
          .border_1().border_color(input.active ? t.accent : t.input)
          .child(svg("mods/workspace-chrome/"+(naming ? "square-pen":"search")+".svg").size(16).text_color(t.muted))
          .child(Input.new(input.ref).flex_1().h(36).min_w(0).text_size(14).text_color(t.foreground).accessibility_label(prompt))
          .when(naming,el => el.child(button(t,"create",l("Create"),() => this.create(),"primary","check"))))
        .child(h_flex().gap(6).px(5).items_center().min_w(0)
          .child(svg("mods/workspace-chrome/folder.svg").size(14).text_color(t.muted))
          .child(label(t,folder || l("Choose a working directory first.")).truncate().flex_1().tooltip(project || l("Project")))
          .when(!project,el => el.child(button(t,"folder",l("Choose folder"),cx => cx.spawn(async cx => {
            try { this.scope.project = await pickFolder({prompt:l("Choose folder")}) || ""; }
            catch(e) { this.error = String(e.message ?? e); }
            cx.notify();
          }),"plain")))))
      .when(!naming,el => el.child(column().gap(2).p(5).rounded(13).border_1().border_color(t.border)
        .when(!options.length,box => box.child(label(t,this.data.crews.length ? l("No matches") : l("No template yet.")).p(8)))
        .child(column().id("cn-template-results").gap(gap).h(resultHeight).overflow_y_scrollbar().mode("hover").track_scroll(this.resultsScroll)
        .children(options.map((c,i) =>
          select("choose-"+c.id,c.name,"team",() => this.selectTemplate(c),this.cursor===i)
            .child(div().flex_1()).child(label(t,c.members.map(p => "@"+p.id).join("  ")).max_w(210).truncate())))
        .child(select("empty",l("Empty team"),"plus",() => this.selectTemplate(null),this.cursor===options.length)))
        .child(div().h(1).mx(7).bg(t.border))
        .child(select("manage",l("Team templates"),"layers",() => run("mod.open",{name:"herdr-cn"}),false))));
  },

  resetChoice() {
    const entered = this.entry.name.ref.value();
    this.draftName = entered && entered !== this.choice?.name ? entered : undefined;
    this.choice = undefined;
    this.error = "";
    this.entry.query.ref.focus();
  },
};
