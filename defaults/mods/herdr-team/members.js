import { div } from "gpui-kit";
import { h_flex, Input, Popup } from "gpui-base";
import { exec, spaces, panes } from "herdr";
import { column, text, label, button, fields, field, pathField } from "./controls.js";
import { presetRoles, rolePrompt } from "./locale.js";

export const roleLabel = (t,name) =>
  label(t,name).max_w("40%").truncate();

const defaults = (agent,prefs) => ({cli:prefs[agent] || "",args:agent === "codex" ? "--no-daemon" : ""});

function uniqueName(base,taken,separator) {
  const chars = [...base];
  for (let i=1;;i++) {
    const suffix = i===1 ? "" : separator+i;
    const value = chars.slice(0,64-suffix.length).join("")+suffix;
    if (!taken.has(value)) return value;
  }
}

// Only new members receive automatic names. A saved profile may intentionally
// have no display name, and its @handle must never follow a role change.
function fillRole(t,form,m) {
  const {input,generated} = m;
  const role = input.role.ref.value().trim();
  if (!role) return;
  const fill = (key,value) => {
    const ref = input[key].ref, before = ref.value();
    if (before.trim() && before !== generated[key]) return;
    generated[key] = value;
    if (before !== value) ref.set_value(value);
  };
  if (m.fresh) {
    const ids = new Set(["user","system"]), names = new Set();
    for (const p of form.target?.crew.members ?? []) {
      ids.add(p.id);
      names.add(p.display_name || p.id);
    }
    for (const p of form.rows) {
      if (p===m) continue;
      const id = p.input.id.ref.value().trim();
      ids.add(id);
      names.add(p.input.display_name.ref.value().trim() || id);
    }
    const base = role.replace(/[^\p{L}\p{N}._-]+/gu,"-").replace(/^-+|-+$/g,"") || "agent";
    fill("id",uniqueName(base,ids,"-"));
    fill("display_name",uniqueName(role,names," "));
  }
  fill("prompt",rolePrompt(t,role));
  m.lastRole = role;
}

// A typed role can also be committed directly with Save, without pressing +.
export function commitRole(t,form,m) {
  if (m.input.role.ref.value().trim() !== m.lastRole) fillRole(t,form,m);
}

export function initRole(view,form,m,key) {
  const role = m.input.role, menu = key+"-roles";
  m.generated = {};
  m.lastRole = role.ref.value().trim();
  if (m.fresh) fillRole(view.t,form,m);
  role.ref.on("change",(_e,cx) => {
    if (role.active) form.menu = menu;
    cx.notify();
  });
  role.ref.on("submit",(_e,cx) => {
    fillRole(view.t,form,m);
    if (form.menu === menu) form.menu = null;
    cx.notify();
  });
}

// An inherited path is a live preference, never copy it into the stored override.
// Keep unsaved edits per agent when switching between Claude and Codex.
export function overrides(m) {
  const out = {};
  for (const key of ["cli","args"]) {
    const value = m.input[key].ref.value();
    out[key] = value === m.inherited[key] && !m.explicit[key] ? "" : value;
  }
  return out;
}

export function switchAgent(m,agent,prefs) {
  if (agent === m.agent) return;
  // An empty draft and a field that still follows preferences are distinct.
  const draft = m.edits[m.agent] = {explicit:m.explicit};
  for (const key of ["cli","args"]) {
    const value = m.input[key].ref.value();
    if (m.explicit[key] || value !== m.inherited[key]) draft[key] = value;
  }
  m.agent = agent;
  m.inherited = defaults(agent,prefs);
  const saved = m.edits[agent];
  m.explicit = saved?.explicit ?? {cli:false,args:false};
  for (const key of ["cli","args"]) {
    m.input[key].ref.set_value(saved?.[key] ?? m.inherited[key]);
  }
}

export function member(view,key,seed) {
  const t = view.t;
  const agent = seed?.agent ?? "claude";
  const inherited = defaults(agent,view.preferences);
  const input = fields({
    id:seed?.id,display_name:seed?.display_name,role:seed?.role ?? t.l(key === 2 ? "Reviewer" : "Developer"),
    prompt:seed?.prompt,
    cwd:seed?.cwd,worktree:seed?.worktree,cli:seed?.cli || inherited.cli,
    args:seed?.args?.length ? seed.args.join("\n") : inherited.args,
  },["prompt","args"],{cwd:t.l("Use the project folder"),args:t.l("No extra arguments")});
  const m = {key,agent,input,original:seed,avatar:seed?.avatar || "",advanced:false,inherited,edits:{},
    explicit:{cli:!!seed?.cli,args:!!seed?.args?.length},fresh:!seed,legacyDuty:seed?.duty};
  input.cwd.ref.on("change",(_e,cx) => {
    if (view.form?.menu === "member-"+key+"-worktree") view.form.menu = null;
    cx.notify();
  });
  for (const key of ["id","display_name","worktree","cli","args"])
    input[key].ref.on("change",(_e,cx) => cx.notify());
  return m;
}

