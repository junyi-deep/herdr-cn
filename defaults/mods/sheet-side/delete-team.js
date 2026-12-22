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
  if (tools.length!==owners.length || new Set(owners).size!==owners.length ||
      new Set(tools.map(r=>r.owner)).size!==owners.length) throw Error("Team changed");
  const manual = live.filter(r=>r.status==="unreported");
  const plan = (stop,only) => stop.length && stop.every(r=>r.owner && r.terminal && ["idle","done","unreported"].includes(r.status))
    ? {name,roles,confirm_idle:stop.some(r=>r.status==="unreported"),
      ...(tools.length ? {tool_owners:[...owners],tools_only:only} : {})}
    : null;
  const mixed = tools.length>0 && tools.length<live.length;
  const stopTools = plan(tools,true);
  return {live,manual,tools,prior:current.prior_tools===true,
    release:plan(live,false),partial:mixed ? stopTools : null,
    convert:stopTools && live.every(r=>r.owner && r.terminal) ? {...stopTools,convert:true} : null};
}

// A lost reply may follow one or more starts. Never infer success from the
// deletion ID alone or run a second conversion to recover missing receipts.
function convertedAll(reply,{tools,live}) {
  const pending = new Set(tools.map(r=>r.member));
  const terminals = new Set(live.map(r=>r.terminal));
  if (!Array.isArray(reply.converted)) return false;
  for (const item of reply.converted) {
    if (!pending.delete(item?.member) || typeof item.terminal!=="string" ||
        !item.terminal || terminals.has(item.terminal)) return false;
    terminals.add(item.terminal);
  }
  return !pending.size;
}

