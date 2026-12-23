// The host decides which destinations are legal at the time of the click.
// Intersect that list with live identities. A new tab at the same position,
// even with the same name, must never replace a missing destination.
const text = value => String(value ?? "").replace(/[\u0000-\u001f\u007f-\u009f]/g, " ").trim();
const detail = (...parts) => [...new Set(parts.map(text).filter(Boolean))].join(" · ");
const paneName = pane => text(pane?.name || pane?.title || pane?.program?.name || pane?.terminal || pane?.mod);

function tabName(tab, panes) {
  const lead = panes.find(p => p.program?.agent) ?? panes[0];
  const program = lead?.program?.name;
  // Follow sheet-tabs. Keep explicit names and ignore status glyphs and directory titles.
  const named = tab.named ?? !!tab.name;
  if (lead?.program?.agent && (!named || tab.name === program)) {
    const title = text(lead.title).replace(/^[^\p{L}\p{N}\p{Ps}\p{Pi}~/]+/u, "").replace(/^\[ [!.] \] /, "");
    if (title && !/^[~/]|^[A-Za-z]:\\|@/.test(title) && title !== lead.terminal && title.toLowerCase() !== lead.program.key) return title;
  }
  return text(named ? tab.name : program || paneName(lead) || tab.name || "Terminal");
}

export function choices({source, kind, targets}, spaces, panes, selectedSpace, query) {
  const origin = spaces.find(s => s.id === source?.space);
  const tab = origin?.tabs.find(t => t.id === source.tab);
  const original = panes.filter(p => p.tab === source?.tab);
  const pane = original.find(p => p.pane === source?.pane);
  if (!tab || (kind === "pane" && (!pane || (source.terminal && pane.terminal !== source.terminal)))) return null;
  const title = detail(origin.name, tabName(tab, original), kind === "pane" ? paneName(pane) : "");
  if (kind === "new-space") return {title, results:[]};
  const allowed = new Map((targets ?? []).map(t => [t.space, new Set(t.tabs)]));
  const rows = [];
  let parent;
  for (const [i, w] of spaces.entries()) {
    const ids = allowed.get(w.id);
    if (!ids || (origin.machine ?? null) !== (w.machine ?? null)) continue;
    if (kind === "tab" && w.id === origin.id) continue;
    const tabs = w.tabs.filter(t => t.id !== source.tab && ids.has(t.id));
    if (kind === "pane" && !tabs.length) continue;
    const space = {id:w.id, index:w.index || i+1, title:text(w.name), detail:detail(w.machine, w.folder) || w.id};
    if (!selectedSpace) rows.push(space);
    else if (w.id === selectedSpace) {
      parent = space;
      const byTab = new Map(tabs.map(t => [t.id, []]));
      for (const p of panes) byTab.get(p.tab)?.push(p);
      for (const target of tabs) {
        const group = byTab.get(target.id);
        const lead = group.find(p => p.program?.agent) ?? group[0];
        rows.push({
          id:target.id, index:target.index || w.tabs.indexOf(target)+1, title:tabName(target, group),
          detail:detail(lead?.name, lead?.terminal, lead?.cwd || w.folder) || target.id,
          search:group.map(paneName).join(" "),
        });
      }
    }
  }
  const words = query.toLowerCase().trim().split(/\s+/);
  const results = rows.filter(r => {
    const tokens = [r.title, r.detail, r.search, r.id, "#"+r.index].join(" ").toLowerCase();
    return words.every(word => tokens.includes(word));
  });
  return {title, parent, total:rows.length, results};
}
