import { teamAssets } from "./identity.js";
import { cn, run } from "herdr";
import { svg } from "gpui-kit";
import { h_flex } from "gpui-base";
import { row, column, text, label, button, values, actions as footer } from "./controls.js";
import { creationOrigin } from "./workspace-scope.js";
import { picker } from "./members.js";

const levels = {
  inherit:["Inherit from agent","Use each CLI’s own permission settings.","shield","accent"],
  collaboration:["Collaboration","Roles can send team messages and directly edit this team’s role names, descriptions and prompts. Each CLI still controls files, commands and folder trust.","shield-check","done"],
  full:["Full access","New roles may run commands without approval. Codex also runs outside its sandbox. Organization policies still apply.","shield-alert","blocked"],
};
const actions = {
  team_create:"Grant full access and create",
  team_add:"Grant full access and add",
  team_retry:"Grant full access and restart",
};

const launchScope = view => JSON.stringify([view.scope.space,view.scope.project,view.data.workspace_permission?.revision ?? null]);

function permissionReview(t,level,heading) {
  const [,info,icon,color]=levels[level];
  const ink=t[color], danger=level==="full";
  return column().gap(8).p(12).rounded(10).border_1()
    .border_color(danger?ink.slice(0,7)+"55":t.border)
    .bg(danger?ink.slice(0,7)+"09":t.hover)
    .child(h_flex().w_full().items_start().gap(6)
      .child(svg(teamAssets+icon+".svg").size(16).mt(2).flex_none().text_color(ink))
      .child(text(heading,danger?ink:t.foreground,13).flex_1().font_semibold().whitespace_normal()))
    .child(text(t.l(info),t.foreground,12).whitespace_normal());
}

export const currentPermission = (team,role) => role?.permission ?? team.permission ?? "inherit";
const canReplace = role => !!role.owner && (["failed","exited","offline"].includes(role.status) ||
  (["idle","done","unreported"].includes(role.status) && !!role.terminal));
function permissionEffect(member,role) {
  if (role.status==="offline" || (member.agent==="claude" && role.status==="failed" && !role.session))
    return "save";
  return member.agent==="claude" ? "resume" : "new";
}
const matchesView = (r,pane) => cn({op:"team_views"}).some(v => v.active && v.page==="team" &&
  v.pane===pane && v.id===r.id && v.space===r.space && v.project===r.project);

function memberDraft(form) {
  const member = form?.rows[0];
  return member && JSON.stringify([member.agent,member.avatar,values(member.input)]);
}