function conversionError(error) {
  // A stop or restore failure can wrap an earlier diagnostic. Only the
  // outermost code tells us whether terminals might already have changed.
  const code=String(error?.message ?? error).match(/\[CN_(HISTORY|PREFLIGHT|PARTIAL)\]/)?.[1];
  if (code==="HISTORY")
    return "No terminals were stopped. Check each original session’s saved CLI history before converting.";
  if (code==="PREFLIGHT")
    return "No terminals were stopped. Check the workspace, role status and CLI settings, then reopen this dialog.";
  return "Conversion could not be confirmed. Some roles may have stopped or resumed. Check the team and regular tabs before starting any sessions.";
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
    const key = release?.convert ? "convert" : release?.tools_only ? "partial" : "release";
    if (this.conversion || release?.convert) {
      if (this.conversion!==release) return;
    } else if (release && release!==this.review[key]) return;
    this.committing = true;
    const {id, space, project} = this.team;
    let submitted = false;
    try {
      if (!belongsToWorkspace(localWorkspace(space),project))
        throw Error("Workspace changed");
      const current = review(this.team);
      if (release ? JSON.stringify(release)!==JSON.stringify(current[key])
          : this.review.tools.length || current.tools.length || JSON.stringify(this.review.live)!==JSON.stringify(current.live))
        throw Error("Team changed");
      submitted = true;
      const reply = cn({op:"team_delete",id,space,project,operation_id:"team-delete-"+id,...(release?{release}:{})});
      if (reply?.id !== id || (release?.convert && !convertedAll(reply,this.review)))
        throw Error("Unexpected reply");
      this.close();
    } catch (error) {
      if (release?.convert) this.convertError=conversionError(submitted ? error : "[CN_PREFLIGHT]");
      if (release) this.releaseFailed = true;
      else this.failed = true;
      cx.notify();
    } finally {
      this.committing = false;
    }
  }

  conversionReview(body,t) {
    const release=this.conversion;
    const {tools,live}=this.review;
    const inherited=live.filter(r=>!tools.includes(r));
    const note=(message,color=t.foreground)=>div().text_color(color).line_height("20px").whitespace_normal().child(message);
    const seats=roles=>note(roles.map(r=>"@"+r.member+" · "+r.terminal).join(", ")).font_medium();
    body.child(note("Only these roles restart without team MCP or hooks. Herdr checks saved CLI history first and resumes each original session in a regular tab."))
      .child(seats(tools))
      .when(!!inherited.length,el=>el
        .child(note("These terminals stay running in regular tabs.",t.muted))
        .child(seats(inherited)));
    if (this.convertError) return body
      .child(note(this.convertError,t.blocked))
      .child(h_flex().justify_end().child(teamButton(t,"team-delete-cancel","Close",()=>this.close())));
    return body
      .child(note("Deleting the team removes its activity and unsent messages. Unsent input in restarted terminals will be lost.",t.blocked))
      .when(release.confirm_idle,el=>el.child(note("Check these terminals are idle first.",t.blocked))
        .child(seats(tools.filter(r=>r.status==="unreported"))))
      .child(h_flex().pt(5).justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"team-delete-cancel","Cancel",()=>this.close()))
        .child(teamButton(t,"team-delete-back","Back",cx=>{
          if (this.conversion!==release || this.committing || this.releaseFailed) return;
          this.conversion=null;
          cx.notify();
        }))
        .child(teamButton(t,"team-delete-convert-confirm",release.confirm_idle?
          "Verified idle, delete and convert":"Confirm deletion and conversion",cx=>this.confirm(cx,release),"danger")));
  }

  render(t) {
    const {live=[],manual=[],tools=[],release,partial,convert} = this.review ?? {};
    const missing = tools.filter(r=>["disconnected","uncertain"].includes(r.status));
    const names = roles => roles.map(r=>"@"+r.member).join(", ");
    return teamDialog(t,"team-delete-dialog",this.focus,()=>this.close(),body=>{
      body.child(div().font_semibold().text_size(16).child(this.conversion?"Delete and convert to regular sessions":"Delete this team?"))
      .child(h_flex().min_w(0).gap(8).items_center()
        .when(!!this.workspace, row => row
          .child(div().min_w(0).truncate().text_color(t.muted).tooltip(this.workspace).child(this.workspace))
          .child(div().flex_none().text_color(t.dim).child("/")))
        .child(div().min_w(0).truncate().tooltip(this.team.name).font_medium().child(this.team.name)))
      .child(div().min_w(0).text_color(t.muted).truncate().tooltip(this.team.project).child(this.team.project));
      if (this.conversion) return this.conversionReview(body,t);
      return body.child(div().text_color(t.muted).line_height("20px")
        .child("This permanently removes team activity, role links and unsent messages. Your workspace, templates and saved conversations are kept."))
      .when(!!live.length && !tools.length,el=>el.child(div().line_height("20px")
        .child("Keeping role terminals running keeps their sessions in use.")))
      .when(!!tools.length,el=>el
        .child(div().line_height("20px").whitespace_normal()
          .child("These roles must stop to unload team MCP and hooks. Only conversion restarts them. Global settings stay unchanged."))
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
      .when(!!convert && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-convert",
        "Delete and convert to regular sessions",cx=>{
          if (this.closed || this.committing || this.releaseFailed || this.conversion) return;
          this.conversion={...convert};
          cx.notify();
        }).justify_center()))
      .child(h_flex().pt(5).justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"team-delete-cancel","Cancel",() => this.close()))
        .when(!!this.review && !tools.length && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-confirm",live.length?"Keep running and delete":"Delete team",cx=>this.confirm(cx),"danger")))
        .when(!!partial && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-tools",
          partial.confirm_idle?"Verified idle, stop MCP roles and delete":"Stop only MCP roles and delete",cx=>this.confirm(cx,partial),"danger")))
        .when(!!release && !this.releaseFailed,el=>el.child(teamButton(t,"team-delete-release",
          manual.length?"Verified idle, stop all roles and delete":"Stop all roles and delete",cx=>this.confirm(cx,release),"danger"))));
    });
  }
}
