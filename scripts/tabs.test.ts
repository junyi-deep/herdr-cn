import { afterAll, beforeEach, expect, setSystemTime, test } from "bun:test";
import { readFile } from "node:fs/promises";

// Exercise the shipped tab bars without a window or a core.
type Handler = (event: unknown) => void;
class Element {
  nodes: Element[] = [];
  calls: Record<string, unknown[]> = {};
  findById(id: string): Element | undefined {
    if (this.calls.id?.[0] === id) return this;
    for (const child of this.nodes) {
      const found = child?.findById?.(id);
      if (found) return found;
    }
  }
  constructor() {
    const proxy: Element = new Proxy(this, {
      get: (target, key: string) => key in target ? Reflect.get(target, key) : (...args: unknown[]) => {
        if (key === "child") target.nodes.push(args[0] as Element);
        else if (key === "children") target.nodes.push(...(args[0] as Element[]));
        else if (key === "when") { if (args[0]) (args[1] as (el: Element) => void)(proxy); }
        else target.calls[key] = args;
        return proxy;
      },
    });
    return proxy;
  }
}
const source = await readFile(new URL("../defaults/mods/tabs/main.js", import.meta.url), "utf8");
const element = () => new Element();
const commands: string[] = [];
const store: Record<string, string> = {};
const values: Record<string, unknown> = {
  View: class {}, div: element, svg: element, image: element, h_flex: element,
  ScrollHandle: { new: () => ({ scroll_to_item() {} }) },
  spaces: () => [{ id: "s1", active: true, tabs: [{ id: "t1", name: "a" }, { id: "t2", name: "b", active: true }, { id: "t3", name: "c" }] }],
  panes: () => [], run(command: string) { commands.push(command); }, openOverlay() {}, theme: () => ({}),
  window: () => null, shared: () => null, layout: () => null, settings: () => ({ zoom: 1 }),
  localStorage: { getItem: (key: string) => store[key] ?? null, setItem(key: string, value: string) { store[key] = value; } },
};
const Tabs = new Function(...Object.keys(values), source.replace(/^import .*;\r?\n/gm, "").replace("export default class Tabs", "return class Tabs"))(...Object.values(values));

let now = 1_000_000;
function wheel() {
  const view = new Tabs();
  view.init();
  // The mod is plain JS: its handler's shape is the documented ScrollWheelEvent listener.
  const handler = (view.render() as Element).calls.on_scroll_wheel[0] as Handler;
  return (y: number, touch_phase = "moved", lines?: number, ms = 8) => {
    now += ms;
    setSystemTime(new Date(now));
    handler({ delta: { x: 0, y }, delta_lines: lines === undefined ? undefined : { x: 0, y: lines }, touch_phase });
  };
}
beforeEach(() => { commands.length = 0; });
// Bun runs every test file in one process: give the later ones the real clock.
afterAll(() => setSystemTime());

test("a short touchpad swipe switches one tab", () => {
  const send = wheel();
  for (let i = 0; i < 12; i++) send(-6);
  expect(commands).toEqual(["tab.next"]);
});

test("a nudge below the threshold switches nothing", () => {
  const send = wheel();
  for (let i = 0; i < 3; i++) send(-5);
  expect(commands).toEqual([]);
});

test("each notch of a smooth-scrolling mouse switches one tab", () => {
  const send = wheel();
  // macOS smooths one notch into about 28 events of 1 px.
  for (let i = 0; i < 28; i++) send(-1, "moved", undefined, 10);
  send(-1, "moved", undefined, 700);
  for (let i = 0; i < 27; i++) send(-1, "moved", undefined, 10);
  expect(commands).toEqual(["tab.next", "tab.next"]);
});

test("a long swipe keeps switching, a tab per 60 px", () => {
  const send = wheel();
  // 20 px for the first tab, then 60 px each: 400 px is seven tabs.
  for (let i = 0; i < 40; i++) send(10, "moved", undefined, 40);
  expect(commands).toEqual(Array(7).fill("tab.prev"));
});

