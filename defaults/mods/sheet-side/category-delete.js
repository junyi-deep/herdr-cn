import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { closeOverlay, cn } from "herdr";
import { roleLabel, teamButton, teamDialog, teamsEnabled } from "./teams.js";

const reviewText = text => cn({op:"translate",text});
const deletableRole = status => ["idle","done","unreported","failed","offline","exited","closed"].includes(status);
const reviewLine = (value,color) => div().min_w(0).flex_1().truncate().text_ellipsis_middle()
  .line_height("19px").text_color(color).child(value);
const reviewEntry = (t,id,tip) => v_flex().id("category-delete-"+id).tab_index(0)
  .min_w(0).w_full().flex_none().rounded(4).tooltip(tip).accessibility_label(tip)
  .focus(s=>s.bg(t.selected));
const reviewPair = (name,info,t,color=t.muted) => h_flex().min_w(0).w_full().flex_none().gap(10)
  .child(reviewLine(name,t.foreground).font_medium())
  .child(div().min_w(0).max_w("52%").truncate().text_size(12).text_color(color).child(info));

function reviewTeam(t,team,key,folder) {
  const shells = reviewText("Extra terminals")+" "+team.shells;
  return v_flex().w_full().min_w(0).flex_none().pl(12).border_l(2).border_color(t.border)
    .child(reviewEntry(t,"team-"+key,[team.name,team.project,shells,team.id].join("\n"))
      .child(reviewPair(team.name,shells,t))
      .when(team.project!==folder,el=>el.child(reviewLine(team.project,t.muted).flex_none().text_size(12))))
    .children(team.roles.map(({member,status},index)=>{
      const label = status==="closed" ? reviewText("Closed") : status==="busy" ? reviewText("Working") : roleLabel(status,reviewText);
      const warning = !deletableRole(status) || status==="unreported";
      return reviewEntry(t,"role-"+key+"-"+index,"@"+member+" · "+label).text_size(12)
        .child(reviewPair("@"+member,label,t,warning?t.blocked:t.muted));
    }));
}

function reviewSpace(t,space,index) {
  const machine = space.machine || reviewText("This computer");
  const folder = space.folder || reviewText("No folder");
  const totals = reviewText("Tabs")+" "+space.tabs+"  ·  "+reviewText("Regular terminals")+" "+space.terminals;
  return v_flex().w_full().flex_none().min_w(0).gap(6).px(10).py(9)
    .when(index>0,el=>el.border_t(1).border_color(t.border))
    .child(reviewEntry(t,"space-"+index,[space.name,machine,folder,totals,space.id].join("\n"))
      .child(reviewPair(space.name,machine,t))
      .child(reviewLine(folder,t.muted).flex_none().text_size(12))
      .child(div().text_size(12).text_color(t.muted).line_height("18px").child(totals)))
    .children(space.teams.map((team,j)=>reviewTeam(t,team,index+"-"+j,space.folder)));
}

// This is the host's immutable review, not a fresh query of the sidebar.
// Only the native owner of the dialog can resolve and close these spaces.
export class CategoryDelete {
  constructor({overlay,categoryDelete},cx) {
    this.overlay = overlay;
    this.review = categoryDelete;
    this.hasTeams = this.review.spaces.some(s=>s.teams.length);
    const roles = this.review.spaces.flatMap(space=>space.teams.flatMap(team=>team.roles));
    this.blocked = !this.review.spaces.length || roles.some(role=>!deletableRole(role.status));
    this.manual = roles.some(role=>role.status==="unreported");
    this.checked = false;
    this.focus = cx.focus_handle();
    this.focus.focus();
  }

  close() {
    if (this.closed || this.submitted) return;
    this.closed = true;
    closeOverlay(this.overlay);
  }

  allowed() {
    return !this.closed && !this.submitted && !this.failed && !this.blocked &&
      (!this.manual || this.checked) && (!this.hasTeams || teamsEnabled());
  }

