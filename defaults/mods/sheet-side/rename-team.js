import { div } from "gpui-kit";
import { h_flex, Input, InputState } from "gpui-base";
import { teamDialog, teamButton, teamsEnabled } from "./teams.js";
import { closeOverlay, cn, run } from "herdr";
import { belongsToWorkspace, localWorkspace } from "./workspace-folders.js";

export class RenameTeam {
  constructor(options,cx) {
    this.team=options.renameTeam;
    this.overlay=options.overlay;
    this.focus=cx.focus_handle();
    this.name=InputState.new({value:this.team.name});
    this.name.on("submit",(_e,cx)=>this.save(cx));
    this.name.focus();
    this.name.set_selected_range({start:0,end:this.team.name.length});
  }

  close() {
    if (this.closed) return;
    this.closed=true;
    this.name.release();
    closeOverlay(this.overlay);
  }

  save(cx) {
    if (this.closed || !teamsEnabled()) return;
    const {id,space,project,name:expected_name}=this.team;
    const name=this.name.value().trim();
    if (!name || [...name].length>64 || /[\u0000-\u001f\u007f-\u009f]/u.test(name)) {
      this.error="Enter a team name with 1–64 characters.";
      this.name.focus();
      cx.notify();
      return;
    }
    if (name===expected_name) return this.close();
    try {
      if (!belongsToWorkspace(localWorkspace(space),project))
        throw Error("Workspace changed");
      if (this.pending?.name!==name)
        this.pending={name,operation_id:"rename-"+Date.now()+"-"+Math.random().toString(36).slice(2)};
      const reply=cn({op:"team_rename",id,space,project,expected_name,...this.pending});
      if (reply?.id!==id || reply.name!==name) throw Error("Unexpected reply");
      // Only existing tabs for this exact team follow the new name. A closed
      // team remains closed. Its next tab will use the saved name.
      const tabs=new Set(cn({op:"team_views"}).filter(v=>v.tab && v.page==="team" &&
        v.id===id && v.space===space && v.project===project).map(v=>v.tab));
      for (const tab of tabs) run("tab.rename",{id:tab,name});
      this.close();
    } catch {
      this.error="Could not rename this team. Check the workspace and try again.";
      cx.notify();
    }
  }

  render(t) {
    return teamDialog(t,"team-rename-dialog",this.focus,()=>this.close(),body=>body
      .child(div().font_semibold().text_size(16).child("Rename team"))
      .child(div().min_w(0).text_color(t.muted).truncate().tooltip(this.team.project).child(this.team.project))
      .child(Input.new(this.name).accessibility_label("Rename team").h(36).w_full().px(9).rounded(9)
        .border_1().border_color(t.input).focus(s=>s.border_color(t.accent)))
      .when(!!this.error,el=>el.child(div().text_color(t.blocked).child(this.error)))
      .child(h_flex().pt(5).justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"team-rename-cancel","Cancel",()=>this.close()))
        .child(teamButton(t,"team-rename-confirm","Rename",cx=>this.save(cx),"primary"))));
  }
}