test("a fast flick shows each tab it passes for at least 100 ms", () => {
  const send = wheel();
  // 1200 px within 240 ms: enough for twenty tabs, time for three.
  for (let i = 0; i < 30; i++) send(-40);
  expect(commands).toEqual(["tab.next", "tab.next", "tab.next"]);
});

test("a pause or a turn starts a new gesture", () => {
  const send = wheel();
  for (let i = 0; i < 12; i++) send(-6);
  send(-30, "moved", undefined, 400);
  for (let i = 0; i < 4; i++) send(-5);
  for (let i = 0; i < 12; i++) send(6, "moved", undefined, 20);
  expect(commands).toEqual(["tab.next", "tab.next", "tab.prev"]);
});

test("each wheel notch switches one tab", () => {
  const send = wheel();
  send(-20, "moved", -1);
  send(-20, "moved", -1);
  send(2, "moved", 0.1);
  expect(commands).toEqual(["tab.next", "tab.next", "tab.prev"]);
});

const label = new Function("View", `${source.replace(/^import .*;\r?\n/gm, "").replace("export default class Tabs", "class Tabs")}; return label;`)(class {});

const claude = { program: { name: "Claude Code", key: "claude", agent: true }, title: "my-task" };

test("opening an agent from the + menu leaves the tab label free to follow the shell and the next agent", async () => {
  const menuSource = await readFile(new URL("../defaults/mods/new-menu/main.js", import.meta.url), "utf8");
  const launches: { name?: string; space: string; argv: string[] }[] = [];
  const globals = {
    ...values, v_flex: element, keys: () => [], props: () => ({}), closeOverlay() {},
    run(command: string, args: typeof launches[number]) {
      expect(command).toBe("tab.new");
      launches.push(args);
    },
  };
  const Menu = new Function(...Object.keys(globals), menuSource.replace(/^import .*;\r?\n/gm, "").replace("export default class NewMenu", "return class NewMenu"))(...Object.values(globals));
  const menu = new Menu();
  menu.agents = [{ ...claude.program, run: ["claude"], installed: true }];
  const root: Element = menu.render();
  (root.findById("claude")!.calls.on_click[0] as () => void)();
  (root.calls.on_key_down[0] as Handler)({ key: "1", modifiers: {} });

  expect(launches).toHaveLength(2);
  for (const launch of launches) {
    expect(launch.space).toBe("s1");
    expect(launch.argv).toEqual(["claude"]);
    const tab = { name: launch.name || "2", named: Boolean(launch.name) };
    expect(label(tab, { program: claude.program })).toBe("Claude Code");
    expect(label(tab, { program: { name: "bash" } })).toBe("bash");
    expect(label(tab, { program: { key: "codex", name: "Codex", agent: true } })).toBe("Codex");
  }
});

test("a tab Herdr named after its agent follows the agent's session title", () => {
  expect(label({ name: "Claude Code", named: true }, claude)).toBe("my-task");
  expect(label({ name: "", named: false }, claude)).toBe("my-task");
  expect(label({ name: "", named: false }, { ...claude, title: "✦ [web] login" })).toBe("[web] login");
  expect(label({ name: "Claude Code", named: true }, { ...claude, title: "renamed-task" })).toBe("renamed-task");
});

test("an empty OSC title published as the terminal address keeps the program label", () => {
  for (const terminal of ["t2", "remote/t2"]) {
    const lead = { ...claude, terminal, title: terminal };
    expect(label({ name: "2", named: false }, lead)).toBe("Claude Code");
    expect(label({ name: "Claude Code", named: true }, lead)).toBe("Claude Code");
    expect(label({ name: "fix login", named: true }, lead)).toBe("fix login");
    expect(label({ name: "2", named: false }, { ...lead, title: "renamed-task" })).toBe("renamed-task");
  }
});

test("a name the person gave stays", () => {
  expect(label({ name: "fix login", named: true }, claude)).toBe("fix login");
});

test("a title that says nothing new keeps the tab's own name", () => {
  expect(label({ name: "Claude Code", named: true }, { ...claude, title: "Claude Code" })).toBe("Claude Code");
  expect(label({ name: "Claude Code", named: true }, { ...claude, title: "me@build-box" })).toBe("Claude Code");
  expect(label({ name: "", named: false }, { ...claude, title: "" })).toBe("Claude Code");
  expect(label({ name: "", named: false }, { ...claude, title: "~/src/api" })).toBe("Claude Code");
  expect(label({ name: "", named: false }, { ...claude, title: "✦ /tmp" })).toBe("Claude Code");
});

