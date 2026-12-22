import { cn, openOverlay, closeOverlay } from "herdr";
import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { actions, row, column, title, label, button, field, fields, release, values, agentIcon } from "./controls.js";
import { currentPermission } from "./permissions.js";
import { avatarPicker, initAvatar } from "./avatars.js";
import { initRole, commitRole, rolePicker } from "./members.js";
import { initLaunch, launchDialog, resetLaunch } from "./launch-args.js";

// Keep the editor in its own overlay. Only pass the route, never field values
// or the current terminal contents, through overlay props.
export const dialogs = {
  openTeamDialog(member) {
    this.menu = this.review = null;
    const role = member && this.role(member.id);
    if (member && !role.owner) return this.fail("This role is not ready.");
    const route = {...this.scope,team:this.current,pane:this.view.pane};
    const details = role ? {page:"role-edit",member:member.id,owner:role.owner} : {page:"template-copy"};
    openOverlay({mod:"herdr-cn",kind:"dialog",frame:"none",modal:true,width:role ? 510:720,
      props:{...route,...details}});
  },

  dialogTeam() {
    const {team:id,pane} = this.options, {space,project} = this.scope;
    if (!cn({op:"team_views"}).some(v => v.active && v.page==="team" && v.id===id &&
        v.space===space && v.project===project && v.pane===pane)) return;
    const next = cn({op:"team_snapshot",space,project,id,page:0,size:1});
    if (next.team.id===id && next.team.space===space && next.team.project===project) return next;
  },

  initDialog() {
    try {
      const data = this.dialogTeam();
      if (!data) return this.fail("The workspace is unavailable.");
      this.data = data;
      const team = data.team;
      if (this.page==="launch-args") return initLaunch(this);
      if (this.page==="template-copy") {
        if (!team.crew.members.length) return this.fail("Add a role before saving a template.");
        this.editCrew({name:team.name,members:team.crew.members,layout:team.layout,tab_names:team.tab_names});
        return;
      }
      const member = team.crew.members.find(m=>m.id===this.options.member);
      if (!member || !this.options.owner || this.role(member.id).owner!==this.options.owner)
        return this.fail("Role changed. Reopen the editor.");
      this.edit = {member,avatar:member.avatar || "",input:fields({display_name:member.display_name,role:member.role,
        prompt:member.prompt},["prompt"],{display_name:member.id})};
      initRole(this,this.edit,this.edit,"edit");
      initAvatar(this.edit,this.edit,"edit");
    } catch(e) { this.error = String(e.message ?? e); }
  },

  closeDialog() {
    if (this.closed) return;
    this.closed = true;
    resetLaunch(this);
    this.releaseForm();
    release(this.edit?.input);
    release(this.edit?.avatarInput);
    this.edit = null;
    closeOverlay(this.options.overlay);
  },

  saveRole() {
    if (!this.edit || this.closed) return;
    const {member,input} = this.edit, team = this.data.team;
    commitRole(this.t,this.edit,this.edit);
    const profile = {...values(input),prompt:input.prompt.ref.value(),avatar:this.edit.avatar};
    if (!profile.role) { input.role.ref.focus(); return this.fail("Each member needs a role."); }
    if ([...profile.display_name].length>64) return this.fail("Use at most 64 characters for the display name.");
    let latest;
    try { latest = this.dialogTeam(); }
    catch(e) { this.error = String(e.message ?? e); return; }
    const role = latest?.conversations.find(c=>c.member===member.id);
    if (!role || role.owner!==this.options.owner || JSON.stringify(latest.team.crew)!==JSON.stringify(team.crew))
      return this.fail("Role changed. Reopen the editor.");
    this.mutate({op:"team_edit",...this.scope,id:team.id,expected_crew:team.crew,member:member.id,
      owner:role.owner,permission:currentPermission(team,role),...profile},()=>this.closeDialog());
  },

  dialogBody(t) {
    if (this.page==="launch-args") return launchDialog(this,t);
    if (this.form) return this.editor(t);
    const {l} = t, edit = this.edit;
    const box = column().gap(t.shortEditor?8:12).child(row().justify_between()
      .child(title(t,l(this.page==="role-edit" ? "Edit role" : "New template")).text_size(17).line_height("24px"))
      .child(button(t,"dialog-close",l("Close"),()=>this.closeDialog(),"icon","x")));
    if (!edit) return box;
    const {member,input} = edit;
    return box.child(h_flex().w_full().min_w(0).items_center().gap(7)
        .child(agentIcon(member.agent)).child(label(t,"@"+member.id).truncate().tooltip("@"+member.id))
        .when(!this.compactChat,el=>el.child(label(t,l("The @mention ID stays the same.")).flex_none())))
      .child(h_flex().w_full().items_end().gap(9)
        .child(avatarPicker(t,edit,edit,"edit"))
        .child(div().flex_1().min_w(0).child(field(t,input,"display_name",l("Display name")))))
      .child(rolePicker(this,t,edit,"edit"))
      .child(field(t,input,"prompt",l("Prompt")));
  },

  roleEditActions(t) {
    return actions()
      .child(button(t,"edit-cancel",t.l("Cancel"),()=>this.closeDialog()).h(33).px(14))
      .child(button(t,"edit-save",t.l("Save"),()=>this.saveRole(),"confirm","check"));
  },
};
