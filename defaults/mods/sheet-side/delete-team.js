import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { teamDialog, teamButton } from "./teams.js";
import { closeOverlay, cn } from "herdr";
import { belongsToWorkspace, localWorkspace } from "./workspace-folders.js";

function review({id, space, project, name}) {
  const current = cn({op:"teams",space,project,roles:true,delete_review:id}).teams.find(t => t.id===id);
  if (!current || current.name!==name || current.space!==space || current.project!==project
      || !Array.isArray(current.roles) || !Array.isArray(current.tool_owners))
    throw Error("Team changed");
  const roles = current.roles.map(({member,owner,status,terminal})=>({member,owner,status,terminal}));
  const live = roles.filter(r=>!["failed","offline","closed","exited"].includes(r.status));
  const owners = current.tool_owners;
  const tools = live.filter(r=>owners.includes(r.owner));
  if (tools.length!==owners.length) throw Error("Team changed");
  const manual = live.filter(r=>r.status==="unreported");
  const plan = (stop,only) => stop.length && stop.every(r=>r.owner && r.terminal && ["idle","done","unreported"].includes(r.status))
    ? {name,roles,confirm_idle:stop.some(r=>r.status==="unreported"),
      ...(tools.length ? {tool_owners:[...owners],tools_only:only} : {})}
    : null;
  const mixed = tools.length>0 && tools.length<live.length;
  return {live,manual,tools,prior:current.prior_tools===true,
    release:plan(live,false),partial:mixed ? plan(tools,true) : null};
}

// Bind the confirmation to the row that opened it, never to the active tab.
export class DeleteTeam {
  constructor(options, cx) {
    this.team = options.deleteTeam;
    this.overlay = options.overlay;
    this.workspace = localWorkspace(this.team.space)?.name;
    try { this.review = review(this.team); } catch { this.failed = true; }
    this.focus = cx.focus_handle();
    this.focus.focus();
  }

  close() {
    this.closed = true;
    closeOverlay(this.overlay);
  }

  confirm(cx, release) {
    if (!this.review || this.closed || this.releaseFailed || this.committing) return;
    this.committing = true;
    const {id, space, project} = this.team;
    try {
      if (!belongsToWorkspace(localWorkspace(space),project))
        throw Error("Workspace changed");
      const current = review(this.team);
      const key = release?.tools_only ? "partial" : "release";
      if (release ? release!==this.review[key] || JSON.stringify(release)!==JSON.stringify(current[key])
          : this.review.tools.length || current.tools.length || JSON.stringify(this.review.live)!==JSON.stringify(current.live))
        throw Error("Team changed");
      const reply = cn({op:"team_delete",id,space,project,operation_id:"team-delete-"+id,...(release?{release}:{})});
      if (reply?.id !== id) throw Error("Unexpected reply");
      this.close();
    } catch {
      if (release) this.releaseFailed = true;
      else this.failed = true;
      cx.notify();
    } finally {
      this.committing = false;
    }
  }

  render(t) {
    const {live=[],manual=[],tools=[],release,partial} = this.review ?? {};
    const missing = tools.filter(r=>["disconnected","uncertain"].includes(r.status));
    const names = roles => roles.map(r=>"@"+r.member).join(", ");
    return teamDialog(t,"team-delete-dialog",this.focus,()=>this.close(),body=>body
      .child(div().font_semibold().text_size(16).child("Delete this team?"))
      .child(h_flex().min_w(0).gap(8).items_center()
        .when(!!this.workspace, row => row
          .child(div().min_w(0).truncate().text_color(t.muted).tooltip(this.workspace).child(this.workspace))
          .child(div().flex_none().text_color(t.dim).child("/")))
        .child(div().min_w(0).truncate().tooltip(this.team.name).font_medium().child(this.team.name)))
      .child(div().min_w(0).text_color(t.muted).truncate().tooltip(this.team.project).child(this.team.project))
      .child(div().text_color(t.muted).line_height("20px")
        .child("This permanently removes team activity, role links and unsent messages. Your workspace, templates and saved conversations are kept."))
      .when(!!live.length && !tools.length,el=>el.child(div().line_height("20px")
        .child("Keeping role terminals running keeps their sessions in use.")))
      .when(!!tools.length,el=>el
        .child(div().line_height("20px").whitespace_normal()
          .child("These roles must stop to unload team MCP and hooks. Saved CLI history is kept. No sessions will restart or global settings change."))
        .child(div().whitespace_normal().font_medium().child(names(tools))))
      .when(!!this.review?.prior,el=>el.child(div().text_color(t.muted).line_height("20px").whitespace_normal()
        .child("Former roles lose team access. If their old CLI processes are still running, close them manually to unload MCP and hooks.")))
      .when(!!partial,el=>el.child(div().line_height("20px").whitespace_normal()
        .child("Stopping only these roles leaves the other role terminals running. Unsaved input in stopped terminals will be lost.")))
      .when(!!release && !tools.length,el=>el
        .child(div().line_height("20px").child("To resume these sessions in another team, stop the roles when deleting. Unsaved input will be lost."))
        .child(div().whitespace_normal().text_color(t.muted).child(names(live))))
      .when(!!release && !!partial,el=>el
        .child(div().line_height("20px").child("Stopping all roles also closes these inherited terminals."))
        .child(div().whitespace_normal().text_color(t.muted).child(names(live.filter(r=>!tools.includes(r))))))
      .when(!!release && !!tools.length && !partial,el=>el.child(div().line_height("20px")
        .child("Unsaved input in stopped terminals will be lost.")))
      .when(!!manual.length && (!!release || !!partial?.confirm_idle),el=>el.child(div().text_color(t.blocked).whitespace_normal()
        .child("Check these terminals are idle first.").child(" "+names(release?manual:manual.filter(r=>tools.includes(r))))))
      .when(!!missing.length,el=>el.child(div().text_color(t.blocked).line_height("20px").whitespace_normal()
        .child("Cannot verify that these roles have stopped. Check the original terminals and Core connection, then reopen this dialog.")
        .child(" "+names(missing))))
      .when(!!live.length && !missing.length && !release && !partial,el=>el.child(div().text_color(t.muted).child("To stop roles, wait until all are idle and reopen this dialog.")))
      .when(this.failed, el => el.child(div().text_color(t.blocked).child("Could not delete this team. Check the workspace and try again.")))
      .when(this.releaseFailed,el=>el.child(div().text_color(t.blocked)
        .child("Deletion not confirmed. Some roles may have stopped. Check the team and terminals before trying again.")))
      .child(h_flex().pt(5).justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"team-delete-cancel","Cancel",() => this.close()))
        .when(!!this.review && !tools.length && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-confirm",live.length?"Keep running and delete":"Delete team",cx=>this.confirm(cx),"danger")))
        .when(!!partial && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-tools",
          partial.confirm_idle?"Verified idle, stop MCP roles and delete":"Stop only MCP roles and delete",cx=>this.confirm(cx,partial),"danger")))
        .when(!!release && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-release",
          manual.length?"Verified idle, stop all roles and delete":"Stop all roles and delete",cx=>this.confirm(cx,release),"danger")))));
  }
}