test("a shell's title never replaces its tab's name", () => {
  const shell = { program: { name: "zsh", key: "zsh" }, title: "vim notes.md" };
  expect(label({ name: "", named: false }, shell)).toBe("zsh");
  expect(label({ name: "notes", named: true }, shell)).toBe("notes");
  expect(label({ name: "", named: false }, undefined)).toBe("Terminal");
});

async function paneHeader(mod: string, teamSeat = true) {
  const script = await readFile(new URL(`../defaults/mods/${mod}/main.js`, import.meta.url), "utf8");
  const seat = {
    ...claude, pane: "seat-b", terminal: "t2", tab: "group", name: "开发".repeat(30),
    cwd: "/home/test/project", focused: false, zoomed: false, status: "blocked",
  };
  const sent: unknown[] = [];
  const globals = {
    ...values, home: () => "/home/test",
    props: () => ({ pane: seat.pane, terminal: seat.terminal, teamSeat }),
    panes: () => [{ pane: "seat-a", tab: seat.tab, focused: !seat.focused }, seat, { pane: "other", tab: "outside" }],
    run(command: string, args: unknown) { sent.push([command, args]); },
  };
  const Pane = new Function(...Object.keys(globals), script.replace(/^import .*;\r?\n/gm, "").replace("export default class ", "return class "))(...Object.values(globals));
  const view = new Pane();
  view.init?.();
  const cx = { notify() {}, stop_propagation() {} };
  const fire = (node: Element, method: string, event?: unknown) =>
    (node.calls[method][0] as (event: unknown, cx: unknown) => void)(event, cx);
  return { seat, sent, fire, render: (): Element => view.render(cx) };
}

for (const mod of ["sheet-pane", "pane", "terminals-pane"]) {
  test(`${mod} routes each team action to its own seat and keeps it reachable beside long names`, async () => {
    const { seat, sent, fire, render } = await paneHeader(mod);
    const head = render();
    expect(head.calls.tooltip).toEqual([seat.name]);
    expect(head.calls.tab_index).toEqual([0]);
    fire(head, "on_click");
    seat.focused = true;
    const current = render();
    const title = current.nodes.find(node => node.calls.max_w && node.calls.truncate)!;
    expect(title.nodes).toContain(seat.name);
    expect(title.calls.min_w).toEqual([0]);
    expect(title.calls.truncate).toBeDefined();
    const prefix = mod === "terminals-pane" ? "th" : "ph";
    for (const [key, label] of [["r", "Split right"], ["d", "Split down"], ["z", "Zoom pane"], ["x", "Close pane"]]) {
      const button = current.findById(`${prefix}-${key}-${seat.pane}`)!;
      expect(button.calls.role).toEqual(["button"]);
      expect(button.calls.tooltip).toEqual([label]);
      expect(button.calls.accessibility_label).toEqual([label]);
      expect(button.calls.tab_index).toEqual([0]);
      expect(button.calls.focus).toBeDefined();
      expect(button.calls.flex_none).toBeDefined();
      fire(button, "on_click");
    }
    expect(sent).toEqual([
      ["pane.focus", { pane: "seat-b" }],
      ["pane.split", { pane: "seat-b", direction: "right" }],
      ["pane.split", { pane: "seat-b", direction: "down" }],
      ["pane.zoom", { pane: "seat-b" }],
      ["pane.close", { pane: "seat-b" }],
    ]);
  });
}

