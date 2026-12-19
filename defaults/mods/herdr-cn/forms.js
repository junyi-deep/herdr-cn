import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { row, column, text, title, label, block, button, fields, values, release, field, pathField, agentButtons, agentIcon } from "./controls.js";
import { member, rolePicker, roleLabel, directoryPicker, submitFolder, overrides, switchAgent } from "./members.js";

function nextMember(view,key,ids) {
  const item = member(view,key);
  let id = item.input.id.ref.value();
  while (ids.has(id)) id = "agent"+(++key);
  if (id !== item.input.id.ref.value()) item.input.id.ref.set_value(id);
  return item;
}

export const forms = {
  releaseForm(f = this.form) {
    if (!f) return;
    release(f.input);
    release(f.aux);
    for (const item of f.rows) release(item.input);
    if (this.form === f) this.form = null;
  },

  openForm(rows,crew,target) {
    this.releaseForm();
    this.error = "";
    const aux = fields({query:""});
    aux.query.ref.on("change",(_e,cx) => cx.notify());
    aux.query.ref.on("submit",(_e,cx) => {
      if (this.form?.aux === aux) submitFolder(this.form);
      cx.notify();
    });
    this.form = {id:crew?.id, target, aux, rows, input:target ? null : fields({name:crew?.name}),
      count:rows.length, open:rows[0].key};
    this.scroll?.scroll_to_item(0);
  },

  editCrew(crew) {
    const rows = crew?.members.length ? crew.members.map((m,i) => member(this,i+1,m)) : [member(this,1),member(this,2)];
    this.openForm(rows,crew);
  },

  addToSession(team) {
    const ids = new Set(team.crew.members.map(m => m.id));
    this.openForm([nextMember(this,ids.size+1,ids)],null,team);
  },

  remove(item) {
    const f = this.form;
    f.menu = null;
    release(item.input);
    f.rows = f.rows.filter(r => r !== item);
    if (f.open === item.key) f.open = f.rows[0].key;
  },

  saveCrew() {
    const f = this.form;
    f.menu = null;
    const name = f.input && values(f.input).name;
    if (!f.target && !name) { f.input.name.ref.focus(); return this.fail("Enter a template name."); }
    const ids = new Set(["user","system",...(f.target?.crew.members.map(m => m.id) ?? [])]);
    const members = [];
    for (const m of f.rows) {
      const {args, worktree, cli, ...value} = {...values(m.input),...overrides(m)};
      if (!/^[\p{L}\p{N}._-]{1,64}$/u.test(value.id) || ids.has(value.id)) {
        f.open = m.key;
        m.input.id.ref.focus();
        return this.fail("Use a unique member ID (1–64 letters, digits, dots, underscores or hyphens).");
      }
      if (!value.role) { f.open = m.key; m.input.role.ref.focus(); return this.fail("Each member needs a role."); }
      ids.add(value.id);
      members.push({...value, agent:m.agent, args:args.split(/\r?\n/).filter(Boolean),
        ...(cli.trim() ? {cli:cli.trim()} : {}), ...(worktree ? {worktree} : {})});
    }
    if (f.target) {
      return this.mutate({op:"team_add",...this.scope,id:f.target.id,expected_crew:f.target.crew,member:members[0]},
        () => this.finishForm());
    }
    this.mutate({op:"save_crew",crew:{...(f.id ? {id:f.id} : {}),name,members}},() => this.finishForm());
  },

  templates(t) {
    const {l} = t;
    return column().gap(4)
      .child(row().justify_between().child(title(t,l("Team templates")).text_size(19))
        .child(button(t,"new-crew",l("New template"),() => this.editCrew(),"icon","plus").bg(t.hover)))
      .children(this.data.crews.map(crew => block(t).gap(8)
        .child(h_flex().items_center().gap(6)
          .child(title(t,crew.name).flex_1().truncate().tooltip(crew.name))
          .child(row().gap(2).flex_none()
            .child(button(t,"edit-"+crew.id,l("Edit"),() => this.editCrew(crew),"icon","square-pen",l("Edit")+" · "+crew.name))
            .child(button(t,"copy-"+crew.id,l("Duplicate"),() => this.mutate({op:"copy_crew",crew:crew.id}),"icon","files",l("Duplicate")+" · "+crew.name))
            .child(button(t,"delete-"+crew.id,l("Delete template"),() => this.mutate({op:"delete_crew",crew:crew.id}),
              "icon","trash",l("Delete template")+" · "+crew.name))))
        .child(row().gap(10).children(crew.members.map(m => row().gap(5).max_w_full()
          .child(agentIcon(m.agent)).child(text(m.id,t.foreground,12).truncate().tooltip(m.id)).child(roleLabel(t,m.role)))))))
      .when(!this.data.crews.length, el => el.child(text(l("No template yet."),t.dim).py(16)));
  },

  editor(t) {
    const f = this.form, {l} = t;
    const heading = f.target ? "Add role" : f.id ? "Edit template" : "New template";
    return column().gap(14)
      .child(row().justify_between()
        .child(row().child(this.backButton(t)).child(title(t,l(heading)).text_size(19)))
        .child(button(t,"form-save",l(f.target ? "Join team" : "Save template"),() => this.saveCrew(),"primary","check")))
      .when(f.target, el => el.child(label(t,f.target.name)))
      .when(!f.target, el => el
        .child(field(t,f.input,"name",l("Template name")))
        .child(row().justify_between()
          .child(title(t,l("Members")+" · "+f.rows.length))
          .when(f.rows.length < 64, bar => bar.child(button(t,"form-add",l("Add member"),() => {
            const ids = new Set(f.rows.map(r => r.input.id.ref.value().trim()));
            const item = nextMember(this,++f.count,ids);
            f.menu = null;
            f.rows.push(item);
            f.open = item.key;
          },"","plus")))))
      .children(f.rows.map(item => this.memberForm(t,item)));
  },

  // Keep the shell in the tree for both directions of the transition. Unmount
  // collapsed inputs immediately so Tab cannot enter a hidden editor.
  disclosure(item, id, open, render) {
    const key = id+"-height";
    const animate = !this.preferences.reduce_motion;
    return div().id("cn-fold-"+id).w_full().flex_none().overflow_hidden()
      .when(!open || (animate && item[key]), el => el.h(open ? item[key] : 0))
      .when(animate, el => el.transition("height",{duration:190,easing:"ease-out"}))
      .when(open, el => el.child(render().id("cn-body-"+id)
        .when(animate, child => child.on_size_change((size,cx) => {
          const h = Math.ceil(size.height / (this.t.zoom || 1));
          if (h > 0 && item[key] !== h) { item[key] = h; cx.notify(); }
        }))));
  },

  memberForm(t,m) {
    const {l} = t, f = this.form, k = "member-"+m.key;
    const active = m.key === f.open, n = m.input;
    const name = n.id.ref.value() || String(m.key);
    const extra = overrides(m);
    const role = n.role.ref.value();
    const custom = !!(extra.cli || extra.args || n.cwd.ref.value().trim() || n.worktree.ref.value().trim());
    const toggle = l(active ? "Collapse" : "Expand")+" · "+name;
    const advanced = l("Advanced settings")+(custom ? " · "+l("Overrides") : "");
    const cell = (body,min) => div().min_w(min).flex_1().child(body);
    return column().gap(0).border_1().rounded(13).border_color(active ? t.input : t.border)
      .child(h_flex().w_full().min_w(0).items_center().gap(5).p(7).rounded(12).bg(active ? t.rail : t.surface)
        .child(button(t,k,name,() => { f.menu = null; f.open = active ? null : m.key; },"plain",active ? "chevron-down" : "chevron-right",toggle).max_w(138))
        .child(roleLabel(t,role)).child(div().flex_1())
        .child(agentIcon(m.agent))
        .when(f.rows.length>1, el => el.child(button(t,k+"-remove",l("Remove member"),() => this.remove(m),
          "icon","trash",l("Remove member")+" · "+name).flex_none())))
      .child(this.disclosure(m,k,active,() => column().p(14).gap(11)
        .child(row().w_full().items_start().gap(9)
          .child(cell(field(t,n,"id",l("Member ID")),138))
          .child(cell(rolePicker(this,t,m,k),168)))
        .child(agentButtons(t,k+"-agent",m.agent,agent => switchAgent(m,agent,this.preferences)))
        .child(field(t,n,"duty",l("Duties")))
        .child(field(t,n,"prompt",l("Prompt")))
        .child(button(t,k+"-advanced",advanced,() => { f.menu = null; m.advanced = !m.advanced; },
          "plain",m.advanced ? "chevron-down" : "chevron-right",l(m.advanced ? "Collapse" : "Expand")+" · "+advanced))
        .child(this.disclosure(m,k+"-advanced",m.advanced,() => column().gap(8)
          .child(directoryPicker(this,t,m,k,false))
          .child(directoryPicker(this,t,m,k,true))
          .child(pathField(this,t,k+"-cli",n,"cli",l("CLI executable")))
          .child(field(t,n,"args",l("CLI arguments"),l("One argument per line. Never enter credentials.")))))));
  },
};
