import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { row, column, text, title, label, block, button, fields, values, release, field, pathField, agentButtons, agentIcon } from "./controls.js";
import { member, initRole, commitRole, rolePicker, roleLabel, directoryPicker, submitFolder, overrides, switchAgent } from "./members.js";
import { avatar, avatarPicker, initAvatar } from "./avatars.js";
import { sourceArgs, addSourcePicker } from "./session-sources.js";
import { launchHint } from "./launch-args.js";
import { formArgs } from "./launch-options.js";

function initMember(view,m) {
  const key = "member-"+m.key;
  initRole(view,view.form,m,key);
  initAvatar(view.form,m,key);
}

export const forms = {
  releaseForm(f = this.form) {
    if (!f) return;
    release(f.input);
    release(f.aux);
    for (const item of f.rows) { release(item.input); release(item.avatarInput); }
    if (this.form === f) this.form = null;
  },

  openForm(rows,crew,target) {
    this.releaseForm();
    this.menu = null;
    this.review = null;
    this.error = "";
    const aux = fields({query:""});
    aux.query.ref.on("change",(_e,cx) => cx.notify());
    aux.query.ref.on("submit",(_e,cx) => {
      if (this.form?.aux === aux) submitFolder(this.form);
      cx.notify();
    });
    this.form = {id:crew?.id, target, aux, rows, input:target ? null : fields({name:crew?.name}),
      count:rows.length, open:rows[0].key};
    for (const m of rows) initMember(this,m);
    this.initFormLayout(this.form,crew);
    this.scroll?.scroll_to_item(0);
  },

  editCrew(crew) {
    const rows = crew?.members.length ? crew.members.map((m,i) => member(this,i+1,m)) : [member(this,1),member(this,2)];
    this.openForm(rows,crew);
  },

  addToSession(team) {
    this.openForm([member(this,team.crew.members.length+1)],null,team);
  },

  remove(item) {
    const f = this.form;
    f.menu = null;
    release(item.input);
    release(item.avatarInput);
    f.rows = f.rows.filter(r => r !== item);
    if (f.open === item.key) f.open = f.rows[0].key;
  },

  saveCrew(review) {
    const f = this.form;
    if (!f || this.closed) return;
    f.menu = null;
    const name = f.input && values(f.input).name;
    if (!f.target && !name) { f.input.name.ref.focus(); return this.fail("Enter a template name."); }
    const ids = new Set(["user","system",...(f.target?.crew.members.map(m => m.id) ?? [])]);
    const members = [];
    for (const m of f.rows) {
      commitRole(this.t,f,m);
      const {args, worktree, cli, ...value} = {...values(m.input),...overrides(m)};
      if (!/^[\p{L}\p{N}._-]{1,64}$/u.test(value.id) || ids.has(value.id)) {
        f.open = m.key;
        m.input.id.ref.focus();
        return this.fail("Use a unique member ID (1–64 letters, digits, dots, underscores or hyphens).");
      }
      if (!value.role) { f.open = m.key; m.input.role.ref.focus(); return this.fail("Each member needs a role."); }
      if ([...value.display_name].length>64) {
        f.open = m.key;
        m.input.display_name.ref.focus();
        return this.fail("Use at most 64 characters for the display name.");
      }
      if (!value.display_name) delete value.display_name;
      // Preserve legacy instructions when editing or copying an existing template.
      if (m.legacyDuty !== undefined) value.duty = m.legacyDuty;
      value.prompt = m.input.prompt.ref.value();
      if (m.avatar) value.avatar=m.avatar;
      ids.add(value.id);
      let argv;
      try { argv=formArgs(m.agent,args,m.original); }
      catch {
        f.open=m.key; m.advanced=true;
        return this.fail("@"+value.id+" · "+(this.t.en?"Check the argument values and quotes.":"请核对启动参数值和引号。"));
      }
      members.push({...value, agent:m.agent, args:argv,
        ...(cli.trim() ? {cli:cli.trim()} : {}), ...(worktree ? {worktree} : {})});
    }
    if (f.target) {
      const sources = sourceArgs(this,f,members);
      if (!sources) return;
      return this.launch({op:"team_add",...this.scope,id:f.target.id,expected_crew:f.target.crew,member:members[0],
        ...sources,...this.addLayoutArgs(f,members[0].id)},review,
        () => this.finishForm());
    }
    this.mutate({op:"save_crew",crew:{...(f.id ? {id:f.id} : {}),name,members,...this.templateLayoutArgs(f,members)}},() => this.finishForm());
  },

  templates(t) {
    const {l} = t;
    const profile = m => {
      const name=m.display_name || m.id;
      return h_flex().items_center().gap(6).max_w_full().min_w(0)
        .child(avatar(t,m,24))
        .child(text(name,t.foreground,12.5).truncate().tooltip(name+" · @"+m.id))
        .when(m.role!==name,el=>el.child(roleLabel(t,m.role).tooltip(m.role)))
        .child(agentIcon(m.agent));
    };
    return column().gap(2)
      .child(h_flex().w_full().min_w(0).items_center().gap(8).pb(6)
        .child(title(t,l("Team templates")).text_size(17).line_height("24px").flex_1().truncate().tooltip(l("Team templates")))
        .child(button(t,"new-crew",l("New template"),() => this.editCrew(),this.smallRoles?"icon":"primary","plus")
          .flex_none().when(this.smallRoles,el=>el.bg(t.hover)))
        .when(!!this.options.overlay,el=>el.child(button(t,"close",l("Close"),()=>this.back(),"icon","x").flex_none())))
      .children(this.data.crews.map(crew => block(t).gap(7)
        .child(h_flex().w_full().min_w(0).items_center().gap(8)
          .child(title(t,crew.name).flex_1().truncate().tooltip(crew.name))
          .child(h_flex().gap(2).flex_none()
            .child(button(t,"edit-"+crew.id,l("Edit"),() => this.editCrew(crew),"icon","square-pen",l("Edit")+" · "+crew.name))
            .child(button(t,"copy-"+crew.id,l("Duplicate"),() => this.mutate({op:"copy_crew",crew:crew.id}),"icon","files",l("Duplicate")+" · "+crew.name))
            .child(button(t,"delete-"+crew.id,l("Delete template"),() => this.mutate({op:"delete_crew",crew:crew.id}),
              "icon","trash",l("Delete template")+" · "+crew.name))))
        .child(row().w_full().min_w(0).gap(12).children(crew.members.map(profile)))))
      .when(!this.data.crews.length, el => el.child(text(l("No template yet."),t.muted).text_center().py(22)));
  },

  editor(t) {
    const f = this.form, {l} = t;
    const heading = f.target ? "Add role" : f.id ? "Edit template" : "New template";
    return column().gap(12)
      .child(h_flex().w_full().min_w(0).gap(6).items_center()
        .child(this.backButton(t).flex_none())
        .child(title(t,l(heading)).text_size(this.smallRoles?15:17).line_height("24px").flex_1().truncate().tooltip(l(heading)))
        .child(button(t,"form-save",l(f.target ? "Join team" : "Save template"),() => this.saveCrew(),"primary",
          this.smallRoles?null:"check").flex_none()))
      .when(f.target, el => el.child(column().gap(4)
        .child(text(f.target.name,t.foreground).font_medium().truncate().tooltip(f.target.name))
        .child(this.permissionPicker(t,f))))
      .when(!f.target, el => el
        .child(field(t,f.input,"name",l("Template name")))
        .child(row().justify_between()
          .child(title(t,l("Members")+" · "+f.rows.length))
          .when(f.rows.length < 64, bar => bar.child(button(t,"form-add",l("Add member"),() => {
            const item = member(this,++f.count);
            initMember(this,item);
            f.menu = null;
            f.rows.push(item);
            f.open = item.key;
          },"","plus")))))
      .children(f.rows.map(item => this.memberForm(t,item)))
      .when(f.target, el=>el.child(addSourcePicker(this,t,f)))
      .child(this.formLayoutPreview(t,f));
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
    const id = n.id.ref.value().trim() || String(m.key);
    const name = n.display_name.ref.value().trim() || id;
    const identity = name===id ? "@"+id : name+" · @"+id;
    const extra = overrides(m);
    const role = n.role.ref.value();
    const custom = !!(extra.cli || extra.args || n.cwd.ref.value().trim() || n.worktree.ref.value().trim());
    const toggle = l(active ? "Collapse" : "Expand")+" · "+identity+(role && role!==name ? " · "+role : "");
    const advanced = l("Advanced settings")+(custom ? " · "+l("Overrides") : "");
    const cell = (body,basis=0) => div().min_w(0).flex_1().flex_basis(basis).child(body);
    return column().gap(0).border_1().rounded(12).border_color(active ? t.input : t.border)
      .child(h_flex().w_full().min_w(0).items_center().gap(4).p(5).rounded(10).bg(active ? t.rail : t.surface)
        .child(button(t,k,name,() => { f.menu = null; f.open = active ? null : m.key; },"icon",active ? "chevron-down" : "chevron-right",toggle)
          .justify_start().h(34).px(6).gap(7).flex_1()
          .child(avatar(t,{id,role,avatar:m.avatar},24))
          .child(text(name,t.foreground,13).font_medium().truncate())
          .when(role && role!==name && !this.narrowRoles,el=>el.child(roleLabel(t,role))))
        .child(agentIcon(m.agent))
        .when(f.rows.length>1, el => el.child(button(t,k+"-remove",l("Remove member"),() => this.remove(m),
          "icon","trash",l("Remove member")+" · "+identity).flex_none())))
      .child(this.disclosure(m,k,active,() => column().p(this.smallRoles?9:12).gap(10)
        .child(row().w_full().items_start().gap(9)
          .child(cell(field(t,n,"id",l("Member ID")),138))
          .child(cell(rolePicker(this,t,m,k),168)))
        .child(row().w_full().min_w(0).items_end().gap(9)
          .child(h_flex().flex_1().flex_basis(216).min_w(0).items_end().gap(9)
            .child(avatarPicker(t,f,m,k))
            .child(cell(field(t,n,"display_name",l("Display name")))))
          .child(agentButtons(t,k+"-agent",m.agent,agent => switchAgent(m,agent,this.preferences))
            .min_w(0).max_w_full().mb(2)))
        .child(field(t,n,"prompt",l("Prompt")))
        .child(button(t,k+"-advanced",advanced,() => { f.menu = null; m.advanced = !m.advanced; },
          "plain",m.advanced ? "chevron-down" : "chevron-right",l(m.advanced ? "Collapse" : "Expand")+" · "+advanced)
          .w_full().justify_start().px(5).text_color(custom?t.foreground:t.muted))
        .child(this.disclosure(m,k+"-advanced",m.advanced,() => column().gap(8)
          .child(directoryPicker(this,t,m,k,false))
          .child(directoryPicker(this,t,m,k,true))
          .child(pathField(this,t,k+"-cli",n,"cli",l("CLI executable")))
          .child(field(t,n,"args",l("CLI arguments"),(t.en?"One argument per line or paste supported options. ":"每行一个参数，或按示例粘贴。")+launchHint(t,m.agent)))))));
  },
};