test("sheet headers keep the native hover behavior and a compact way out of zoom", async () => {
  for (const team of [true, false]) {
    const { seat, sent, fire, render } = await paneHeader("sheet-pane", team);
    expect(render().findById("ph-r-seat-b")).toBeUndefined();
    fire(render(), "on_hover", true);
    expect(render().findById("ph-r-seat-b")).toBeDefined();
    fire(render(), "on_hover", false);
    seat.focused = seat.zoomed = true;
    expect(render().findById("ph-zoomed-seat-b")!.nodes).toContain("Zoomed · 2 panes");
    if (team) {
      fire(render(), "on_size_change", { width: 150 });
      expect(render().findById("ph-zoomed-seat-b")).toBeUndefined();
    }
    const restore = render().findById("ph-z-seat-b")!;
    expect(restore.calls.tooltip).toEqual(["Show all panes"]);
    fire(restore, "on_click");
    expect(sent).toEqual([["pane.zoom", { pane: "seat-b" }]]);
  }
});

test("the context menu targets the clicked seat only while its owning pane is in a tab", async () => {
  const source = await readFile(new URL("../defaults/mods/menu/main.js", import.meta.url), "utf8");
  const items = new Function("View", "terminals", "panes",
    source.replace(/^import .*;\r?\n/gm, "").replace("export default class Menu", "class Menu") + "\nreturn items;")(
    class {}, () => [{ address: "t2" }], () => [{ pane: "parent" }]);
  const menu = (pane: string, teamSeat?: string) => items({ tab: "pane", target: { pane, teamSeat, terminal: "t2" } });
  expect(menu("parent", "seat-b")).toEqual([
    ["Rename pane", "pane.rename", { pane: "seat-b" }],
    ["Split right", "pane.split", { direction: "right", pane: "seat-b" }],
    ["Split down", "pane.split", { direction: "down", pane: "seat-b" }],
    ["Zoom", "pane.zoom", { pane: "seat-b" }],
    ["Send right-clicks to pane", "terminal.right_click", { terminal: "t2", to: "program" }],
    ["Close pane", "pane.close", { pane: "seat-b" }],
  ]);
  expect(menu("parent")[0]).toEqual(["Rename", "pane.rename", { pane: "parent" }]);
  expect(menu("outside", "seat-b")).toEqual([["Send right-clicks to pane", "terminal.right_click", { terminal: "t2", to: "program" }]]);
});

const moveCx = {focus_handle:()=>({focus(){}}),stop_propagation(){},notify(){}};
async function moveScript(name:string) {
  const body = await readFile(new URL(`../defaults/mods/${name}.js`, import.meta.url), "utf8");
  return body.replace(/^import [^;]+;\r?\n/gm,"").replace(/^export (default )?/gm,"");
}
function moveButton(el:Element, label:string) {
  expect(el.calls).toMatchObject({role:["button"],tab_index:[0],tooltip:[label],accessibility_label:[label]});
  expect(el.calls.focus[0]).toBeFunction();
  return (key?:string) => key ? (el.calls.on_key_down[0] as Function)({key},moveCx) : (el.calls.on_click[0] as Function)({},moveCx);
}

test("popup retains the right-clicked tab, guards remote and team targets, and never closes before dispatch", async () => {
  let p:any;
  const calls:any[]=[], panes:any[]=[];
  const workspaces=(values.spaces as Function)();
  const globals={...values, v_flex:element, props:()=>p, keys:()=>[], spaces:()=>workspaces, panes:()=>panes,
    openOverlay:(spec:any)=>p=spec.props, closeOverlay:()=>calls.push("closed"), cn:(req:any)=>calls.push(req)};
  const {Tabs,Menu}=new Function(...Object.keys(globals),[await moveScript("tabs/main"),await moveScript("menu/move"),
    await moveScript("menu/main"),"return {Tabs,Menu};"].join("\n"))(...Object.values(globals));
  const tabs=new Tabs();
  tabs.init();
  const open=()=>{
    tabs.render().findById("tab-t1").calls.on_mouse_down[1]({},moveCx);
    expect(p).toEqual({tab:"tab",target:{id:"t1",space:"s1"}});
    const menu=new Menu();
    menu.init({},moveCx);
    return menu.render();
  };
  const list=open();
  moveButton(list.findById("mi-2"),"Move to workspace…")();
  moveButton(list.findById("mi-3"),"Move to new workspace…")();
  moveButton(open().findById("mi-3"),"Move to new workspace…")("space");
  expect(calls).toEqual([{op:"workspace_move_open",kind:"tab"},{op:"workspace_move_open",kind:"new-space"}]);
  workspaces[0].machine="remote";
  expect(open().findById("mi-3").calls.tooltip).toEqual(["Close"]);
  panes.push({tab:"t1",mod:"herdr-team"});
  expect(open().findById("mi-2").calls.tooltip).toEqual(["Close"]);
});

