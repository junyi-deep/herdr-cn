// Read-only bridge to the runtime. A repaint must never trigger a launch,
// delivery, retry or any other change to persisted team state.
import { cn } from "herdr";
import { readEntry } from "./workspaces.js";

export const viewData = {
  read(cx) {
    if (this.dialog || this.layoutDialog) return;
    const opt = this.options;
    const views = this.page==="templates" && opt.overlay ? [] : cn({op:"team_views"}) || [];
    this.view = views.find(v => this.docked ? v.active && v.page==="team" :
      v.space===opt.space && v.page===this.page && (v.id || "")===(opt.team || ""));
    if (this.page==="create") readEntry(this,cx);
    if (this.page==="team" && (!this.view || this.view.project !== this.scope.project)) {
      this.cache = this.current = null;
      this.data = {crews:[]};
      this.unavailable = this.t.l("The workspace is unavailable.");
      return;
    }
    const id = this.docked ? this.view?.id : opt.team;
    if (this.docked) {
      const route=JSON.stringify([this.view?.space,this.view?.project,id]);
      if (this.route!==route) {
        this.switchDraft(route);
        this.route=route;
        this.error = this.notice = "";
      }
      this.scope = {space:this.view?.space,project:this.view?.project};
    }
    this.current = id;
    // Looking at a turn can change its indicator without changing the team database.
    const key = JSON.stringify([cn({op:"revision",roles:this.docked || this.page==="team"}),id,this.scope,this.offset]);
    if (key === this.cache) return;
    this.data = {crews:[]};
    try {
      if (this.page === "team" || this.docked) {
        if (id) {
          // A dock only displays role status. Avoid transferring a full activity page.
          const next = cn({op:"team_snapshot",...this.scope,id,page:this.offset,size:this.docked?1:50});
          if (next.team.id !== id || next.team.space !== this.scope.space || next.team.project !== this.scope.project)
            throw Error(this.t.l("The workspace is unavailable."));
          if (!this.docked && !this.showPeople && !this.form) {
            // A late receipt can remove a tall diagnostic, and a terminal
            // prompt can appear without a new message. Follow these layout
            // changes only if the reader was at the bottom before this update.
            const latest = JSON.stringify([next.feed[0]?.id,next.interactions?.map(c=>c.id),
              next.feed.filter(m=>m.error || ["uncertain","failed","cancelled"].includes(m.state)).map(m=>[m.id,m.state]),
              next.conversations.filter(r=>["waiting_permission","waiting_input","blocked","waiting_auth","waiting_startup"].includes(r.status))
                .map(r=>[r.owner,r.status])]);
            const incoming = !this.offset && this.latest !== latest;
            if (this.sent || !this.cache || (incoming && this.nearBottom())) {
              this.scroll.scroll_to_item(1);
              this.unread = false;
            } else if (incoming) this.unread = true;
            this.latest = latest;
          }
          this.sent = false;
          this.data = next;
        }
      } else this.data = cn({op:"templates",...(this.page==="create" ? this.scope : {})});
      this.unavailable = "";
    } catch(e) { this.unavailable = String(e.message ?? e); }
    this.cache = key;
  },

  nearBottom() {
    return this.scroll.offset().y + this.scroll.viewport_size().height >= this.scroll.content_size().height - 40;
  },

  switchDraft(route) {
    // Keep unfinished role forms in this dock only. A draft belongs to a
    // specific workspace, project, team and membership snapshot.
    this.drafts ??= new Map();
    this.menu = this.review = this.search = null;
    if (this.form) {
      this.form.menu = null;
      this.drafts.set(this.route,this.form);
      this.form = null;
    }
    const draft = this.drafts.get(route);
    if (draft) {
      this.form = draft;
      this.drafts.delete(route);
    }
    if (this.drafts.size > 4) {
      const oldest = this.drafts.keys().next().value;
      this.releaseForm(this.drafts.get(oldest));
      this.drafts.delete(oldest);
    }
    this.scroll.scroll_to_item(0);
  },
};