function roles(view,t) {
  let saved = [];
  try { saved = JSON.parse(localStorage.getItem("crew-roles") || "[]"); } catch {}
  return [...new Set([...presetRoles.map(t.l),...(view.data.crews ?? []).flatMap(c => c.members.map(m => m.role)),
    ...((view.form?.target ?? view.data.team)?.crew.members.map(m => m.role) ?? []),
    ...(Array.isArray(saved) ? saved : [])].filter(name => typeof name === "string" && name.trim()))];
}

// Keep option lists outside the measured disclosure and the two-column row.
// Re-measure the trigger when the sidebar or window changes size.
export function picker(form,t,id,trigger,options,popupWidth,above=false) {
  const key = id+"-width";
  // Both regions receive outside presses during capture. Only dismiss a press
  // outside both, so pressing the arrow again reaches its own toggle handler.
  let outside = 0;
  const dismiss = (event,cx) => {
    if (event.button === "left" && ++outside === 2 && form.menu === id) { form.menu = null; cx.notify(); }
  };
  trigger.when(form.menu === id, el => el.on_mouse_down_out(dismiss)
    .on_window_mouse_up("left",() => outside = 0))
    .id("cn-trigger-"+id).on_size_change(({width},cx) => {
    if (width > 0 && form[key] !== width) {
      form[key] = width;
      if (form.menu === id) cx.notify();
    }
  });
  const popup=Popup.new("cn-popup-"+id,trigger).w_full().anchor(above?"bottom_left":"top_left");
  if (form.menu!==id) return popup;
  const viewport=globalThis.window?.viewport_size?.(), zoom=t.zoom || 1;
  const width=popupWidth ?? (form[key] ? form[key]/zoom : 220);
  // Popup repositions at the window edges. At high zoom the menu itself
  // can be taller than the window, including its filter and action rows.
  return popup.content(column().id("cn-options-"+id)
    .w(viewport?.width ? Math.min(width,Math.max(1,viewport.width/zoom-24)) : width)
    .when(viewport?.height,el=>el.max_h(Math.max(1,viewport.height/zoom-24)).overflow_y_scrollbar().mode("hover"))
    .when(above,el=>el.mb(4)).when(!above,el=>el.mt(4))
    .gap(2).p(5).rounded(12).border_1().border_color(t.border)
    .bg(t.surface).shadow_md().on_scroll_wheel((_e,cx) => cx.stop_propagation())
    .on_mouse_down_out(dismiss)
    .child(options()));
}

const optionList = (id,count) => column().id("cn-list-"+id).gap(2)
  .h(Math.min(190, count * 32 - 2)).overflow_y_scrollbar().mode("hover");

export function rolePicker(view,t,m,k) {
  const {l} = t, f = view.form ?? view.edit, id = k+"-roles", open = f.menu === id;
  const {ref,active} = m.input.role, current = ref.value();
  const choose = value => { ref.set_value(value); fillRole(t,f,m); f.menu = null; };
  const add = () => {
    const name = ref.value().trim();
    if (!name) { ref.focus(); return; }
    const custom = [name,...roles(view,t)].filter(r => !presetRoles.map(l).includes(r));
    localStorage.setItem("crew-roles",JSON.stringify([...new Set(custom)].slice(0,64)));
    choose(name);
  };
  const items = open ? roles(view,t) : [];
  const trigger = h_flex().items_center().gap(1).h(34).w_full().min_w(0).rounded(10).px(2).border_1().bg(t.surface)
      .border_color(active || open ? t.accent : t.input)
      .child(Input.new(ref).flex_1().min_w(0).h(30).px(8).text_size(13)
        .text_color(t.foreground).accessibility_label(l("Role")))
      .child(button(t,id,l("Choose role"),() => f.menu = open ? null : id,"icon","chevron-down")
        .flex_none().size(28).px(4).rounded(8).when(open,el=>el.bg(t.selected)))
      .child(button(t,k+"-add-role",l("Add role"),add,"icon","plus",l("Add role")+" · "+current)
        .flex_none().size(28).px(4).rounded(8));
  return column().gap(4).child(label(t,l("Role")))
    .child(picker(f,t,id,trigger,() => optionList(id,items.length)
      .children(items.map((name,i) =>
        button(t,k+"-role-"+i,name,() => choose(name),current === name ? "on" : "plain")
          .aria_selected(current === name).w_full().flex_none().justify_start().rounded(8).px(8)))));
}