test("pane moves distinguish zoomed splits from single panes, team seats and stale preview targets",async()=>{
  let target:any={pane:"p",terminal:"t"};
  const calls:any[]=[], panes:any[]=[{pane:"p",terminal:"t",tab:"b",movable:false,zoomed:true},{pane:"q",tab:"b"}];
  const globals={...values,v_flex:element,props:()=>({tab:"pane",target}),keys:()=>[],panes:()=>panes,
    terminals:()=>[{address:"t",parent:"parent"},{address:"parent"}],closeOverlay:()=>calls.push("closed"),cn:(req:any)=>calls.push(req)};
  const Menu=new Function(...Object.keys(globals),[await moveScript("menu/move"),await moveScript("menu/main"),"return Menu;"].join("\n"))(...Object.values(globals));
  const open=()=>{const m=new Menu();m.init({},moveCx);return m;};
  const m=open(), list=m.render();
  expect(list.findById("mi-8").calls.tooltip).toEqual(["Close pane"]);
  moveButton(list.findById("mi-5"),"Move to new tab")("up");
  m.render().calls.on_key_down[0]({key:"enter"},moveCx);
  const stale=moveButton(open().render().findById("mi-5"),"Move to new tab");
  panes.pop();
  stale(); // the host rechecks the split, the JS action must not turn into Close
  expect(calls).toEqual([{op:"workspace_move_open",kind:"pane"},{op:"workspace_move_open",kind:"new-tab"}]);
  expect(open().moves.map((it:any)=>it[2].kind)).toEqual(["pane"]);
  for (const extra of [{teamSeat:"seat"},{pane:"outside"},{terminal:"preview"}]) {
    target={pane:"p",terminal:"t",...extra};
    expect(open().moves).toEqual([]);
  }
  target={pane:"p",terminal:"t"};
  panes.push({pane:"team-parent",tab:"b",mod:"herdr-team"});
  expect(open().moves).toEqual([]);
  panes.pop();
  target={pane:"notes",terminal:null,mod:"notes"};
  panes.push({...target,tab:"b"});
  expect(open().moves.map((it:any)=>it[2].kind)).toEqual(["pane","new-tab"]);
  target.mod="different";
  expect(open().moves).toEqual([]);
});

test("Win98 window and taskbar route move through their own active popup without closing it",async()=>{
  let p:any={pane:"p"}, bar:any;
  const calls:any[]=[], panes=[{pane:"p",terminal:"t",tab:"t1"},{pane:"q",tab:"t1"}];
  const same=(x:any)=>x;
  const globals={...values,C:{},unit:()=>same,root:(_:any,el:any)=>el,plain:same,tr:same,scale:()=>1,home:()=>"",dosPath:same,
    programIcon:element,label:element,titleBar:(_:any,opts:any)=>bar=opts,button:(...args:any[])=>Object.assign(element(),args.at(-1)),panes:()=>panes,
    props:()=>p,openOverlay:(spec:any)=>p=spec.props,closeOverlay:()=>calls.push("closed"),cn:(req:any)=>calls.push(req),setShared(){}};
  const kit=await moveScript("win98/kit");
  const body=[kit.slice(kit.indexOf("const MENU ="),kit.indexOf("const DIALOG_W =")),await moveScript("win98/move"),
    await moveScript("win98/menu"),await moveScript("win98/window"),await moveScript("win98/taskbar"),"return {PaneWindow,Taskbar,Menu};"].join("\n");
  const {PaneWindow,Taskbar,Menu}=new Function(...Object.keys(globals),body)(...Object.values(globals));
  new PaneWindow().render();
  bar.onRight();
  expect(p).toMatchObject({role:"menu",tab:"pane",target:{pane:"p",terminal:"t"}});
  const choose=(kind:string,label:string)=>{
    const m=new Menu();
    m.init({},moveCx);
    const i=p.items.findIndex((it:any)=>it.moveKind===kind);
    moveButton(m.row(same,p.items[i],i,false),label)("enter");
  };
  choose("new-tab","Move to new tab");
  new Taskbar().tabButton(same,{id:"t1"},panes,"s1").onRight();
  expect(p).toMatchObject({role:"menu",tab:"tab",target:{id:"t1",space:"s1"}});
  choose("tab","Move to workspace…");
  expect(calls).toEqual([{op:"workspace_move_open",kind:"new-tab"},{op:"workspace_move_open",kind:"tab"}]);
});