export const permissions = {
  syncLaunchPermission() {
    const draft = this.form?.target ? this.form : this;
    const scope = launchScope(this);
    if (draft.permissionScope===scope) return;
    this.review = null;
    draft.permissionScope = scope;
    draft.chosePermission = false;
    draft.permission = this.data.workspace_permission?.permission ?? (draft.target ? currentPermission(draft.target) : "collaboration");
  },

  permissionMenu(t,member,role,all=false,draft=this) {
    const {l} = t, team = this.data.team;
    const id = all ? "team-permission" : role ? "permission-"+member.id : "permission";
    const current = all ? currentPermission(team) : role ? currentPermission(team,role) : draft.permission;
    const mixed = all && team.crew.members.some(p=>currentPermission(team,this.role(p.id))!==current);
    const open = draft.menu===id, scope = draft.permissionScope;
    const option = (key,trigger) => {
      const [name,info,icon,color] = levels[key];
      const selected = key===current && !mixed;
      const caption = trigger && mixed ? l("Mixed") : l(name);
      const title = (all ? l("Apply to all roles")+" · " : role ? "@"+member.id+" · " : "")+caption+
        (trigger && mixed ? "" : " · "+l(info));
      return button(t,trigger ? id : id+"-"+key,caption,() => {
        if (!role && !all && scope!==draft.permissionScope) return;
        if (trigger) {
          draft.menu = open ? null : id;
          this.review = null;
          return;
        }
        draft.menu = null;
        if (selected && (all || role)) return;
        this.error = "";
        this.review = null;
        if (all) this.reviewTeam(team,key);
        else if (role) this.reviewPermission(team,member,role,key);
        else { draft.permission = key; draft.chosePermission = true; }
      },trigger ? "" : selected ? "on" : "plain",trigger && mixed ? "shield" : icon,title,trigger && mixed ? t.muted : t[color])
        .w_full().flex_none().justify_start().text_color(trigger && mixed?t.muted:key==="full"?t.blocked:t.foreground)
        .when((role || all) && trigger,el=>el.h(26).px(6).gap(4).rounded(8).text_size(11.5))
        .when(trigger && open,el=>el.border_color(t.accent).bg(t.selected))
        .when(!trigger,el=>el.px(8).h(32).rounded(8))
        .when(!trigger,el=>el.aria_selected(selected))
        .when(trigger || selected,el=>el.child(h_flex().flex_1())
          .child(svg("mods/workspace-chrome/"+(trigger ? "chevron-down" : "check")+".svg").size(14).flex_none()));
    };
    const trigger = h_flex().w_full().child(option(current,true));
    const menuWidth = t.en ? 198 : 152;
    return h_flex().w(role || all ? (t.en ? 157:113) : menuWidth).max_w_full().flex_none()
      .child(picker(draft,t,id,trigger,()=>column().gap(2).children(Object.keys(levels).map(key=>option(key,false))),menuWidth));
  },

  permissionPicker(t,draft=this) {
    const {l} = t, current = draft.permission, saved = this.data.workspace_permission;
    const scope = draft.permissionScope;
    const forget = () => {
      if (scope!==launchScope(this) || draft!==(this.form?.target ? this.form : this)) return;
      this.review = draft.menu = null;
      this.mutate({op:"workspace_permission_reset",...this.scope,
        ...(draft.target ? {id:draft.target.id} : {origin:creationOrigin(this)}),
        workspace_choice:saved.revision},()=>{draft.permissionScope=null;});
    };
    const hint = draft.chosePermission ? "Remember this choice for the workspace on success." :
      saved ? "Using the saved workspace permission." : draft.target ?
        "New roles use this default. Retries keep the role’s permissions." : "Choose a permission to remember it in this workspace.";
    return column().gap(6)
      .child(row().gap(8)
        .child(label(t,l(draft.target ? "New role permissions" : "Team permissions")))
        .child(this.permissionMenu(t,null,null,false,draft)))
      .when(!this.review,el=>el.child(row().gap(6)
        .child(label(t,l(hint)).flex_1().whitespace_normal())
        .when(saved,line=>line.child(button(t,"permission-forget",l("Forget"),forget,"plain",null,
          l("Forget the workspace permission. Existing roles are unchanged.")).flex_none()))))
      .when(!this.review,el => el.child(text(l(levels[current][1]),current==="full" ? t.blocked:t.muted,12)))
      .when(!!this.review,el => el.child(this.fullConfirmation(t,review => draft.target ? this.saveCrew(review) : this.create(review))));
  },

  teamRoster(team) {
    return team.crew.members.map(p=>{
      const role = this.role(p.id);
      return {member:p.id,owner:role.owner,permission:currentPermission(team,role),
        expected_status:role.status,terminal:role.terminal,session:role.session,effect:permissionEffect(p,role)};
    });
  },

  reviewTeam(team,permission) {
    const roster = this.teamRoster(team);
    const changed = roster.filter(r=>r.permission!==permission);
    const blocked = changed.filter(r=>!canReplace(this.role(r.member)));
    if (blocked.length) return this.fail(blocked.map(r=>"@"+r.member).join(", ")+" · "+
      this.t.l("Wait for the role to become idle before changing permissions."));
    const roles = roster.map(({member,owner,permission,expected_status})=>({member,owner,permission,expected_status}));
    const request = {op:"team_permission",...this.scope,id:team.id,expected_crew:team.crew,
      expected_permission:currentPermission(team),permission,roles};
    this.review = {request,roster,changed,pane:this.view.pane,terminal:this.view.terminal};
    if (!this.reviewCurrent()) this.fail("Details changed. Review permissions again.");
  },

  teamConfirmation(t) {
    const review = this.review, {request:r,changed} = review, {l} = t;
    const [name] = levels[r.permission];
    const manual = changed.filter(p=>p.expected_status==="unreported");
    const resume = changed.filter(p=>p.effect==="resume");
    const saved = changed.filter(p=>p.effect==="save");
    const fresh = changed.filter(p=>p.effect==="new");
    const full = r.permission==="full";
    const caption = l(full ? "Grant full access to all" : "Apply to all roles");
    const names = items => items.map(p=>"@"+p.member).join(", ");
    return permissionReview(t,r.permission,l("Team permissions")+" → "+l(name))
      .child(text(l("Sets the default for new roles and replaces individual overrides."),t.muted,12))
      .when(resume.length>0,el=>el
        .child(text(l("Resume original Claude sessions")+" · "+names(resume),t.foreground,12))
        .child(text(l("Claude Code will restart with the same conversation ID. Save any unsent input first."),t.muted,12)))
      .when(saved.length>0,el=>el.child(text(l("Save without starting")+" · "+names(saved),t.foreground,12)))
      .when(fresh.length>0,el=>el
        .child(text(l("New sessions")+" · "+names(fresh),t.foreground,12))
        .child(text(l("Previous terminals keep their permissions and history outside the team."),t.muted,12)))
      .when(manual.length>0,el=>el.child(text(l("Check these terminals are idle first.")+" "+names(manual),t.blocked,12)))
      .child(footer()
        .child(button(t,"team-cancel",l("Cancel"),()=>{this.review=null;}))
        .child(button(t,"team-confirm",manual.length?l("Verified idle")+" · "+caption:caption,()=>{
          if (this.review!==review) return;
          if (!this.reviewCurrent() || !matchesView(r,review.pane))
            return this.fail("Details changed. Review permissions again.");
          this.review=null;
          const roles = r.roles.map(p=>manual.some(m=>m.member===p.member)?{...p,confirm_idle:true}:p);
          this.mutate({...r,roles,confirm_replace:true,...(resume.length?{confirm_resume:true}:{}),...(full?{confirm_full:true}:{})},result=>{
            if (review.terminal && changed.some(p=>p.terminal===review.terminal && result.replaced?.includes(p.member)))
              run("terminal.show",{pane:review.pane});
          });
        },full?"danger":"confirm",null,caption+" · "+this.data.team.name)));
  },

  reviewPermission(team,member,role,permission) {
    if (!canReplace(role)) return this.fail("Wait for the role to become idle before changing permissions.");
    const request = {op:"team_edit",...this.scope,id:team.id,expected_crew:team.crew,member:member.id,
      owner:role.owner,display_name:member.display_name ?? "",prompt:member.prompt ?? "",permission};
    this.review = {request,pane:this.view.pane,terminal:this.view.terminal,from:currentPermission(team,role),
      status:role.status,roleTerminal:role.terminal,session:role.session,effect:permissionEffect(member,role)};
    if (!this.reviewCurrent()) this.fail("Details changed. Review permissions again.");
  },

  replaceConfirmation(t) {
    const review = this.review, r = review.request, {l} = t;
    const [name] = levels[r.permission];
    const manual = review.status==="unreported";
    const resume = review.effect==="resume", save = review.effect==="save";
    const action = save ? l(r.permission==="full" ? "Save full access" : "Save permissions")
      : resume ? (manual?l("Verified idle")+" · ":"")+l(r.permission==="full" ? "Grant full access and resume" : "Resume original session")
      : manual
      ? l(r.permission==="full" ? "Verified idle, grant full access" : "Verified idle, start session")
      : l(r.permission==="full" ? "Grant full access and start a new session" : "Start new session");
    return permissionReview(t,r.permission,"@"+r.member+" → "+l(name))
      .child(text(l(save ? "Save without starting" : resume ?
        "Claude Code will restart with the same conversation ID. Save any unsent input first." :
        "Changes apply to a new session. The previous terminal and history stay available, but the old session leaves the team."),t.muted,12))
      .when(manual,el=>el.child(text(l("Core has no activity information. Check the terminal first. Continue only if the role is idle."),t.blocked,12)))
      .child(footer()
        .child(button(t,"replace-cancel",l("Cancel"),() => {this.review=null;}))
        .child(button(t,"replace-confirm",action,() => {
          if (this.review!==review) return;
          if (!this.reviewCurrent() || !matchesView(r,review.pane)) return this.fail("Details changed. Review permissions again.");
          this.review = null;
          const active = review.terminal && this.role(r.member).terminal===review.terminal;
          this.mutate({...r,confirm_replace:true,expected_status:review.status,...(manual ? {confirm_idle:true} : {}),
            ...(resume ? {confirm_resume:true} : {}),...(r.permission==="full" ? {confirm_full:true} : {})},result=>{
            if (active && result.replaced) run("terminal.show",{pane:review.pane});
          });
        },r.permission==="full" ? "danger" : "confirm",null,action+" · @"+r.member)));
  },

  // A confirmation belongs to one visible action. Never keep it with a saved
  // draft, copy it to another member or reuse it when retrying a failed write.
  reviewCurrent() {
    const review = this.review;
    if (!review) return false;
    const {request:r,pane} = review;
    if (!this.view?.active || this.view.pane!==pane || this.view.terminal!==review.terminal ||
        this.scope.space!==r.space || this.scope.project!==r.project || this.unavailable) return false;
    if (r.op==="team_create") {
      const template = r.template && this.data.crews.find(c => c.id===r.template.id);
      return this.permission==="full" && this.entry.name.ref.value().trim()===r.name && this.choice!==undefined &&
        creationOrigin(this)===pane && JSON.stringify(template)===JSON.stringify(r.template);
    }
    const team = this.data.team;
    if (team?.id!==r.id) return false;
    if (r.op==="team_add") return this.form?.permission==="full" && this.form?.target?.id===r.id && review.draft===memberDraft(this.form)
      && JSON.stringify(this.data.team.crew)===JSON.stringify(r.expected_crew);
    if (this.form || !(this.docked || this.showPeople)) return false;
    if (r.op==="team_permission") return currentPermission(team)===r.expected_permission &&
      JSON.stringify(team.crew)===JSON.stringify(r.expected_crew) &&
      JSON.stringify(this.teamRoster(team))===JSON.stringify(review.roster) &&
      review.changed.every(p=>canReplace(this.role(p.member)));
    const role = this.role(r.member);
    if (!r.owner || r.owner!==role.owner) return false;
    if (r.op==="team_edit") return canReplace(role) && role.status===review.status &&
      role.terminal===review.roleTerminal && role.session===review.session && currentPermission(team,role)===review.from &&
      JSON.stringify(team.crew)===JSON.stringify(r.expected_crew);
    return role.retryable && currentPermission(team,role)==="full";
  },

  launch(request,review,done) {
    const creating = request.op==="team_create";
    if (review && review!==this.review) return;
    const team = this.data.team;
    if (!creating && (!team || request.id!==team.id || !this.view?.active))
      return this.fail("The workspace is unavailable.");
    this.menu = null;
    const role = request.op==="team_retry" ? this.role(request.member) : null;
    const adding = request.op==="team_add", draft = adding ? this.form : this;
    const full = (creating || adding ? draft.permission : currentPermission(team,role))==="full";
    let remembered = false;
    if (creating || adding) {
      const saved = this.data.workspace_permission;
      if (draft.permissionScope!==launchScope(this) || this.unavailable ||
          (adding && !saved && !draft.chosePermission && currentPermission(team)!==draft.permission))
        return this.fail("Details changed. Review permissions again.");
      if (saved || draft.chosePermission || full) {
        request.workspace_choice = saved?.revision ?? "";
        if (creating || saved || draft.chosePermission) request.permission = draft.permission;
        const member = request.member;
        const elsewhere = adding && ([member.cwd,member.worktree].some(p=>p && p!==this.scope.project) ||
          member.args.some(arg=>/^--(cd|cwd|worktree)(=|$)/.test(arg) ||
            (member.agent==="codex" && arg.startsWith("-C")) || (member.agent==="claude" && arg.startsWith("-w"))));
        remembered = saved?.permission==="full" && !elsewhere;
      }
    }
    if (review) {
      const valid = full && this.reviewCurrent() && JSON.stringify(request)===JSON.stringify(review.request);
      this.review = null;
      if (!valid) return this.fail("Details changed. Review permissions again.");
      if (!creating && !matchesView(request,review.pane))
        return this.fail("The workspace is unavailable.");
      request.confirm_full = true;
    } else if (full && !remembered) {
      this.error = "";
      this.review = {request,pane:this.view.pane,terminal:this.view.terminal,draft:memberDraft(this.form)};
      if (!this.reviewCurrent()) this.fail("Details changed. Review permissions again.");
      return;
    }
    this.review = null;
    this.mutate(request,done);
  },

  fullConfirmation(t,accept) {
    const review = this.review, r = review.request, {l} = t;
    const target = r.op==="team_create" ? r.name : "@"+(r.op==="team_add" ? r.member.id : r.member);
    const action = l(actions[r.op]);
    return permissionReview(t,"full",l("Full access")+" · "+target)
      .when(r.workspace_choice!==undefined,el=>el
        .child(text(r.project,t.foreground,12).truncate().text_ellipsis_middle().tooltip(r.project))
        .child(text(l(this.data.workspace_permission?.permission==="full" ?
          "Confirm this different folder for this role only." :
          "Future teams and new roles in this workspace will use full access automatically."),t.blocked,12).whitespace_normal()))
      .child(footer()
        .child(button(t,"full-cancel",l("Cancel"),() => { this.review = null; }))
        .child(button(t,"full-confirm",action,() => {
          if (review===this.review) accept(review);
        },"danger",null,action+" · "+target)));
  },
};