export function workspaceFolders(preferred) {
  const local = spaces().filter(s => !s.machine)
    .sort((a,b)=>Number(b.id===preferred)-Number(a.id===preferred));
  const tabs = new Set(local.flatMap(s => (s.tabs ?? []).map(tab => tab.id)));
  return [...new Set([...local.map(s => s.folder),...panes().filter(p => tabs.has(p.tab)).map(p => p.cwd)].filter(Boolean))];
}

export function linkedTrees(output,root) {
  const normalize = s => {
    const path = s.replaceAll("\\","/").replace(/\/$/,"");
    return /^(?:[a-z]:\/|\/\/)/i.test(path) ? path.toLowerCase() : path;
  };
  const current = normalize(root);
  return output.split("\0\0").slice(1).flatMap(record => {
    const first = record.split("\0")[0];
    if (!first.startsWith("worktree ") || record.includes("\0prunable ")) return [];
    const path = first.slice(9);
    return normalize(path) === current ? [] : [path];
  });
}

// Long Windows paths frequently share a prefix. Keep the folder name visible
// in narrow menus and expose the entire path in the tooltip and accessible name.
function directoryLabel(path) {
  const leaf = path.replace(/[\\/]+$/,"").split(/[\\/]/).pop();
  return leaf && path.length > 36 ? leaf+"  ·  "+path : path;
}

function filteredFolders(f) {
  const normalize = path => path.toLowerCase().replaceAll("\\","/");
  const query = normalize(f.aux.query.ref.value().trim());
  return f.paths.filter(path => normalize(path).includes(query));
}

export function submitFolder(f) {
  const row = f.rows.find(m => m.key === f.open);
  if (!row) return;
  const key = ["cwd","worktree"].find(name => f.menu === "member-"+row.key+"-"+name);
  if (!key) return;
  const paths = filteredFolders(f);
  if (paths.length !== 1) return;
  const ref = row.input[key].ref;
  f.menu = null;
  ref.set_value(paths[0]);
  ref.focus();
}

export function directoryPicker(view,t,m,k,tree) {
  const f = view.form, {l} = t, key = tree ? "worktree" : "cwd", id = k+"-"+key;
  const ref = m.input[key].ref, open = f.menu === id;
  const name = l(tree ? "Git worktree (optional)" : "Working directory");
  const root = m.input.cwd.ref.value().trim() || f.target?.project || view.scope?.project;
  const toggle = cx => {
    f.menu = open ? null : id;
    f.request = null;
    if (open) return;
    f.aux.query.ref.set_value("");
    f.aux.query.ref.focus();
    if (!tree) { f.paths = workspaceFolders(f.target?.space || view.scope?.space); return; }
    f.paths = [];
    if (!root || !/^(?:[a-z]:[\\/]|\/|\\\\)/i.test(root)) { f.treeStatus = l("Choose a working directory first."); return; }
    f.treeStatus = l("Loading…");
    const request = f.request = {};
    cx.spawn(async cx => {
      try {
        const result = await exec("git",["worktree","list","--porcelain","-z"],{cwd:root,timeout:5000});
        if (view.form !== f || f.menu !== id || f.request !== request) return;
        f.paths = result.code === 0 ? linkedTrees(result.stdout,root) : [];
        f.treeStatus = result.code === 0 ? "" : l("Cannot list worktrees.");
      } catch {
        if (view.form !== f || f.menu !== id || f.request !== request) return;
        f.treeStatus = l("Cannot list worktrees.");
      }
      cx.notify();
    });
  };
  const paths = open ? filteredFolders(f) : [];
  const trigger = h_flex().w_full().min_w(0).gap(4).items_start()
      .child(div().flex_1().min_w(0).child(tree ? field(t,m.input,key,name) : pathField(view,t,id,m.input,key,name)))
      .child(button(t,id+"-list",l(tree ? "Choose worktree" : "Search workspaces"),toggle,"icon",open ? "chevron-down" : "search")
        .mt(24).flex_none().when(open,el=>el.bg(t.selected)));
  return picker(f,t,id,trigger,() => column().gap(4).p(3)
      .child(field(t,f.aux,"query",l("Filter folders")))
      .child(paths.length ? optionList(id,paths.length).children(paths.map((p,i) =>
        button(t,id+"-"+i,directoryLabel(p),() => { ref.set_value(p); f.menu = null; },"plain",tree ? "branch" : "folder",p)
          .flex_none().justify_start().rounded(8).px(8))) : label(t,(tree && f.treeStatus) || l("No matching folders")).p(6)));
}