const sheetSource = await readFile(new URL("../defaults/mods/sheet-tabs/main.js", import.meta.url), "utf8");
const navigationSource = await readFile(new URL("../defaults/mods/sheet-tabs/tab-navigation.js", import.meta.url), "utf8");
const panelSource = await readFile(new URL("../defaults/mods/sheet-tabs/team-panel.js", import.meta.url), "utf8");

function sheetTabs(tabIds: string[], hidden?: string[], bindings = {}) {
  let ids = tabIds;
  const viewport = { width: 0, x: 0 };
  const scrolledTo: number[] = [];
  const picked: string[] = [];
  const overlays: string[][] = [];
  const scroll = {
    scroll_to_item: (index: number) => scrolledTo.push(index),
    offset: () => ({ x: viewport.x }),
    viewport_size: () => ({ width: viewport.width }),
  };
  const path = { move_to: () => path, line_to: () => path, close: () => path, build() {} };
  const globals = {
    ...values, v_flex: element, checking: () => false, cn: () => [],
    spaces: () => ids.length ? [{ active: true, tabs: ids.map(id => ({ id, named: true, name: id })) }] : [],
    props: () => ({ hidden }), closeOverlay() {},
    run: (_command: string, { id }: { id: string }) => picked.push(id),
    openOverlay: ({ props }: { props: { hidden: string[] } }) => overlays.push(props.hidden),
    ScrollHandle: { new: () => scroll },
    PathBuilder: { fill: () => path }, Background: { linear_gradient() {} },
    globalThis: { window: { paint_path: element } },
    SIDEBAR: { id: "sidebar" }, findNode: () => null, rememberWidth() {}, sidebarMode: () => "rail",
    ...bindings,
  };
  const script = [panelSource, navigationSource, sheetSource].join("\n").replace(/^import .*;\r?\n/gm, "").replace(/^export (default )?/gm, "");
  const SheetTabs = new Function(...Object.keys(globals), script + "\nreturn Tabs;")(...Object.values(globals));
  const view = new SheetTabs();
  const pending = new Set<() => void>();
  const cx = {
    focus_handle: () => ({ focus() {} }),
    notify() {}, stop_propagation() {},
    timer: { after(_ms: number, callback: (context: unknown) => void) {
      const fire = () => { pending.delete(fire); callback(cx); };
      pending.add(fire);
      return { cancel: () => pending.delete(fire) };
    } },
  };
  view.init(undefined, cx);
  return {
    render: (tabs = ids): Element => { ids = tabs; return view.render(cx); },
    measureOnce: () => { for (const fire of [...pending]) fire(); },
    pending, cx, viewport, scroll, scrolledTo, picked, overlays,
  };
}

function panelHarness(initial = "files", storage: Record<string, string> = { panels: '{"s1":"files","s2":"changes"}' }) {
  let selected = "shell", space = "s1", teamsEnabled = true;
  const nodes: Record<string, { active?: string; hidden?: boolean }> = {
    panel: { hidden: false }, "panel-body": { active: initial }, "herdr-team": {},
  };
  const changes: string[] = [];
  const sheet = sheetTabs([], undefined, {
    checking: () => false,
    spaces: () => [{ id: space, active: true, tabs: [{ id: selected, active: true }] }],
    findNode: (_root: unknown, id: string) => nodes[id],
    cn: ({op}:{op:string}) => op==="team_enabled" ? {enabled:teamsEnabled} :
      [{ space, tab: selected, active: selected !== "shell", page: selected === "create" ? "create" : "team" }],
    localStorage: { getItem: (key: string) => storage[key], setItem: (key: string, value: string) => { storage[key] = value; } },
    run(command: string, { child }: { child?: string }) {
      if (command === "layout.select") nodes["panel-body"].active = child;
      else nodes.panel.hidden = command === "layout.hide";
      changes.push(child ?? command);
    },
  });
  return {
    storage, nodes, changes,
    enableTeams(enabled:boolean){teamsEnabled=enabled;},
    render(id = selected, workspace = space) { selected = id; space = workspace; return sheet.render(); },
    click(root: Element, id: string) {
      (root.findById("panel-" + id)!.calls.on_click[0] as (e: unknown, cx: unknown) => void)(null, sheet.cx);
    },
  };
}