  confirm(cx) {
    if (!this.allowed()) return;
    this.submitted = true;
    try {
      cn({op:"category_commit",confirm_idle:this.checked});
    } catch {
      this.failed = true;
      this.submitted = false;
    }
    cx.notify();
  }

  idleCheck(t) {
    const label = "I verified that every role with unknown activity is idle.";
    return h_flex().id("category-delete-idle").role("check_box").aria_selected(this.checked)
      .tab_index(0).accessibility_label(label).tooltip(label).gap(8).items_center().rounded(6)
      .min_w(0).w_full().flex_none().cursor_pointer().border_1().border_color("#00000000").p(5)
      .hover(s=>s.bg(t.hover)).focus(s=>s.border_color(t.accent))
      .on_click((_e,cx)=>{
        if (this.submitted || this.closed || this.failed) return;
        this.checked = !this.checked;
        cx.notify();
      })
      .child(h_flex().size(16).flex_none().items_center().justify_center().rounded(4).border_1()
        .border_color(this.checked?t.accent:t.dim)
        .when(this.checked,el=>el.bg(t.accent).child(svg("mods/workspace-chrome/check.svg")
          .size(13).text_color(t.solid_foreground))))
      .child(div().flex_1().min_w(0).line_height("19px").whitespace_normal().child(label));
  }

  render(t) {
    const {name,spaces} = this.review;
    const count = reviewText("Workspaces to remove")+" "+spaces.length;
    if (this.hasTeams && !teamsEnabled()) return teamDialog(t,"category-delete",this.focus,()=>this.close(),body=>body
      .child(div().text_color(t.blocked).whitespace_normal().child("Restore suspended teams before deleting these workspaces."))
      .child(teamButton(t,"category-delete-cancel","Cancel",()=>this.close())));
    const allowed = this.allowed();
    return teamDialog(t,"category-delete",this.focus,()=>this.close(),body=>body
      .child(div().font_semibold().text_size(16).child("Delete this category and all its workspaces?"))
      .child(reviewEntry(t,"name",name+" · "+count).child(reviewPair(name,count,t)))
      .child(div().line_height("20px").whitespace_normal()
        .child(this.hasTeams ? "All listed terminals will stop. Unsaved input, team activity, role links and unsent messages will be lost. Files on disk and saved CLI conversations will be kept." :
          "All listed terminals will stop. Unsaved input will be lost. Files on disk and saved CLI conversations will be kept."))
      .when(this.hasTeams,el=>el.child(div().line_height("20px").whitespace_normal()
        .child("Stopping roles unloads their team MCP and hooks. No sessions will restart or global settings change."))
        .child(div().text_color(t.muted).line_height("20px").whitespace_normal()
          .child("Former roles lose team access. If their old CLI processes are still running, close them manually to unload MCP and hooks.")))
      .child(v_flex().id("category-delete-list").min_w(0).w_full().max_h(270).overflow_y_scrollbar().mode("hover")
        .rounded(9).border_1().border_color(t.border).children(spaces.map((s,i)=>reviewSpace(t,s,i))))
      .when(this.blocked,el=>el.child(div().id("category-delete-blocked").text_color(t.blocked).line_height("20px")
        .child("Some roles are busy or their status cannot be verified. Wait for them to become idle, then reopen this dialog.")))
      .when(this.manual && !this.blocked && !this.failed,el=>el.child(this.idleCheck(t)))
      .when(this.failed,el=>el.child(div().text_color(t.blocked).line_height("20px")
        .child("Deletion was not confirmed. Check the category and running sessions before reopening this dialog.")))
      .child(h_flex().justify_end().gap(8).flex_wrap()
        .child(teamButton(t,"category-delete-cancel","Cancel",()=>this.close()).disabled(!!this.submitted))
        .child(teamButton(t,"category-delete-confirm","Delete category and workspaces",cx=>this.confirm(cx),"danger")
          .disabled(!allowed).when(!allowed,el=>el.opacity(0.45).cursor_default()))));
  }
}
