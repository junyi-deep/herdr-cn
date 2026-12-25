import { run } from "herdr";

// Both the strip and its overflow menu use the first agent in each split,
// falling back to the first pane. Build once per draw, never per tab.
export function tabLeads(all) {
  const leads = new Map();
  for (const pane of all) {
    const id = pane.tab, first = leads.get(id);
    if (!first || (pane.program?.agent && !first.program?.agent)) leads.set(id, pane);
  }
  return leads;
}

export function overflowTabs(menu,work) {
  if (Array.isArray(menu.ids)) menu.ids = new Set(menu.ids);
  return (work.find(s=>s.active)?.tabs ?? []).filter(tab=>menu.ids.has(tab.id));
}

// Only listen on the title. Enter on the sibling close button must not
// also activate the tab. Mouse selection and dragging stay in the strip.
export function tabCaption(el,t,tab,name) {
  return el.id("tab-label-"+tab.id).role("button").tab_index(0).accessibility_label(name)
    .tooltip(name).aria_selected(!!tab.active).focus(s=>s.text_color(t.accent))
    .on_key_down((e,cx)=>{
      if (e.key !== "enter" && e.key !== "space") return;
      cx.stop_propagation();
      run("tab.select",{id:tab.id});
    }).min_w(0).max_w(170).truncate().child(name);
}

export function overflowItem(el,t,menu,i,name) {
  return el.role("button").tab_index(0).accessibility_label(name).tooltip(name).focus(s=>s.text_color(t.accent))
    .on_key_down(e=>{
      // The popup's keyboard handler still owns Up, Down and Enter.
      if (e.key === "enter" || e.key === "up" || e.key === "down") menu.at = i;
      if (e.key === "up" || e.key === "down") menu.focus.focus();
    });
}