test("team panels restore open, hidden and alternate panels independently for each workspace", () => {
  const h = panelHarness();
  h.render("team-a");
  h.click(h.render(), "herdr-team");
  expect(h.nodes.panel.hidden).toBe(true);
  // Switch immediately, before a repaint acknowledges the hide.
  h.render("team-b", "s2");
  expect(h.nodes.panel.hidden).toBe(false);
  h.render("team-c", "s1");
  expect(h.nodes.panel.hidden).toBe(true);
  const restored = panelHarness("herdr-team", h.storage);
  restored.render("team-a");
  expect(restored.nodes.panel.hidden).toBe(true);
  h.click(h.render(), "herdr-team");
  h.render("team-b", "s2");
  h.click(h.render(), "changes");
  h.render("team-a", "s1");
  expect(h.nodes.panel.hidden).toBe(false);
  expect(h.nodes["panel-body"].active).toBe("herdr-team");
  h.render("team-b", "s2");
  expect(h.nodes["panel-body"].active).toBe("changes");
  expect(JSON.parse(h.storage.panels)).toEqual({ s1: "files", s2: "changes" });
});

test("team panels never replace the workspace's saved choice for ordinary tabs", () => {
  const h = panelHarness();
  expect(h.render().findById("panel-herdr-team")).toBeUndefined();
  expect(h.render("create").findById("panel-herdr-team")).toBeUndefined();
  const button = h.render("team-a").findById("panel-herdr-team")!;
  expect(button.calls.tooltip).toEqual(["Role sessions"]);
  expect(button.calls.accessibility_label).toEqual(button.calls.tooltip);
  expect(button.calls.tab_index).toEqual([0]);
  expect(button.calls.focus).toBeDefined();
  h.click(h.render(), "herdr-team");
  h.render();
  expect(h.changes).toEqual(["herdr-team", "layout.show", "layout.hide"]);
  h.render("team-b");
  h.click(h.render(), "changes");
  h.render();
  expect(h.nodes["panel-body"].active).toBe("changes");
  expect(JSON.parse(h.storage.panels)).toEqual({ s1: "files", s2: "changes" });
  h.render("shell");
  expect(h.changes.slice(-2)).toEqual(["files", "layout.show"]);
  h.click(h.render(), "changes");
  expect(JSON.parse(h.storage.panels)).toEqual({ s1: "changes", s2: "changes" });
});

test("the role panel's own hide command is remembered across ordinary tabs and reloads", () => {
  const h = panelHarness();
  h.render("team-a");
  h.render();
  h.nodes.panel.hidden = true;
  h.render();
  h.render("shell");
  expect(h.nodes["panel-body"].active).toBe("files");
  expect(h.nodes.panel.hidden).toBe(false);
  h.render("team-a");
  expect(h.nodes.panel.hidden).toBe(true);
  const restored = panelHarness("files", h.storage);
  restored.render("team-b");
  expect(restored.nodes.panel.hidden).toBe(true);
  restored.render("team-a", "s2");
  expect(restored.nodes.panel.hidden).toBe(false);
  expect(restored.nodes["panel-body"].active).toBe("herdr-team");
});

test("a restored role panel yields to the workspace and layouts without a role panel stay unchanged", () => {
  const h = panelHarness("herdr-team");
  h.render();
  expect(h.changes).toEqual(["files", "layout.show"]);
  delete h.nodes["herdr-team"];
  expect(h.render("team-a").findById("panel-herdr-team")).toBeUndefined();
  expect(h.changes).toEqual(["files", "layout.show"]);
});

