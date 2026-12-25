import { build, search } from "./model.js";

const liveRole = row => row.kind === "role" && row.args.props.team_target !== "feed";
const belongs = (row, filter) => filter === "all" || row.kind === filter || (filter === "session" && liveRole(row));

// One overlay owns one projection. Retain derived display rows only, never
// terminal records (which may include labels, command lines or reports).
export class SearchProjection {
  constructor(host, en) {
    this.host = host;
    this.en = en;
  }

  snapshot(force = false) {
    const { cn, checking, spaces, panes, terminals, props } = this.host;
    const enabled = checking() || cn({op:"team_enabled"})?.enabled !== false;
    const rev = cn({op:"revision", roles:true, navigation:true});
    const roles = rev?.roles ?? rev;
    const navigation = rev?.navigation;
    // Older hosts and standalone Mod checks can return just a number. Their
    // revision does not cover ordinary tabs, so never reuse those rows.
    const previous = !force && typeof navigation === "string" && enabled === this.enabled && roles === this.roles;
    const unchanged = previous && this.navigation === navigation;
    if (unchanged && (!this.failed || Date.now() < this.retryAfter))
      return this.rows;

    const work = spaces();
    const groups = new Map();
    const teams = [];
    let failed = false, needsHistory = false;
    for (const w of work) {
      if (!enabled || w.machine) continue;
      let group = previous && this.groups.get(w.id);
      // Query by workspace only. Changing its folder rechecks eligibility
      // against live workspace history without invalidating other workspaces.
      if (!group) {
        try {
          const data = cn({op:"teams", space:w.id, roles:true});
          group = data.teams.filter(team => team.space === w.id);
        } catch {
          failed = true;
          continue;
        }
      }
      groups.set(w.id, group);
      for (const team of group) {
        if (w.folder && w.folder !== team.project) needsHistory = true;
        teams.push(team);
      }
    }
    // History is authorized for the search popup, not a docked Mod copy.
    const history = needsHistory && typeof props().overlay === "string" ? cn({op:"workspace_folders"}) : {};
    const rows = build({spaces:work, teams, history, views:enabled ? cn({op:"team_views"}) : [],
      panes:panes(), terminals:terminals(), en:this.en});
    // Retry once immediately, then bound retries during repeated redraws.
    // A changed revision or an explicit activation always takes precedence.
    this.retryAfter = failed && unchanged && this.failed ? Date.now()+1000 : 0;
    Object.assign(this, {rows, groups, enabled, roles, navigation, failed, matches:null});
    return rows;
  }

  results(query, filter) {
    const rows = this.snapshot();
    if (!this.enabled && (filter === "team" || filter === "role")) filter = "all";
    if (!this.matches || this.query !== query) {
      this.query = query;
      this.matches = search(rows, query);
      const counts = {all:this.matches.length, space:0, team:0, role:0, session:0};
      for (const row of this.matches) {
        counts[row.kind]++;
        if (liveRole(row)) counts.session++;
      }
      this.counts = counts;
      this.filtered = null;
    }
    if (this.filtered !== filter) {
      this.list = filter === "all" ? this.matches : this.matches.filter(row => belongs(row, filter));
      this.filtered = filter;
    }
    return {list:this.list, counts:this.counts, enabled:this.enabled, failed:this.failed, filter};
  }

  resolve(key, query, filter) {
    // Re-read the exact identity on every activation. Searching only that
    // target avoids ranking thousands of unrelated rows again on Enter.
    const row = this.snapshot(true).find(r => r.key === key);
    return row && belongs(row, filter) && search([row], query)[0];
  }
}
