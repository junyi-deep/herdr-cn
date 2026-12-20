import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { teamDialog, teamButton } from "./teams.js";
import { closeOverlay, cn, spaces } from "herdr";

// Bind the confirmation to the row that opened it, never to the active tab.
export class DeleteTeam {
  constructor(options, cx) {
    this.team = options.deleteTeam;
    this.overlay = options.overlay;
    this.workspace = spaces().find(w => w.id === this.team.space)?.name;
    this.focus = cx.focus_handle();
    this.focus.focus();
  }

  close() {
    this.closed = true;
    closeOverlay(this.overlay);
  }

  confirm(cx) {
    if (this.closed) return;
    const {id, space, project} = this.team;
    try {
      if (!spaces().some(w => w.id === space && !w.machine && (!w.folder || w.folder === project)))
        throw Error("Workspace changed");
      const current = cn({op:"teams",space,project}).teams.find(t => t.id === id);
      if (!current || current.name !== this.team.name || current.project !== project)
        throw Error("Team changed");
      const reply = cn({op:"team_delete",id,space,project,operation_id:"team-delete-"+id});
      if (reply?.id !== id) throw Error("Unexpected reply");
      this.close();
    } catch {
      this.failed = true;
      cx.notify();
    }
  }

  render(t) {
    return teamDialog(t,"team-delete-dialog",this.focus,()=>this.close(),body=>body
      .child(div().font_semibold().text_size(16).child("Delete this team?"))
      .child(h_flex().min_w(0).gap(8).items_center()
        .when(!!this.workspace, row => row
          .child(div().min_w(0).truncate().text_color(t.muted).tooltip(this.workspace).child(this.workspace))
          .child(div().flex_none().text_color(t.dim).child("/")))
        .child(div().min_w(0).truncate().tooltip(this.team.name).font_medium().child(this.team.name)))
      .child(div().text_color(t.muted).line_height("20px")
        .child("Activity, role links and unsent messages will be permanently removed. Your workspace, templates, sessions and terminal history will be kept. Running terminals will keep running."))
      .when(this.failed, el => el.child(div().text_color(t.blocked).child("Could not delete this team. Check the workspace and try again.")))
      .child(h_flex().pt(5).justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"team-delete-cancel","Cancel",() => this.close()))
        .child(teamButton(t,"team-delete-confirm","Delete team",cx => this.confirm(cx),"danger"))));
  }
}