test("closing and moving tabs keeps overflow counts and popup targets tied to each tab", () => {
  const sheet = sheetTabs(["a", "b", "c", "d"]);
  const size = (root: Element, id: string, width: number) => {
    const handler = root.findById(id)!.calls.on_size_change[0] as (size: { width: number }, cx: unknown) => void;
    handler({ width }, sheet.cx);
  };
  const clickMore = (root: Element, side: string, count: number) => {
    const button = root.findById(`more-${side}`)!;
    expect(button.calls.accessibility_label).toEqual([`${count} more tabs`]);
    (button.calls.on_click[0] as () => void)();
  };
  const root = sheet.render();
  for (const [id, width] of [["a", 90], ["b", 70], ["c", 25], ["d", 35]] as const) size(root, `tab-slot-${id}`, width);
  Object.assign(sheet.viewport, { x: 120, width: 100 });
  sheet.measureOnce();
  clickMore(sheet.render(), "left", 2);
  expect(sheet.overlays.at(-1)).toEqual(["b", "a"]);

  sheet.render(["b", "c", "d"]);
  sheet.viewport.x = 30;
  sheet.measureOnce();
  const closed = sheet.render();
  expect(closed.findById("more-right")).toBeUndefined();
  clickMore(closed, "left", 1);
  expect(sheet.overlays.at(-1)).toEqual(["b"]);

  sheet.render(["b", "d", "c"]);
  sheet.viewport.x = 0;
  sheet.measureOnce();
  const moved = sheet.render();
  expect(moved.findById("more-left")).toBeUndefined();
  clickMore(moved, "right", 2);
  expect(sheet.overlays.at(-1)).toEqual(["d", "c"]);
});

test("an empty or collapsed strip leaves no retry timer and measures again when laid out", () => {
  const sheet = sheetTabs([]);
  const resize = (root: Element, width: number) => {
    const handler = root.findById("tab-scroll")!.calls.on_size_change[0] as (size: { width: number }, cx: unknown) => void;
    handler({ width }, sheet.cx);
  };
  resize(sheet.render(), 0);
  expect(sheet.pending.size).toBe(0);

  const collapsed = sheet.render(["a"]);
  expect(sheet.pending.size).toBe(1);
  sheet.measureOnce();
  expect(sheet.pending.size).toBe(0);

  const tabResized = collapsed.findById("tab-slot-a")!.calls.on_size_change[0] as (size: { width: number }, cx: unknown) => void;
  tabResized({ width: 100 }, sheet.cx);
  sheet.viewport.width = 50;
  resize(collapsed, 50);
  sheet.measureOnce();
  expect(sheet.render().findById("more-right")).toBeDefined();

  resize(sheet.render(), 30);
  expect(sheet.pending.size).toBe(1);
  sheet.render([]);
  expect(sheet.pending.size).toBe(0);
});

test("a long overflow menu scrolls to the keyboard selection in both directions", () => {
  const ids = Array.from({ length: 12 }, (_, i) => `tab-${i}`);
  const sheet = sheetTabs(ids, ids);
  const root = sheet.render();
  expect(root.calls.track_scroll).toEqual([sheet.scroll]);
  const press = root.calls.on_key_down[0] as (event: { key: string }, cx: unknown) => void;
  for (const key of ["up", "down", "down", "up", "up", "enter"]) press({ key }, sheet.cx);
  expect(sheet.scrolledTo).toEqual([11, 0, 1, 0, 11]);
  expect(sheet.picked).toEqual(["tab-11"]);
});

test("disabled teams restore ordinary panels even if the prior team view is still in the host snapshot",()=>{
  const h=panelHarness();
  expect(h.render("team-a").findById("panel-herdr-team")).toBeDefined();
  h.enableTeams(false);
  expect(h.render().findById("panel-herdr-team")).toBeUndefined();
  expect(h.nodes["panel-body"].active).toBe("files");
  h.enableTeams(true);
  expect(h.render().findById("panel-herdr-team")).toBeDefined();
});
