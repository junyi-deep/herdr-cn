import { test, expect, spyOn } from "bun:test";
import { readFile } from "node:fs/promises";
import { mkdtempSync, mkdirSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
async function modSource(file: string) {
  const text = await readFile(new URL("../defaults/mods/"+file, import.meta.url), "utf8");
  return text.replace(/^import .*;\r?\n/gm, "").replace(/^export (?:default )?/gm, "");
}
const source = await modSource("spaces/main.js");

type Space = { id: string; name: string; folder: string; machine?: string | null; active?: boolean };
function harness(replies: unknown[] = [], storage = new Map<string, string>(), snapshot: Space[] = [], execGit?: (...args: any[]) => Promise<unknown>, watch?: (repo: string) => Promise<string[]>) {
  const calls: string[][] = [];
  const tasks: Promise<unknown>[] = [];
  const availability = [{ name: null as string | null, layout: "ready" }];
  const moves: { id: string; index: number }[] = [];
  const handlers: Record<string, (...args: any[]) => void> = {};
  const env = { layout: null as unknown };
  // The list's scroll position: the requests the view makes are what the sidebar would scroll by.
  const ScrollHandle = { new: () => ({ calls: [] as number[], scroll_to_item(index: number) { this.calls.push(index); } }) };
  const theme = () => new Proxy({}, { get: () => "#000000" });
  const tracked: unknown[] = [];
  const labels: string[] = [];
  const element: any = new Proxy({}, { get: (_, method) => (...args: any[]) => {
    if (String(method).startsWith("on_")) handlers[String(method)] = args.at(-1);
    if (method === "track_scroll") tracked.push(args[0]);
    if (method === "when" && args[0]) args[1](element);
    if (method === "child" && typeof args[0] === "string") labels.push(args[0]);
    return element;
  } });
  const Spaces = new Function("View", "hc", "localStorage", "spaces", "panes", "run", "v_flex", "h_flex", "div", "svg", "shared", "machines", "exec", "window", "watchFolder", "ScrollHandle", "theme", "layout", "setShared", `${source}; return Spaces;`)(
    class {},
    async (args: string[]) => {
      calls.push(args);
      const reply = replies.shift();
      if (reply instanceof Error) throw reply;
      return reply ?? { code: 0, stdout: "{}", stderr: "" };
    },
    { setItem(key: string, value: string) { storage.set(key, value); }, getItem(key: string) { return storage.get(key) ?? null; } },
    () => snapshot, () => [],
    (name: string, args: { id: string; index: number }) => {
      expect(name).toBe("space.move");
      moves.push(args);
    },
    ...Array(4).fill(() => element), () => null, () => availability, execGit, () => ({ active: true }), watch,
    ScrollHandle, theme, () => env.layout, () => {},
  );
  const view = new Spaces();
  view.reconnecting = {};
  view.folded = new Set(["cloud"]);
  view.refreshMachines = () => {};
  const cx = { timer: { every() {} }, notify() {}, spawn(fn: (cx: unknown) => Promise<unknown>) { tasks.push(fn(cx)); } };
  return { view, calls, tasks, cx, storage, moves, handlers, snapshot, availability, env, tracked, labels };
}

test("git grouping reads refs for normal, detached, unborn and bare worktrees", async () => {
  // Git answers with real paths, and the temp folder is behind a link on macOS (/var -> /private/var).
  const root = realpathSync(mkdtempSync(join(tmpdir(), "herdr-spaces-")));
  const git = (cwd: string, ...args: string[]) => {
    const result = Bun.spawnSync(["git", ...args], { cwd, env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1", GIT_AUTHOR_NAME: "Test", GIT_AUTHOR_EMAIL: "test@example.com", GIT_COMMITTER_NAME: "Test", GIT_COMMITTER_EMAIL: "test@example.com" } });
    if (result.exitCode) throw new Error(result.stderr.toString());
    return result.stdout.toString().trim();
  };
  const execGit = async (_command: string, args: string[], { cwd }: { cwd: string }) => {
    const result = Bun.spawnSync(["git", ...args], { cwd });
    return { code: result.exitCode, stdout: result.stdout.toString(), stderr: result.stderr.toString() };
  };
  const h = harness([], new Map(), [], execGit);
  Object.assign(h.view, { git: {}, checked: {}, unsure: new Set() });
  h.view.watch = () => {};
  const check = async (folder: string) => {
    const key = JSON.stringify([null, folder]);
    await h.view.check(key, h.cx);
    return h.view.git[key];
  };
  try {
    const repo = join(root, "repo");
    mkdirSync(repo);
    git(repo, "init", "-b", "main");
    expect(await check(repo)).toMatchObject({ branch: "main", ahead: 0, behind: 0, linked: false });
    git(repo, "commit", "--allow-empty", "-m", "base");
    git(repo, "branch", "upstream");
    git(repo, "branch", "--set-upstream-to=upstream");
    git(repo, "commit", "--allow-empty", "-m", "ahead");
    git(repo, "checkout", "upstream");
    git(repo, "commit", "--allow-empty", "-m", "behind");
    git(repo, "checkout", "main");
    git(repo, "tag", "main");
    expect(await check(repo)).toMatchObject({ name: "repo", branch: "main", ahead: 1, behind: 1, linked: false });
    const tree = join(root, "tree");
    git(repo, "worktree", "add", "-b", "topic", tree);
    const repoKey = (path: string) => JSON.stringify([null, process.platform === "win32" ? path.replaceAll("\\", "/") : path]);
    expect(await check(tree)).toMatchObject({ branch: "topic", ahead: 0, behind: 0, linked: true, repo: repoKey(join(repo, ".git")) });
    git(tree, "checkout", "--detach");
    expect(await check(tree)).toMatchObject({ branch: "(detached)", ahead: 0, behind: 0 });
    expect(await check(root)).toBeNull();
    expect(h.view.unsure.has(JSON.stringify([null, root]))).toBe(false);
    const bare = join(root, "bare.git"), bareTree = join(root, "bare-tree");
    git(root, "clone", "--bare", repo, bare);
    expect(await check(bare)).toBeNull();
    git(bare, "worktree", "add", "-b", "bare-topic", bareTree);
    expect(await check(bareTree)).toMatchObject({ name: "bare", branch: "bare-topic", linked: true, repo: repoKey(bare) });
    // A bare repo hidden beside its worktrees (<project>/.bare) is named after its project.
    const project = join(root, "project"), hidden = join(project, ".bare"), projectTree = join(project, "topic");
    git(root, "clone", "--bare", repo, hidden);
    git(hidden, "worktree", "add", "-b", "project-topic", projectTree);
    expect(await check(projectTree)).toMatchObject({ name: "project", branch: "project-topic", linked: true, repo: repoKey(hidden) });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}, 30000);

test.each(["--show-toplevel", "--git-common-dir"])("a failed %s keeps worktrees nested until git can answer again", async (failedRead) => {
  let failure: string | null = null;
  const snapshot = [{ id: "main", name: "main", folder: "/repo" }, { id: "tree", name: "tree", folder: "/tree" }];
  const h = harness([], new Map(), snapshot, async (_command: string, args: string[], { cwd }: { cwd: string }) => {
    if (cwd === "/repo" && args.includes(failedRead) && failure) return { code: 128, stdout: "", stderr: failure };
    const stdout = args.includes("--show-toplevel") ? cwd + "\n"
      : args.includes("--git-common-dir") ? "/repo/.git\n"
      : args[0] === "symbolic-ref" ? "refs/heads/main\n" : "0 0\n";
    return { code: 0, stdout, stderr: "" };
  });
  h.view.init({}, h.cx);
  h.view.watch = () => {};
  const main = JSON.stringify([null, "/repo"]);
  const tree = JSON.stringify([null, "/tree"]);
  await h.view.check(main, h.cx);
  await h.view.check(tree, h.cx);
  const nesting = () => h.view.ordered().map((r: any) => [r.w.id, r.tree]);
  expect(nesting()).toEqual([["main", null], ["tree", "└─"]]);
  const cached = h.view.git[main];

  failure = "fatal: unable to create thread: Too many open files";
  await h.view.check(main, h.cx);
  expect(nesting()).toEqual([["main", null], ["tree", "└─"]]);
  expect(h.view.git[main]).toBe(cached);
  expect(h.view.unsure.has(main)).toBe(true);
  expect(h.view.due(Date.now() + 60001, snapshot, []).has(main)).toBe(true);

  failure = null;
  await h.view.check(main, h.cx);
  expect(h.view.unsure.has(main)).toBe(false);
  expect(nesting()).toEqual([["main", null], ["tree", "└─"]]);

  failure = "fatal: not a git repository (or any of the parent directories): .git";
  await h.view.check(main, h.cx);
  expect(h.view.git[main]).toBeNull();
  expect(h.view.unsure.has(main)).toBe(false);
  expect(nesting()).toEqual([["main", null], ["tree", null]]);
});

test("closing spaces forgets old git state but keeps a shown worktree", () => {
  const h = harness();
  Object.assign(h.view, { git: {}, checked: {}, unsure: new Set(), watching: new Map(), at: {}, busy: {}, ready: {} });
  const key = (folder: string) => JSON.stringify([null, folder]);
  for (let i = 0; i < 75; i++) {
    const folder = "/repo-" + i, repo = folder + "/.git";
    h.view.git[key(folder)] = { repo: key(repo) };
    h.view.checked[key(folder)] = 1;
    h.view.unsure.add(key(folder));
    h.view.due(100, [{ id: "current", folder }], []);
    expect(Object.keys(h.view.git)).toEqual([key(folder)]);
    expect([...h.view.unsure]).toEqual([key(folder)]);
    expect(Object.keys(h.view.checked)).toEqual([key(folder)]);
  }
  const repo = "/repo-74/.git";
  h.view.git[key("/worktree")] = { repo: key(repo) };
  h.view.due(100, [{ id: "tree", folder: "/worktree" }], []);
  h.view.due(100, [], []);
  expect(h.view.git).toEqual({});
  expect(h.view.checked).toEqual({});
  expect(h.view.unsure.size).toBe(0);
  expect(h.view.watching.size).toBe(0);
});

test("closing 75 quiet repos cancels each watch, preserving a shown worktree and reopened watch", async () => {
  const pending = new Set<Promise<string[]>>();
  let cancelled = 0;
  const h = harness([], new Map(), [], undefined, () => {
    let settle!: (paths: string[]) => void;
    const promise = Object.assign(new Promise<string[]>(resolve => { settle = resolve; }), {
      cancel() { if (pending.delete(promise)) { cancelled++; settle([]); } },
    });
    pending.add(promise);
    return promise;
  });
  Object.assign(h.view, { git: {}, watching: new Map(), checked: {}, unsure: new Set(), at: {}, busy: {}, ready: {} });
  let refreshes = 0;
  h.view.refreshGit = () => refreshes++;
  const key = (folder: string) => JSON.stringify([null, folder]);
  for (let i = 0; i < 75; i++) {
    const repo = "/repo-" + i + "/.git", folder = "/repo-" + i;
    h.view.git[key(folder)] = { repo: key(repo) };
    h.view.git[key("/worktree")] = { repo: key(repo) };
    h.view.watch(repo, h.cx);
    h.view.watch(repo, h.cx);
    expect(pending.size).toBe(1);
    h.view.due(100, [{ id: "tree", folder: "/worktree" }], []);
    expect(pending.size).toBe(1);
    h.view.due(100, [], []);
    expect(pending.size).toBe(0);
  }
  // Reopen before the old cancelled continuation runs.
  const repo = "/repo-74/.git";
  h.view.git[key("/repo-74")] = { repo: key(repo) };
  h.view.watch(repo, h.cx);
  await Promise.resolve();
  expect(h.view.watching.has(repo)).toBe(true);
  expect(pending.size).toBe(1);
  h.view.due(100, [], []);
  await Promise.all(h.tasks);
  expect(cancelled).toBe(76);
  expect(refreshes).toBe(0);
  expect(h.view.watching.size).toBe(0);
});

const machine = { name: "cloud", id: "old", target: "user@host", session: null, via: false };

test("Connect removes then pairs the same SSH machine, ignoring repeat clicks", async () => {
  const { view, calls, tasks, cx } = harness();
  view.reconnect(machine, cx);
  view.reconnect(machine, cx);
  await Promise.all(tasks);
  expect(calls).toEqual([
    ["machine", "rm", "cloud", "--json"],
    ["machine", "add", "user@host", "--name", "cloud", "--json"],
  ]);
  expect(view.reconnecting).toEqual({});
  expect(view.folded.has("cloud")).toBe(false);
});

test("Connect preserves a via command and nondefault core session", async () => {
  const { view, calls, tasks, cx } = harness();
  view.reconnect({ ...machine, via: true, target: "ssh -p 2222 host", session: "work" }, cx);
  await Promise.all(tasks);
  expect(calls[1]).toEqual([
    "machine", "add", "--via", "ssh -p 2222 host", "--name", "cloud", "--session", "work", "--json",
  ]);
});

test("a failed removal never adds, and a failed add remains retryable without another removal", async () => {
  const failure = { code: 1, stdout: "", stderr: '{"error":{"message":"no connection"}}' };
  const removed = harness([failure]);
  removed.view.reconnect(machine, removed.cx);
  await Promise.all(removed.tasks);
  expect(removed.calls).toHaveLength(1);
  expect(removed.view.reconnecting.cloud.error).toBe("no connection");
  expect(removed.view.reconnecting.cloud.removed).toBe(false);

  const added = harness([{ code: 0 }, failure]);
  added.view.reconnect(machine, added.cx);
  await Promise.all(added.tasks);
  expect(added.view.reconnecting.cloud.machine).toEqual(machine);
  expect(added.view.reconnecting.cloud.busy).toBe(false);
  added.view.reconnect(machine, added.cx);
  await Promise.all(added.tasks);
  expect(added.calls.map(c => c[1])).toEqual(["rm", "add", "add"]);
  expect(added.view.reconnecting).toEqual({});
});

test("temporary reconnects remain temporary", async () => {
  const { view, calls, tasks, cx } = harness();
  view.reconnect({ ...machine, temporary: true }, cx);
  await Promise.all(tasks);
  expect(calls[1]).toContain("--temp");
});

test("failed pairing survives a sidebar restart and retries without removal", async () => {
  const failed = harness([{ code: 0 }, { code: 1, stderr: "core too old" }]);
  failed.view.reconnect(machine, failed.cx);
  await Promise.all(failed.tasks);
  const restarted = harness([], failed.storage);
  restarted.view.init({}, restarted.cx);
  expect(restarted.view.reconnecting.cloud.machine).toEqual(machine);
  expect(restarted.view.reconnecting.cloud.error).toBe("core too old");
  expect(restarted.view.reconnecting.cloud.busy).toBe(false);
  restarted.view.reconnect(machine, restarted.cx);
  await Promise.all(restarted.tasks);
  expect(restarted.calls.map(c => c[1])).toEqual(["add"]);
  const completed = harness([], failed.storage);
  completed.view.init({}, completed.cx);
  expect(completed.view.reconnecting).toEqual({});
});

test("unexpected transport failures clear the busy state", async () => {
  const { view, tasks, cx } = harness([new Error("offline")]);
  view.reconnect(machine, cx);
  await Promise.all(tasks);
  expect(view.reconnecting.cloud.busy).toBe(false);
  expect(view.reconnecting.cloud.error).toBe("offline");
});

function orderedHarness(ids: string[]) {
  const h = harness([], new Map(), ids.map(id => ({ id, name: id, folder: "/" + id })));
  h.view.git = {};
  h.view.shown = new Set(ids);
  h.view.born = {};
  h.view.pressed = null;
  h.view.over = null;
  const git = (id: string, repo: string, linked: boolean) => {
    const s = h.snapshot.find(s => s.id === id)!;
    h.view.git[JSON.stringify([s.machine ?? null, s.folder])] = { repo, linked };
  };
  const flush = () => {
    for (const { id, index } of h.moves.splice(0)) {
      const from = h.snapshot.findIndex(s => s.id === id);
      h.snapshot.splice(index - 1, 0, h.snapshot.splice(from, 1)[0]);
    }
  };
  const rows = () => h.view.ordered();
  const order = () => h.snapshot.map(s => s.id);
  return { ...h, git, flush, rows, order };
}

test("the sidebar reconciles a full batch once, then the core echo is a no-op", () => {
  const h = orderedHarness(["other", "a", "main", "tail", "b"]);
  h.git("main", "repo", false);
  h.git("a", "repo", true);
  h.git("b", "repo", true);
  expect(h.rows().map((r: any) => r.w.id)).toEqual(["other", "main", "a", "b", "tail"]);
  expect(h.moves).toEqual([{ id: "main", index: 2 }, { id: "b", index: 4 }]);
  h.rows();
  expect(h.moves).toHaveLength(2);
  h.flush();
  h.rows();
  expect(h.moves).toEqual([]);
  expect(h.order()).toEqual(["other", "main", "a", "b", "tail"]);
});

test("unshown spaces are preserved and orphan worktrees stay in model order", () => {
  const h = orderedHarness(["new", "orphan", "a", "main"]);
  h.view.shown.delete("new");
  h.view.born.new = Date.now();
  h.git("orphan", "elsewhere", true);
  h.git("main", "repo", false);
  h.git("a", "repo", true);
  expect(h.rows().map((r: any) => r.w.id)).toEqual(["orphan", "main", "a"]);
  h.flush();
  expect(h.order()).toEqual(["new", "orphan", "main", "a"]);
});

test("machines and duplicate main-checkout spaces keep their own order", () => {
  const h = orderedHarness(["a", "main", "main2", "remote-a", "remote-main"]);
  for (const s of h.snapshot) if (s.id.startsWith("remote-")) s.machine = "cloud";
  h.git("main", "local-repo", false);
  h.git("main2", "local-repo", false);
  h.git("a", "local-repo", true);
  h.git("remote-main", "remote-repo", false);
  h.git("remote-a", "remote-repo", true);
  h.rows();
  h.flush();
  expect(h.order()).toEqual(["main", "a", "main2", "remote-main", "remote-a"]);
  expect(h.rows().filter((r: any) => r.tree).map((r: any) => r.w.id)).toEqual(["a", "remote-a"]);
  expect(h.moves).toEqual([]);
});

test("dragging a main checkout moves the right id and its children follow", () => {
  const h = orderedHarness(["other", "topic", "main", "last"]);
  h.git("main", "repo", false);
  h.git("topic", "repo", true);
  const first = h.rows();
  h.flush();
  // The row was built before reconciliation: neither its old index nor the
  // dragged row's old index may be used to resolve the drop.
  h.view.pressed = "main";
  h.view.over = "last";
  h.view.row(first.find((r: any) => r.w.id === "last"), {});
  h.handlers.on_mouse_up({}, h.cx);
  expect(h.moves).toEqual([{ id: "main", index: 4 }]);
  h.flush();
  h.rows();
  h.flush();
  expect(h.order()).toEqual(["other", "last", "main", "topic"]);
  h.rows();
  expect(h.moves).toEqual([]);
});

test("a machine becoming ready retries a previously rejected batch", () => {
  const h = orderedHarness(["topic", "main"]);
  h.git("main", "repo", false);
  h.git("topic", "repo", true);
  h.availability[0].layout = "unavailable";
  h.rows();
  h.moves.splice(0); // The unavailable machine rejected the moves.
  h.rows();
  expect(h.moves).toEqual([]);
  h.availability[0].layout = "ready";
  h.rows();
  expect(h.moves).toEqual([{ id: "main", index: 1 }]);
  h.flush();
  h.rows();
  expect(h.moves).toEqual([]);
});

test("a lost write retries after settling even without an intermediate ordered render", () => {
  const now = spyOn(Date, "now").mockReturnValue(10000);
  try {
    const h = orderedHarness(["topic", "main"]);
    h.git("main", "repo", false);
    h.git("topic", "repo", true);
    h.rows();
    h.flush();
    // A mirror conflict restores the original same-ID order before rendering.
    h.snapshot.reverse();
    now.mockReturnValue(10999);
    h.rows();
    expect(h.moves).toEqual([]);
    now.mockReturnValue(11000);
    let notified = false;
    h.view.due = () => new Set();
    h.view.checkNew({ notify() { notified = true; } });
    expect(notified).toBe(true);
    h.rows();
    expect(h.moves).toEqual([{ id: "main", index: 1 }]);
    h.rows();
    expect(h.moves).toHaveLength(1);
    h.flush();
    h.rows();
    now.mockReturnValue(12000);
    h.rows();
    expect(h.moves).toEqual([]);
    expect(h.view.ordering).toBeNull();
  } finally {
    now.mockRestore();
  }
});

test("settled retries wait for the affected machine to be ready", () => {
  const now = spyOn(Date, "now").mockReturnValue(10000);
  try {
    const h = orderedHarness(["topic", "main"]);
    h.git("main", "repo", false);
    h.git("topic", "repo", true);
    h.availability[0].layout = "unavailable";
    h.rows();
    h.moves.splice(0);
    now.mockReturnValue(12000);
    expect(h.view.orderingDue(Date.now())).toBe(false);
    h.rows();
    expect(h.moves).toEqual([]);
    h.availability[0].layout = "ready";
    h.rows();
    expect(h.moves).toEqual([{ id: "main", index: 1 }]);
  } finally {
    now.mockRestore();
  }
});

test("no reconciliation without a rendered sidebar", () => {
  const h = orderedHarness(["topic", "main"]);
  h.git("main", "repo", false);
  h.git("topic", "repo", true);
  expect(h.moves).toEqual([]);
  h.rows();
  h.flush();
  expect(h.order()).toEqual(["main", "topic"]);
});

test("git checks run a few spaces at a time, not every space at once", async () => {
  let running = 0, most = 0;
  const execGit = async () => {
    running++;
    most = Math.max(most, running);
    await new Promise((resolve) => setTimeout(resolve, 1));
    running--;
    return { code: 0, stdout: "/repo\n", stderr: "" };
  };
  const h = harness([], new Map(), [], execGit);
  Object.assign(h.view, { git: {}, checked: {}, unsure: new Set(), pending: new Set(), watching: new Map() });
  h.view.watch = () => {};
  const keys = Array.from({ length: 40 }, (_, i) => JSON.stringify([null, `/repo/${i}`]));
  h.view.refreshGit(keys, h.cx);
  await Promise.all(h.tasks);
  expect(Object.values(h.view.git).filter(Boolean)).toHaveLength(40);
  expect(most).toBeLessThanOrEqual(12);
});

// The list scrolls by its direct children, so the active space's place counts machine headers too.
function scrollHarness(spaces: Space[]) {
  const h = harness([], new Map(), spaces);
  Object.assign(h.view, { git: {}, checked: {}, unsure: new Set(), pending: new Set(), watching: new Map(), folded: new Set(), machines: [] });
  h.view.shown = new Set(spaces.map(s => s.id));
  h.view.born = {};
  return h;
}
const withHandle = (h: ReturnType<typeof harness>) => { h.view.scroll = { calls: [] as number[], scroll_to_item(i: number) { this.calls.push(i); } }; return h; };
const spaceList = (ids: string[], active: string, remote: string[] = []): Space[] =>
  ids.map(id => ({ id, name: id, folder: "/" + id, active: id === active, ...(remote.includes(id) ? { machine: "cloud" } : {}) }));

test("the active space is brought into view once, and left alone while it stays put", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "b", "c", "d"], "c")));
  h.view.render();
  expect(h.view.scroll.calls).toEqual([2]);
  expect(h.tracked).toEqual([h.view.scroll]); // the list is the area that handle scrolls
  h.view.render();
  h.view.render();
  expect(h.view.scroll.calls).toEqual([2]);
  h.snapshot.forEach(s => { s.active = s.id === "a"; });
  h.view.render();
  expect(h.view.scroll.calls).toEqual([2, 0]);
});

test("the active space's place counts a remote machine's header and rows", () => {
  const ids = ["a", "b", "r1", "r2"];
  const h = withHandle(scrollHarness(spaceList(ids, "r2", ["r1", "r2"])));
  h.view.render();
  // children: this computer's header, a, b, cloud's header, r1, r2
  expect(h.view.scroll.calls).toEqual([5]);
});

test("a folded machine's active space has no row to reveal", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "r1"], "r1", ["r1"])));
  h.view.folded = new Set(["cloud"]);
  h.view.render();
  expect(h.view.scroll.calls).toEqual([]);
});

test("the narrow rail reveals the same child", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "b", "c"], "c")));
  h.env.layout = { id: "sidebar", size: { px: 100 } };
  h.view.render();
  expect(h.view.scroll.calls).toEqual([2]);
});

test("the list reveals the active space again when its own size changes, and only then", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "b", "c", "d"], "d")));
  let notified = 0;
  h.cx.notify = () => { notified++; };
  h.view.render();
  expect(h.view.scroll.calls).toEqual([3]);
  h.handlers.on_size_change({ width: 200, height: 60 }, h.cx);
  expect(h.view.scroll.calls).toEqual([3, 3]);
  expect(notified).toBe(1);
  h.view.render();
  expect(h.view.scroll.calls).toEqual([3, 3]);
});

test("a size change with no active row drawn asks for nothing", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "r1"], "r1", ["r1"])));
  h.view.folded = new Set(["cloud"]);
  h.view.render();
  h.handlers.on_size_change({ width: 200, height: 60 }, h.cx);
  expect(h.view.scroll.calls).toEqual([]);
});

test("the list reveals the active space again when a machine header shifts its place", () => {
  const h = withHandle(scrollHarness(spaceList(["a", "b", "c", "d"], "b")));
  h.view.render();
  expect(h.view.scroll.calls).toEqual([1]);
  // A machine joins: its header and rows come after this computer's, and now this computer gets a header too,
  // so the same active space sits one child further down.
  h.snapshot.push({ id: "r1", name: "r1", folder: "/r1", machine: "cloud", active: false });
  h.view.shown.add("r1");
  h.view.render();
  expect(h.view.scroll.calls).toEqual([1, 2]);
  h.view.render();
  expect(h.view.scroll.calls).toEqual([1, 2]);
});

test("space avatars keep complete emoji sequences", () => {
  const spaceAvatar = new Function("View", `${source}; return spaceAvatar;`)(class {});
  const england = "🏴\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
  const cases = [
    ["🐼 notes", "🐼"],
    ["⚙️ops", "⚙️"],
    ["🧑🏻‍🦳Old", "🧑🏻‍🦳"],
    ["🧑🏻‍🦳", "🧑🏻‍🦳"],
    ["✌🏻 peace", "✌🏻"],
    ["☝🏻 up", "☝🏻"],
    ["⛹🏻‍♀️ play", "⛹🏻‍♀️"],
    ["🖥️ server", "🖥️"],
    ["🖥 desk", "🖥"],
    ["🇦🇹 trip", "🇦🇹"],
    [`${england} trip`, england],
    ["🏳️‍🌈 Pride", "🏳️‍🌈"],
    ["1️⃣ eins", "1️⃣"],
    ["© Corp", "©"],
    ["⚙ops", "⚙"],
    ["☕︎ cafe", "☕"],
    ["plain", "P"],
    ["", "?"],
  ];
  for (const [name, avatar] of cases) expect(spaceAvatar(name)).toBe(avatar);
});

test("space rows keep the full label and omit matching git details after an emoji", () => {
  const h = harness();
  const t = new Proxy({}, { get: () => "#000000" });
  const g = { name: "herdr-app", branch: "topic", ahead: 2, behind: 0 };
  const rowLabels = (name: string, tree: string | null = null) => {
    h.labels.length = 0;
    h.view.row({ w: { id: "s1", name }, i: 0, g, tree }, t);
    return h.labels;
  };
  expect(rowLabels("🐼 Herdr-App")).toEqual(["🐼", "🐼 Herdr-App", "topic", "↑2"]);
  expect(rowLabels("✌🏻 topic")).toEqual(["✌🏻", "✌🏻 topic", "herdr-app", "↑2"]);
  expect(rowLabels("🐼 topic", "└─")).toEqual(["🐼 topic", "↑2"]);
});

// The workspace sidebar uses its own SpaceList, separate from mods/spaces.
const sheetSource = (await Promise.all(["portraits","workspace-folders","folder-menu","teams","delete-team","rename-team",
  "category-delete","categories","team-actions","workspace-tree","team-agents","spaces","agents","menus","sidebar-controls","main"].map(
  name => modSource("sheet-side/"+name+".js")))).join("\n");
const zh = JSON.parse(await readFile(new URL("../defaults/zh-CN.json", import.meta.url), "utf8"));
const tr = (text:string) => zh[text] ?? text;

function sheetRows(letters = false, sharedData = new Map<string,any>(), saved = new Map<string,string>()) {
  const element = (path?: string) => {
    const node: any = { path, childrenList: [] };
    const el: any = new Proxy(node, { get(target, key: string) {
      if (key in target) return target[key];
      return (...args: any[]) => {
        if (key === "when") { if (args[0]) args[1](el); }
        else if (key === "child") node.childrenList.push(args[0]);
        else if (key === "children") node.childrenList.push(...args[0]);
        else node[key === "on_mouse_down" ? key + "_" + args[0] : key] = args.at(-1);
        return el;
      };
    } });
    return el;
  };
  const calls: unknown[] = [], overlays: unknown[] = [];
  const spaces: any[] = [{ id:"s1", name:"Project", tabs:[] }, { id:"s2", name:"Second", tabs:[] }];
  const tabs = { teams:new Map<string,any[]>(), folders:{} as Record<string,string[]>, views:[] as any[], panes:[] as any[], revision:1, seenRevision:0, reads:[] as any[] };
  const state = {native:[] as any[], terminals:[] as any[], orders:[] as string[][], grouped:false,renames:[] as any[],closed:[] as string[],height:800,zoom:1,teamsEnabled:true};
  let checking = true;
  let options: any;
  const { SpaceList, AgentList, SheetSide } = new Function(
    "v_flex", "h_flex", "div", "svg", "layoutOptions", "spaces", "checking", "localStorage", "run", "cn", "openOverlay",
    "image", "panes", "agents", "terminals", "focused", "shared", "setAgentOrder", "View",
    "props","closeOverlay","keys","window","InputState","Input","updates","setShared","machines","Popup","notify",
    "ScrollHandle","settings","globalThis",
    sheetSource + "; return { SpaceList, AgentList, SheetSide };")(
    element, element, element, element, () => ({space_marks:letters ? "letter" : "color"}), () => spaces, () => checking,
    { getItem:(k:string) => saved.get(k), setItem:(k:string,v:string) => saved.set(k,v) },
    (op:string, args:any) => calls.push({op,...args}),
    (req:any) => {
      if (req.op === "team_enabled") return {enabled:state.teamsEnabled};
      if (req.op === "revision") return req.roles ? tabs.revision+tabs.seenRevision : tabs.revision;
      if (req.op === "workspace_folders") return tabs.folders;
      if (req.op === "workspace_folder_pick") return calls.push(req);
      if (req.op === "workspace_move_open") return calls.push(req);
      if (req.op === "category_review") return calls.push(req);
      if (req.op === "category_commit") return calls.push(req);
      if (req.op === "team_delete") {
        calls.push(req);
        return {id:req.id};
      }
      if (req.op === "teams") {
        tabs.reads.push(req);
        return {teams:tabs.teams.get(req.space)};
      }
      if (req.op === "team_views") return tabs.views;
      if (req.op === "team_rename") {
        state.renames.push(req);
        const team=tabs.teams.get(req.space)?.find(t=>t.id===req.id);
        if (!team || team.name!==req.expected_name || team.project!==req.project) throw Error("stale team");
        team.name=req.name;
        return {id:req.id,name:req.name};
      }
      expect(req.op).toBe("translate");
      return tr(req.text);
    },
    (overlay:unknown) => overlays.push(overlay),
    element, () => tabs.panes,
    () => state.native, () => state.terminals, () => null,
    (key:string) => key === "agents.sort" && state.grouped ? "grouped" : sharedData.get(key) ?? null,
    (order:string[]) => state.orders.push(order), class {},
    ()=>options,(id:string)=>state.closed.push(id),()=>[],()=>({platform:"windows"}),
    {new:({value}:{value:string})=>({value:()=>value,set_value:(next:string)=>value=next,
      on(){},focus(){},set_selected_range(){},release(){}})}, {new:element}, () => ({app:{}}),
    (key:string,value:any)=>sharedData.set(key,structuredClone(value)),()=>[],
    {new:(id:string,trigger:any)=>element().id(id).child(trigger)},
    (n:unknown)=>calls.push({op:"notify",n}),
    {new:()=>({calls:[] as number[],scroll_to_item(i:number){this.calls.push(i);},release(){}})},
    ()=>({zoom:state.zoom}),{window:{viewport_size:()=>({height:state.height})}},
  );
  const cx = { notify(){}, stop_propagation(){cx.stops++;}, stops:0, focus_handle:()=>({focus(){},release(){}}),spawn(){} };
  const list = new SpaceList(cx,true);
  const side = new SheetSide();
  side.spaces = list;
  side.scroll = {scroll_to_item(){}};
  side.agents = new AgentList(cx,false);
  checking = false;
  function row(hasTeams:boolean, width = 268, tree = false, w = spaces[0]) {
    return list.row({w, tree:tree ? "└─" : null, i:spaces.indexOf(w)}, {}, "#1b8a7e", 0, spaces, width, hasTeams, false);
  }
  const theme = {selected:"selected",accent:"#0055FF",blocked:"blocked",working:"working",done:"done",idle:"idle"};
  const draw = (width = 268, rail = false) => list.grouped(theme,rail,spaces,[],{},width);
  function popup(overlay = "menu") {
    options = {...(overlays.at(-1) as any).props, overlay};
    const view = new SheetSide();
    view.init({}, cx);
    return view.menu;
  }
  const rename = () => popup("rename");
  return {row, list, calls, overlays, saved, cx, spaces,tabs,draw,state,side,theme,popup,rename,sharedData};
}

function expectSheetButton(button:any, label:string) {
  expect(button.role).toBe("button");
  expect(button.tab_index).toBe(0);
  expect(button.accessibility_label).toBe(label);
  expect(button.tooltip).toBe(label);
  expect(Object.hasOwn(button,"focus")).toBeTrue();
}

test("sidebar templates keep their button in the rail and footer and open the team mod", () => {
  const {side, theme, calls, cx} = sheetRows();
  for (const narrow of [true, false]) {
    const [templates, settings] = side.footer(theme, narrow).childrenList;
    expect(templates.id).toBe("sheet-templates");
    expectSheetButton(templates, "Team templates");
    expect(settings.id).toBe("sheet-settings");
    templates.on_click({}, cx);
  }
  expect(calls).toEqual(Array(2).fill({op:"mod.open", name:"herdr-team"}));
});

test("a team popup consumes only one action across redraws and cancellation keeps the team", () => {
  const {tabs, draw, cx, theme, overlays, popup, state, calls} = sheetRows();
  const team = {id:"a", space:"s1", name:"联调", project:"/one", roles:[]};
  tabs.teams.set("s1", [team]);
  draw()[1].childrenList[0].on_mouse_down_right({}, cx);
  const menu = popup();
  const first = menu.render(theme);
  const stale = menu.render(theme);
  first.childrenList[1].childrenList[1].on_key_down({key:"enter"}, cx);
  stale.childrenList[0].on_click({}, cx);
  expect(overlays).toHaveLength(2);
  const dialog = popup("delete");
  expect(dialog.team).toMatchObject({id:"a", space:"s1", project:"/one", name:"联调"});
  dialog.render(theme).on_key_down({key:"escape"}, cx);
  dialog.confirm(cx);
  expect(state.closed).toEqual(["menu", "delete"]);
  expect(calls).toEqual([]);
  expect(tabs.teams.get("s1")).toEqual([team]);
});

test("team disclosure preserves the workspace mark, name and worktree indent at both sidebar widths", () => {
  for (const width of [160,268]) for (const [name,letters,tree] of [
    ["Project",false,false], ["Project",true,false], ["🐼 Project",false,false], ["Branch",true,true],
  ] as const) {
    const {row,list} = sheetRows(letters);
    const draw = (hasTeams:boolean) => row(hasTeams,width,tree,{id:"s1",name}).childrenList[0];
    for (const mode of ["empty","open","folded"]) {
      if (mode === "folded") list.tree.foldedTeams.add("s1");
      const line = draw(mode !== "empty");
      const [slot,label] = line.childrenList, mark = slot.childrenList[0];
      expect(slot.w).toBe(18);
      expect(label.childrenList[0]).toBe(tree ? "Branch" : "Project");
      if (tree) {
        expect(line.pl).toBe(22);
        expect(mark.path).toBe("mods/workspace-chrome/branch.svg");
      } else if (letters) expect(mark.childrenList[0]).toBe("P");
      else if (name.startsWith("🐼")) expect(mark.childrenList[0]).toBe("🐼");
      else expect(mark.bg).toBe("#1b8a7e");
      const ids = line.childrenList.at(-1).childrenList.map((b:any) => b.id);
      expect(ids.slice(-2)).toEqual(["space-team-new-s1","space-tab-new-s1"]);
      expect(ids.includes("space-teams-toggle-s1")).toBe(mode !== "empty");
    }
  }
});

test("team disclosure is accessible, persists independently and leaves workspace clicks and drag intact", () => {
  const {row,list,calls,saved,cx,spaces} = sheetRows();
  for (const [label,glyph] of [["Collapse tabs","down"],["Expand tabs","right"]]) {
    const toggle = row(true).childrenList[0].childrenList.at(-1).childrenList[0];
    expectSheetButton(toggle,label);
    expect(toggle.childrenList[0].path).toBe("mods/workspace-chrome/chevron-"+glyph+".svg");
    toggle.on_mouse_down_left({},cx);
    toggle.on_click({},cx);
    expect(list.pressed).toBeNull();
    expect(saved.get("teams.folded")).toBe(glyph === "down" ? '["s1"]' : '[]');
  }
  expect(cx.stops).toBe(4);
  expect(calls).toEqual([]);
  const first = row(true), second = row(false,268,false,spaces[1]);
  first.on_mouse_down_left();first.on_mouse_up({},cx);
  first.on_mouse_down_left();second.on_mouse_move({},cx);second.on_mouse_up({},cx);
  expect(calls).toEqual([{op:"space.select",id:"s1"},{op:"space.move",id:"s1",index:2}]);
});

test("same-named teams in two workspaces open and request deletion independently", () => {
  const {list,calls,overlays,cx,spaces} = sheetRows();
  const name = "联调";
  const a = {id:"a",space:"s1",name,project:"/one",roles:[]};
  const first = list.tree.teamRow({},spaces[0],false,a,true);
  const second = list.tree.teamRow({dim:"dim"},spaces[1],true,{id:"b",space:"s2",name,project:"/two",roles:[]},false);
  const [open,remove] = second.childrenList;
  expect(open.id).toBe("space-team-s2-b");
  expect(remove.id).toBe("space-team-s2-b-delete");
  expectSheetButton(open,name+" · "+tr("No roles yet"));
  expect(open.childrenList.at(-1).bg).toBe("dim");
  expectSheetButton(remove,"删除小队 · "+name);
  expect(remove.childrenList[0].path).toBe("mods/herdr-team/trash.svg");
  remove.on_mouse_down_left({},cx);
  remove.on_click({},cx);
  expect(cx.stops).toBe(2);
  expect(calls).toEqual([]);
  expect(overlays).toHaveLength(1);
  expect(overlays[0]).not.toHaveProperty("height");
  expect(overlays[0]).toMatchObject({mod:"sheet-side",kind:"dialog",frame:"none",modal:true,
    props:{deleteTeam:{id:"b",space:"s2",name,project:"/two"}}});
  first.childrenList[0].on_click({},cx);
  expect(calls).toEqual([{op:"tab.new",space:"s1",name,mod:"herdr-team",
    props:{page:"team",space:"s1",team:"a",project:"/one",team_target:"feed"}}]);
  expect(overlays).toHaveLength(1);
  expect(cx.stops).toBe(3);
});

test("arrow navigation from a tab-focused close button executes only the newly highlighted action",()=>{
  const {draw,popup,theme,cx,spaces,calls}=sheetRows();
  spaces[0].tabs=[{id:"t8",name:"Demo"}];
  draw()[1].on_mouse_down_right({},cx);
  const menu=popup();
  const close=menu.render(theme).childrenList.at(-1).childrenList[1];
  let focused=false;
  menu.focus.focus=()=>{focused=true};
  close.on_key_down({key:"down"},cx);
  expect(focused).toBeTrue();
  expect(menu.at).toBe(0);
  menu.render(theme).on_key_down({key:"enter"},cx);
  expect(calls).toEqual([{op:"tab.rename",id:"t8"}]);
});

test("sidebar move actions leave the clicked tab popup open for the host, including keyboard activation",()=>{
  const {draw,popup,theme,cx,spaces,calls,state,overlays,tabs}=sheetRows();
  spaces[0].tabs=[{id:"t8",name:"同名"}];
  spaces[1].tabs=[{id:"t9",name:"同名",active:true}];
  const tab=draw()[1];
  const open=()=>{
    tab.on_mouse_down_right({},cx);
    expect(overlays.at(-1)).toMatchObject({kind:"popup",props:{menu:"tab",space:"s1",tab:"t8"}});
    return popup();
  };
  const rows=open().render(theme).childrenList;
  expectSheetButton(rows[1],"Move to workspace…");
  expectSheetButton(rows[2],"Move to new workspace…");
  rows[1].on_click({},cx);
  rows[2].on_click({},cx);
  open().render(theme).childrenList[2].on_key_down({key:"enter"},cx);
  expect(calls).toEqual([{op:"workspace_move_open",kind:"tab"},{op:"workspace_move_open",kind:"new-space"}]);
  expect(state.closed).toEqual([]);
  spaces[0].machine="ssh";
  expect(open().branch.map((it:any)=>it.label)).toEqual(["Rename tab","Move to workspace…","Close tab"]);
  tabs.panes=[{tab:"t8",mod:"herdr-team"}];
  expect(open().branch.map((it:any)=>it.label)).toEqual(["Rename tab","Close tab"]);
});

test("sidebar context menus use the clicked workspace, ordinary tab and owner-scoped role",()=>{
  const {draw,popup,theme,cx,spaces,tabs,overlays,calls}=sheetRows();
  spaces[0].tabs=[{id:"t8",name:"同名"}];
  spaces[1].tabs=[{id:"t9",name:"同名",active:true}];
  tabs.teams.set("s1",[{id:"a",space:"s1",name:"同名",project:"/one",roles:[
    {member:"dev",owner:"route3",terminal:"t3",status:"working"}]}]);
  const [workspace,tab,team,role]=draw();
  workspace.on_mouse_down_right({},cx);
  const spaceMenu=popup();
  expect(spaceMenu.spaceItems().at(-1)).toMatchObject({label:"Close space",danger:true,tip:expect.stringContaining("terminals")});
  spaceMenu.spaceItems().at(-1).action();
  expect(calls).toEqual([{op:"space.close",id:"s1"}]);
  tab.on_key_down({keystroke:"shift-f10"},cx);
  const renameTab=popup().render(theme);
  expectSheetButton(renameTab.childrenList[0],"Rename tab");
  renameTab.on_key_down({key:"enter"},cx);
  tab.on_mouse_down_right({},cx);
  const closeTab=popup().render(theme);
  closeTab.on_key_down({key:"up"},cx);closeTab.on_key_down({key:"enter"},cx);
  expect(calls.slice(1)).toEqual([{op:"tab.rename",id:"t8"},{op:"tab.close",id:"t8"}]);
  tab.on_mouse_down_right({},cx);spaces[0].tabs=[];
  popup().render(theme).childrenList[1].childrenList[1].on_key_down({key:"enter"},cx);
  expect(calls).toHaveLength(3);
  team.childrenList[1].on_mouse_down_right({},cx);
  popup().render(theme).childrenList[1].childrenList[1].on_key_down({key:"enter"},cx);
  expect(overlays.at(-1)).toMatchObject({kind:"dialog",frame:"none",modal:true,props:{deleteTeam:{id:"a",space:"s1",project:"/one"}}});
  for (const action of ["rename","remove"]) {
    role.on_mouse_down_right({},cx);
    const menu=popup().render(theme);
    const button=action==="rename"?menu.childrenList[0]:menu.childrenList[1].childrenList[1];
    expectSheetButton(button,action==="rename"?"Rename role":"Remove role");
    button.on_key_down({key:"enter"},cx);
    expect(overlays.at(-1)).not.toHaveProperty("height");
    expect(overlays.at(-1)).toMatchObject({mod:"herdr-team",modal:true,kind:"dialog",frame:"none",props:{
      page:"role-action",action,member:"dev",owner:"route3",team:"a",space:"s1",project:"/one"}});
  }
});

test("right-click and keyboard request a native folder picker for the clicked local workspace only",()=>{
  for (const rail of [false,true]) {
    const {draw,cx,spaces,popup,theme,state,calls,overlays}=sheetRows();
    const folder="/old/双人  ";
    Object.assign(spaces[0],{name:"Demo",folder});
    Object.assign(spaces[1],{name:"Demo",folder:"/new",active:true});
    const row=sidebarElement(draw(180,rail)[0],"space-s1");
    expect(row.tooltip).toBe("Demo\n"+folder);
    expect(row.accessibility_label).toBe("Demo");
    expect(Object.hasOwn(row,"focus")).toBeTrue();
    if (rail) row.on_key_down({keystroke:"shift-f10"},cx);
    else {
      expect(row.childrenList[0].childrenList[1].tooltip).toBe(row.tooltip);
      row.on_mouse_down_right({},cx);
    }
    expect(overlays.at(-1)).toMatchObject({props:{menu:"space",space:"s1",machine:null,project:folder}});
    const menu=popup(), first=menu.render(theme), stale=menu.render(theme);
    const button=sidebarElement(first,"menu-item-2");
    expect(button.accessibility_label).toBe("Change workspace folder…");
    expect(tr(button.accessibility_label)).toBe("修改工作区目录…");
    expect(button.tooltip).toContain(folder);
    expect(button.role).toBe("button");
    expect(button.tab_index).toBe(0);
    expect(Object.hasOwn(button,"focus")).toBeTrue();
    if (rail) {
      first.on_key_down({key:"down"},cx);first.on_key_down({key:"down"},cx);
      first.on_key_down({key:"enter"},cx);
    } else button.on_click({},cx);
    sidebarElement(stale,"menu-item-2").on_click({},cx);
    expect(state.closed).toEqual(["menu"]);
    expect(calls).toEqual([{op:"workspace_folder_pick",space:"s1",project:folder}]);
    expect(spaces[0].folder).toBe(folder);
    expect(spaces[1].folder).toBe("/new");
  }
});

test("folder changes are unavailable for remote workspaces and stale menu actions fail closed",()=>{
  const {row,cx,spaces,popup,theme,calls}=sheetRows();
  spaces[0].machine="host";spaces[0].folder="/repo";
  row(false).on_mouse_down_right({},cx);
  expect(popup().spaceItems().some((item:any)=>item.label==="Change workspace folder…")).toBeFalse();
  spaces[0].machine=null;
  row(false).on_mouse_down_right({},cx);
  const button=sidebarElement(popup().render(theme),"menu-item-2");
  spaces[0].folder="/other";
  button.on_key_down({key:"space"},cx);
  expect(calls).toEqual([{op:"notify",n:expect.objectContaining({level:"error"})}]);
});

test("after a folder change, old team actions use their saved project and new teams use the current folder",()=>{
  const {draw,cx,spaces,tabs,state,side,popup,theme,calls}=sheetRows();
  spaces.length=1;
  const w=spaces[0];
  w.folder="/old";w.active=true;w.tabs=[{id:"live",active:true}];
  const old={id:"a",space:"s1",name:"同名",project:"/old",tool_owners:[],roles:[{member:"dev",owner:"first",terminal:"t1",status:"idle"}]};
  const fresh={...old,id:"b",project:"/new",roles:[]};
  tabs.teams.set("s1",[old,fresh,{...old,id:"c",project:"/elsewhere"},{...old,id:"d",space:"s2"}]);
  tabs.views=[{id:"a",space:"s1",project:"/old",page:"team",tab:"live",active:true,terminal:"t1"}];
  const first=draw();
  expect(first).toHaveLength(3);
  spaces[0]={...w,folder:"/new"};
  tabs.folders={s1:["/old"],s2:["/elsewhere"]};
  const [space,team,role,newRow,...rest]=draw();
  expect(rest).toHaveLength(0);
  expect(tabs.reads.at(-1)).toEqual({op:"teams",space:"s1",project:"",roles:true});
  expect(space.tooltip).toContain("/new");
  expect(sidebarElement(team,"space-team-s1-a").tooltip).toContain("/old");
  expect(role.tooltip).toContain("/old");
  expect(side.agents.source().map((a:any)=>[a.team.id,a.focused])).toEqual([["a",true]]);
  sidebarElement(first[0],"space-team-new-s1").on_click({},cx);
  sidebarElement(team,"space-team-s1-a").on_click({},cx);
  role.on_click({},cx);
  sidebarElement(newRow,"space-team-s1-b").on_click({},cx);
  expect(calls).toMatchObject([
    {op:"tab.new",space:"s1",props:{page:"create",project:"/new"}},
    {op:"tab.new",space:"s1",props:{page:"team",team:"a",project:"/old"}},
    {op:"tab.new",space:"s1",props:{page:"team",team:"a",project:"/old",team_target:{owner:"first",terminal:"t1"}}},
    {op:"tab.new",space:"s1",props:{page:"team",team:"b",project:"/new"}},
  ]);
  sidebarElement(team,"space-team-s1-a").on_mouse_down_right({},cx);
  popup().render(theme).on_key_down({key:"enter"},cx);
  const rename=popup("rename");
  expect(sidebarElement(rename.render(theme),"team-rename-dialog-scroll").childrenList[0].childrenList[1].tooltip).toBe("/old");
  rename.name.set_value("Old");rename.save(cx);
  expect(state.renames[0]).toMatchObject({space:"s1",id:"a",project:"/old",name:"Old"});
  expect(calls.at(-1)).toEqual({op:"tab.rename",id:"live",name:"Old"});
  tabs.revision++;
  const oldRow=draw()[1];
  sidebarElement(oldRow,"space-team-s1-a-delete").on_click({},cx);
  const remove=popup("delete");
  expect(tabs.reads.at(-1)).toEqual({op:"teams",space:"s1",project:"/old",roles:true,delete_review:"a"});
  expect(sidebarElement(remove.render(theme),"team-delete-dialog-scroll").childrenList[0].childrenList[2].tooltip).toBe("/old");
  remove.confirm(cx);
  expect(calls.at(-1)).toMatchObject({op:"team_delete",space:"s1",id:"a",project:"/old"});
  const count=calls.length;
  delete tabs.folders.s1;
  role.on_click({},cx);
  expect(calls).toHaveLength(count);
  expect(draw().some((r:any)=>sidebarElement(r,"space-team-s1-a"))).toBeFalse();
});

test("team renaming updates only matching open tabs, ignores double submits, cancellation and a stale name",()=>{
  const {draw,popup,rename,cx,theme,tabs,state,calls}=sheetRows();
  const team={id:"a",space:"s1",name:"联调",project:"/one",roles:[]};
  tabs.teams.set("s1",[team]);
  const v={page:"team",id:"a",space:"s1",project:"/one",tab:"tab7"};
  tabs.views=[v,{...v,pane:"p2"},{...v,tab:"tab8",project:"/other"},{...v,id:"b",tab:"tab9"}];
  function start() {
    draw()[1].childrenList[0].on_mouse_down_right({},cx);
    popup().render(theme).on_key_down({key:"enter"},cx);
    return rename();
  }
  const cancel=start();
  const surface=cancel.render(theme);
  expect(surface.rounded).toBe(16);
  surface.on_key_down({key:"escape"},cx);
  cancel.save(cx);expect(state.renames).toHaveLength(0);
  const dialog=start();
  dialog.name.set_value("  ");dialog.save(cx);
  expect(state.renames).toHaveLength(0);
  dialog.name.set_value("界面");dialog.save(cx);dialog.save(cx);
  expect(state.renames).toHaveLength(1);
  expect(state.renames[0]).toMatchObject({op:"team_rename",id:"a",space:"s1",project:"/one",
    expected_name:"联调",name:"界面",operation_id:expect.any(String)});
  expect(calls).toEqual([{op:"tab.rename",id:"tab7",name:"界面"}]);
  tabs.revision++;
  const stale=start();team.name="改名";
  stale.name.set_value("取消");stale.save(cx);
  expect(stale.error).toBeTruthy();
  expect(team.name).toBe("改名");
  expect(calls).toHaveLength(1);
});

test("expanded spaces keep tab order, reuse each team tab and append closed teams", () => {
  const {list,calls,cx,spaces,tabs,draw} = sheetRows();
  const role = {member:"dev",display_name:"前端",avatar:"preset:cat",status:"working",terminal:"t2",owner:"route2"};
  const other = {member:"qa",avatar:"text:测",status:"failed",terminal:null,owner:"route3"};
  const team = {id:"a",space:"s1",name:"联调",project:"/one",roles:[role,other]};
  const closed = {id:"b",space:"s1",name:"联调",project:"/one",roles:[]};
  tabs.teams.set("s1",[closed,team]);
  Object.assign(spaces[0],{active:true,tabs:[
    {id:"shell",name:"1"},
    {id:"live",name:"联调",named:true,active:true},
    {id:"create",name:"新建小队",named:true},
    {id:"saved",name:"联调",named:true,settled:true},
  ]});
  spaces[1].tabs = [{id:"else",name:"联调",active:true,named:true}];
  tabs.panes = [{tab:"shell",program:{name:"cmd",icon:"shell.svg",tint:true}},{tab:"create",mod:"herdr-team"}];
  tabs.views = [{page:"team",space:"s1",project:"/one",id:"a",active:true,terminal:"t2",tab:"live"},
    {page:"create",space:"s1",tab:"create"}];
  const rows = draw(160);
  expect(rows).toHaveLength(10);
  expect(list.activeAt).toBe(3);
  expectSheetButton(rows[1],"cmd");
  expect(rows[1].childrenList[0].path).toBe("shell.svg");
  const [toggle,open,remove] = rows[2].childrenList;
  expectSheetButton(toggle,tr("Collapse roles")+" · 联调");
  expectSheetButton(open,"联调 · "+tr("Initialization failed"));
  expect(open.aria_selected).toBeFalse();
  expect(Object.hasOwn(rows[2],"hover")).toBeTrue();
  expect(Object.hasOwn(open,"hover")).toBeFalse();
  expect(open.childrenList.at(-1).bg).toBe("blocked");
  expect(remove.id).toBe("space-team-s1-a-delete");
  expectSheetButton(rows[3],"前端 · @dev · "+tr("Working"));
  expect(rows[3].childrenList[0].path).toBe("mods/herdr-team/avatars/cat.svg");
  expect(rows[3].childrenList.at(-1).bg).toBe("working");
  expect(rows[3].aria_selected).toBeTrue();
  expectSheetButton(rows[4],"@qa · "+tr("Initialization failed"));
  expect(rows[4].childrenList[0].accessibility_label).toBe("测");
  expect(rows[4].childrenList.at(-1).bg).toBe("blocked");
  expect(rows[4].aria_selected).toBeFalse();
  expect(rows[5].id).toBe("space-tab-create");
  expect(rows[5].childrenList[0].path).toBe("mods/workspace-chrome/team.svg");
  expect(rows[6].id).toBe("space-tab-saved");
  expect(rows[7].childrenList[0].id).toBe("space-team-s1-b");
  expect(rows[9].id).toBe("space-tab-else");
  expect(rows[9].aria_selected).toBeFalse();
  for (const node of [rows[3],rows[4],open,rows[5],rows[6],rows[9]]) node.on_click({},cx);
  const target = {op:"tab.new",space:"s1",mod:"herdr-team",name:"联调",
    props:{page:"team",space:"s1",team:"a",project:"/one"}};
  expect(calls).toEqual([
    {...target,props:{...target.props,team_target:{member:"dev",terminal:"t2",owner:"route2"}}},
    {...target,props:{...target.props,team_target:"feed"}},{...target,props:{...target.props,team_target:"feed"}},
    {op:"tab.select",id:"create"},{op:"tab.select",id:"saved"},{op:"tab.select",id:"else"},
  ]);
  tabs.views[0].terminal = null;
  const selectedTeam=draw()[2];
  const activity=selectedTeam.childrenList[1];
  expect(activity.aria_selected).toBeTrue();
  expect(selectedTeam.bg).toBe("selected");
  expect(Object.hasOwn(activity,"bg")).toBeFalse();
  expect(Object.hasOwn(activity,"hover")).toBeFalse();
  const focus={text_color:(color:string)=>color};
  expect(activity.focus(focus)).toBe("#0055FF");
  expect(list.activeAt).toBe(2);
  spaces[0].tabs[1].active = false;
  spaces[0].tabs[0].active = true;
  expect(draw()[1].aria_selected).toBeTrue();
  expect(list.activeAt).toBe(1);
});

test("folded roles and tabs each reveal the nearest visible active ancestor without navigating", () => {
  const {list,calls,saved,cx,spaces,tabs,draw} = sheetRows();
  Object.assign(spaces[0],{active:true,tabs:[{id:"live",active:true}]});
  tabs.teams.set("s1",[{id:"a",space:"s1",name:"A",project:"/one",roles:[{member:"dev",terminal:"t1",status:"done"}]}]);
  tabs.views = [{page:"team",space:"s1",project:"/one",id:"a",active:true,terminal:"t1",tab:"live"}];
  expect(draw()).toHaveLength(4);
  expect(list.activeAt).toBe(2);
  draw()[1].childrenList[0].on_click({},cx);
  expect(saved.get("roles.folded")).toBe('["a"]');
  expect(draw()).toHaveLength(3);
  expect(list.activeAt).toBe(1);
  const foldSpace = () => draw()[0].childrenList[0].childrenList.at(-1).childrenList[0].on_click({},cx);
  foldSpace();
  expect(draw()).toHaveLength(2);
  expect(list.activeAt).toBe(0);
  foldSpace();
  expect(draw()).toHaveLength(3);
  const toggle = draw()[1].childrenList[0];
  expectSheetButton(toggle,tr("Expand roles")+" · A");
  toggle.on_click({},cx);
  expect(draw()).toHaveLength(4);
  expect(list.activeAt).toBe(2);
  expect(draw(44,true)).toHaveLength(2);
  expect(list.activeAt).toBe(0);
  expect(calls).toEqual([]);
});

test("ordinary and remote tabs still switch by ID with no matching team data", () => {
  const {list,calls,cx,spaces,tabs,draw} = sheetRows();
  spaces[0].tabs = [{id:"plain",name:"1",status:"done"},{id:"stale",name:"Manual",named:true}];
  Object.assign(spaces[1],{machine:"remote",active:true,tabs:[{id:"remote/t1",name:"Manual",named:true,active:true}]});
  tabs.panes = [{tab:"plain",program:{name:"cmd"}},
    {tab:"plain",program:{agent:true,name:"Codex",key:"codex",icon:"codex.svg"},title:"● Foo"},
    {tab:"stale",program:{agent:true,name:"Codex",key:"codex"},title:"Bar"}];
  tabs.views = [{page:"team",space:"s1",project:"/stale",id:"a",tab:"stale"}];
  tabs.teams.set("s2",[{id:"never",roles:[]}]);
  const rows = draw(160);
  expect(rows).toHaveLength(7);
  expectSheetButton(rows[2],"Foo · "+tr("Done"));
  expect(rows[2].childrenList[0].path).toBe("codex.svg");
  expectSheetButton(rows[3],"Manual");
  expect(rows[3].id).toBe("space-tab-stale");
  expect(list.activeAt).toBe(6);
  const controls = rows[5].childrenList[0].childrenList.at(-1).childrenList;
  expect(controls).toHaveLength(1);
  expectSheetButton(controls[0],"Collapse tabs");
  rows[6].on_click({},cx);
  rows[3].on_click({},cx);
  expect(calls).toEqual([{op:"tab.select",id:"remote/t1"},{op:"tab.select",id:"stale"}]);
});

test("four idle roles form one team beside a separate native agent and its own three helpers",()=>{
  const roles=["开发者","审阅者","定位调试","leader"].map((display_name,i)=>({
    member:["dev","qa","debug","lead"][i],display_name,role:display_name,agent:"codex",avatar:"",
    terminal:"t"+(i+1),owner:"route-"+i,status:"idle",closed:false,verified_terminal:true,
  }));
  const team={id:"a",name:"联调",space:"s1",project:"/repo",roles};
  for(const grouped of [false,true]){
    // Reconstruct a brand new sidebar and cache from the same saved runtime identities.
    const {side,state,spaces,tabs,theme,calls,cx,overlays}=sheetRows();
    state.grouped=grouped;
    spaces[0].folder=team.project;
    tabs.teams.set(team.space,[structuredClone(team)]);
    const native=(address:string)=>({address,space:"s1",space_name:"Project",tab:"tab-"+address,pane:"p-"+address,
      title:"开发者",status:"idle",seq:1,program:{name:"Codex",agent:true,icon:"codex.svg"}});
    state.native.push(native("t9"));
    state.terminals.push(...["t5","t6","t7"].map(address=>({address,state:"live",parent:"t9",status:"idle",name:"开发者"})));
    const rows=()=>side.agentList(theme,false).childrenList[1].childrenList;
    const ids=()=>rows().map((r:any)=>r.id);
    const head=grouped?"agent-section-space-s1":"agent-section-status-idle";
    const family=["agent-t9","helper-t9-t5","helper-t9-t6","helper-t9-t7"];
    const parent="agent-team-s1-a";
    const children=roles.map(r=>"agent-role-s1-a-"+r.member);
    expect(ids()).toEqual([head,...family,parent,...children]);
    // A matching ordinary pane or helper must not displace or repeat the role.
    state.native.push(...roles.map(r=>native(r.terminal)));
    state.terminals.push({address:"t2",state:"live",parent:"t9",status:"idle"});
    expect(ids()).toEqual([head,...family,parent,...children]);
    expect(side.agents.source()).toHaveLength(5);
    expect(side.agents.hasRoles).toBeTrue();
    expect(state.orders.at(-1)).toEqual(["t9"]);
    const row=(id:string)=>rows().find((r:any)=>r.id===id);
    expect(row(parent).childrenList[1].childrenList[2].childrenList).toEqual(["4"]);
    for(const [i,id] of children.entries()){
      const child=row(id);
      expect(child.pl).toBeGreaterThan(8);
      expect(child.childrenList[0].border_l).toBeGreaterThan(0);
      expect(child.childrenList[0].h).toBe(i===3?15:30);
      child.on_click({},cx);
      const {member,owner,terminal}=roles[i];
      expect(calls.at(-1)).toMatchObject({op:"tab.new",space:"s1",mod:"herdr-team",
        props:{page:"team",space:"s1",project:"/repo",team:"a",team_target:{member,owner,terminal}}});
    }
    row(children[0]).on_mouse_down_right({},cx);
    expect(overlays.at(-1)).toMatchObject({props:{menu:"role",member:"dev",owner:"route-0",target:{id:"a",space:"s1"}}});
    row(parent).childrenList[0].on_click({},cx);
    expect(ids()).toEqual([head,...family,parent]);
    row("agent-t9").on_click({},cx);
    expect(calls.at(-1)).toEqual({op:"pane.focus",pane:"p-t9"});
    row(parent).childrenList[0].on_click({},cx);
    tabs.teams.set("s1",[{...structuredClone(team),name:"改名后"}]);
    tabs.revision++;
    expect(ids()).toEqual([head,...family,parent,...children]);
    expect(row(parent).childrenList[1].tooltip).toContain("改名后");
  }
});

test("team ownership survives a route refresh without swallowing another workspace or remote address",()=>{
  const {side,state,spaces,tabs,theme,calls,cx}=sheetRows();
  for(const w of spaces) Object.assign(w,{folder:"/same",name:"相同"});
  spaces.push({id:"host/s1",machine:"host",folder:"/same",name:"相同",tabs:[]});
  const native=(address:string,space?:string)=>({address,space,space_name:"相同",tab:"tab-"+address,pane:"p-"+address,
    title:"开发",status:"idle",seq:1,program:{name:"Codex",agent:true,icon:"codex.svg"}});
  state.native.push(native("t1","s2"),native("host/t1","host/s1"),native("t9"));
  for(const space of ["s1","s2"]){
    const roles=["dev","qa"].map((member,i)=>({member,agent:"codex",display_name:"开发",owner:space+"-"+member,
      status:"idle",terminal:"t"+((space==="s1"?1:3)+i),verified_terminal:true}));
    tabs.teams.set(space,[{id:"a",name:"联调",space,project:"/same",roles}]);
  }
  const rows=()=>side.agents.rows(theme,false);
  const ids=()=>rows().map((r:any)=>r.id);
  const row=(id:string)=>rows().find((r:any)=>r.id===id);
  expect(ids()).toEqual(["agent-section-status-idle","agent-t1","agent-host/t1","agent-t9",
    "agent-team-s1-a","agent-role-s1-a-dev","agent-role-s1-a-qa",
    "agent-team-s2-a","agent-role-s2-a-dev","agent-role-s2-a-qa"]);
  row("agent-team-s2-a").childrenList[0].on_click({},cx);
  expect(ids()).not.toContain("agent-role-s2-a-dev");
  const dev=tabs.teams.get("s1")![0].roles[0];
  Object.assign(dev,{terminal:"",status:"initializing",verified_terminal:false});
  tabs.revision++;
  row("agent-role-s1-a-dev").on_click({},cx);
  expect(calls.at(-1)).toMatchObject({op:"tab.new",props:{space:"s1",team:"a",team_target:"feed"}});
  Object.assign(dev,{terminal:"t1b",status:"working",verified_terminal:true,owner:"new-route"});
  tabs.revision++;
  row("agent-role-s1-a-dev").on_click({},cx);
  expect(calls.at(-1)).toMatchObject({op:"tab.new",props:{space:"s1",team:"a",
    team_target:{member:"dev",owner:"new-route",terminal:"t1b"}}});
  expect(ids()).not.toContain("agent-role-s2-a-dev");
  row("agent-host/t1").on_click({},cx);
  expect(calls.at(-1)).toEqual({op:"pane.focus",pane:"p-host/t1"});
  // Keep the hierarchy of a native pane that belongs to another workspace.
  state.native.push(native("t6","s1"));
  state.terminals.push({address:"t3",parent:"t6",state:"live",status:"idle"});
  state.native.push(native("t3","s1"));
  expect(ids()).toContain("helper-t6-t3");
});

test("sidebar agents include team-only sessions, route clicks, and count visible roles without native reports", () => {
  const {side,state,spaces,tabs,theme,calls,cx} = sheetRows();
  spaces[0].folder = "/repo";
  spaces[1].machine = "remote";
  const role = {member:"dev",display_name:"开发",avatar:"preset:fox",terminal:"t2",owner:"owner-2",status:"idle"};
  const team = {space:"s1",project:"/repo",name:"联调",id:"a",roles:[role,
    {member:"qa",terminal:null,owner:"owner-3",status:"failed"}]};
  tabs.teams.set("s1",[team,{...team,id:"wrong",project:"/other"},{...team,id:"foreign",space:"s2"}]);
  tabs.views.push({active:true,page:"team",id:"a",space:"s1",project:"/repo",terminal:"t2"});
  const agents = side.agents;
  const snapshot = agents.source();
  expect(snapshot.map((a:any) => [a.role.member,a.role.terminal,a.status,a.focused])).toEqual([
    ["dev","t2","idle",true],["qa",null,"blocked",false],
  ]);
  const panel = side.agentList(theme,false);
  expect(panel.childrenList).toHaveLength(2); // Heading + list, no empty-state message
  expect(panel.childrenList[0].childrenList[0].childrenList[1].childrenList).toEqual(["2"]);
  const rows = panel.childrenList[1].childrenList;
  expect(rows.map((r:any) => r.id)).toEqual([
    "agent-section-status-blocked","agent-team-s1-a","agent-role-s1-a-qa","agent-role-s1-a-dev",
  ]);
  expectSheetButton(rows[3],"Project · 联调 · 开发 · @dev · "+tr("Idle"));
  expect(rows[3].bg).toBe("selected");
  expect(rows[3].childrenList[1].path).toBe("mods/herdr-team/avatars/fox.svg");
  expect(rows[3].childrenList.at(-1).bg).toBe("idle");
  rows[3].on_click({},cx);
  rows[2].on_click({},cx);
  const target = {op:"tab.new",space:"s1",mod:"herdr-team",name:"联调",
    props:{page:"team",space:"s1",team:"a",project:"/repo"}};
  expect(calls).toEqual([
    {...target,props:{...target.props,team_target:{member:"dev",terminal:"t2",owner:"owner-2"}}},
    {...target,props:{...target.props,team_target:"feed"}},
  ]);
  rows[0].on_click({},cx);
  expect(agents.rows(theme,false)).toHaveLength(1);
  const rail = agents.rows(theme,true);
  expect(rail.map((r:any) => r.id)).toEqual(["agent-role-s1-a-qa","agent-role-s1-a-dev"]);
  expect(rail[1].childrenList).toHaveLength(2); // Avatar and status light
  expectSheetButton(rail[1],rows[3].accessibility_label);
  rail[1].on_click({},cx);
  expect(calls.at(-1)).toEqual(calls[0]);
  expect(state.orders.flat()).toEqual([]);
  expect(tabs.reads).toEqual([{op:"teams",space:"s1",project:"/repo",roles:true}]);
  tabs.views[0].project = "/other";
  expect(agents.source()[0].focused).toBeFalse();
  tabs.teams.clear();
  tabs.revision++;
  expect(side.agentList(theme,false).childrenList).toHaveLength(3);
  expect(agents.hasRoles).toBeFalse();
});

test("a seen change alone updates workspace, team and agent indicators even without an open team tab",()=>{
  const {side,state,spaces,tabs,draw,theme}=sheetRows();
  spaces.length=1;
  const dev={member:"dev",owner:"dev-route",terminal:"t7",status:"done",display_status:"idle"};
  const qa={member:"qa",owner:"qa-route",terminal:"t8",status:"idle",display_status:"done"};
  tabs.teams.set("s1",[{space:"s1",project:"/one",id:"a",name:"Demo",roles:[dev,qa]}]);
  state.grouped=true;
  const check=(qaLabel:string,qaColor:string)=>{
    const [,team,devRow,qaRow]=draw();
    const open=team.childrenList[1];
    expectSheetButton(open,"Demo · "+tr(qaLabel));
    expectSheetButton(devRow,"@dev · "+tr("Idle"));
    expectSheetButton(qaRow,"@qa · "+tr(qaLabel));
    expect(open.childrenList.at(-1).bg).toBe(qaColor);
    expect(devRow.childrenList.at(-1).bg).toBe("idle");
    expect(qaRow.childrenList.at(-1).bg).toBe(qaColor);
    const rows=side.agents.rows(theme,false);
    const teamLink=rows.find((r:any)=>r.id==="agent-team-s1-a").childrenList[1];
    expect(teamLink.childrenList.at(-1).bg).toBe(qaColor);
    expect(side.agents.source().map((a:any)=>a.status)).toEqual(["idle",qaColor]);
  };
  check("Done","done");
  expect(tabs.reads).toHaveLength(1);
  qa.display_status="idle";tabs.seenRevision++;
  check("Idle","idle");
  expect(tabs.reads).toHaveLength(2);
  qa.status="waiting_input";tabs.revision++;
  check("Waiting for input","blocked");
  expect(dev.status).toBe("done");
});

test("an unverified recycled address keeps its native pane even in the same workspace", () => {
  const {side,state,spaces,tabs,theme,calls,cx} = sheetRows();
  state.grouped = true;
  state.native.push({address:"t1",space:"s2",space_name:"Second",tab:"tab1",pane:"p1",status:"working",seq:1,
    program:{name:"Codex",agent:true,icon:"codex.svg"}});
  spaces[1].tabs.push({id:"tab1",name:"Code",named:true});
  const team = {id:"a",space:"s1",name:"One",project:"/one",roles:[
    {member:"dev",terminal:"t3",owner:"owner-3",status:"done"},
    {member:"qa",terminal:"t4",owner:"owner-4",status:"waiting_permission"}]};
  tabs.teams.set("s1",[team]);
  tabs.teams.set("s2",[{id:"b",space:"s2",name:"Two",project:"/two",roles:[
    {member:"lead",terminal:"t1",owner:"owner-1",status:"done"},
    {member:"dev",terminal:"t5",owner:"owner-5",status:"working"}]}]);
  const agents = side.agents;
  const source=agents.source();
  expect(source.map((a:any) => a.role?.terminal ?? a.address)).toEqual(["t3","t4","t1","t1","t5"]);
  expect(new Set(source.map((a:any)=>a.address)).size).toBe(source.length);
  const rows = agents.rows(theme,false);
  expect(rows.map((r:any) => r.id)).toEqual([
    "agent-section-space-s1","agent-team-s1-a","agent-role-s1-a-dev","agent-role-s1-a-qa",
    "agent-section-space-s2","agent-t1","agent-team-s2-b","agent-role-s2-b-lead","agent-role-s2-b-dev",
  ]);
  expect(rows[3].childrenList.at(-1).bg).toBe("blocked");
  expect(state.orders.at(-1)).toEqual(["t1"]);
  rows[5].on_click({},cx);
  rows[8].on_click({},cx);
  expect(calls[0]).toEqual({op:"pane.focus",pane:"p1"});
  expect(calls[1]).toMatchObject({op:"tab.new",space:"s2",props:{team_target:{member:"dev",terminal:"t5",owner:"owner-5"}}});
  rows[0].on_click({},cx);
  expect(agents.rows(theme,false).map((r:any) => r.id)).toEqual([
    "agent-section-space-s1","agent-section-space-s2","agent-t1","agent-team-s2-b","agent-role-s2-b-lead","agent-role-s2-b-dev",
  ]);
  expect(agents.rows(theme,true)).toHaveLength(5);
  state.grouped = false;
  expect(agents.rows(theme,false)[0].id).toBe("agent-section-status-blocked");
});

test("workspace agent teams fold independently and open activity or the selected role without inventing terminal parents",()=>{
  const {side,state,tabs,theme,calls,cx,saved}=sheetRows();
  state.grouped=true;
  const team=(id:string)=>({id,space:"s1",name:"联调",project:"/repo",roles:[
    {member:"dev",display_name:"开发",terminal:id+"1",owner:id+"-dev",status:"working"},
    {member:"qa",display_name:"测试",terminal:id+"2",owner:id+"-qa",status:"waiting_permission"},
  ]});
  tabs.teams.set("s1",[team("a"),team("b")]);
  tabs.views.push({active:true,page:"team",id:"a",space:"s1",project:"/repo",terminal:"a2"});
  const rows=()=>side.agents.rows(theme,false);
  const ids=()=>rows().map((r:any)=>r.id);
  const [section,parent,dev,qa,second]=rows();
  expect(ids()).toEqual(["agent-section-space-s1","agent-team-s1-a","agent-role-s1-a-dev","agent-role-s1-a-qa",
    "agent-team-s1-b","agent-role-s1-b-dev","agent-role-s1-b-qa"]);
  section.on_click({},cx);
  expect(rows()).toHaveLength(1);
  expect(rows()[0].childrenList.at(-2).bg).toBe(theme.blocked+"26");
  rows()[0].on_click({},cx);
  const [toggle,feed]=parent.childrenList;
  expectSheetButton(toggle,tr("Collapse roles")+" · 联调");
  expectSheetButton(feed,tr("Open team activity")+" · 联调 · "+tr("Needs approval"));
  expect(feed.childrenList[2].childrenList).toEqual(["2"]);
  expect(feed.childrenList.at(-1).bg).toBe("blocked");
  expect(feed.aria_selected).toBeFalse();
  expect(Object.hasOwn(parent,"hover")).toBeTrue();
  expect(Object.hasOwn(feed,"hover")).toBeFalse();
  expectSheetButton(qa,"Project · 联调 · 测试 · @qa · "+tr("Needs approval"));
  expect(qa.bg).toBe("selected");
  expect(dev.pl).toBeGreaterThan(8);
  expect(second.childrenList[1].aria_selected).toBeFalse();
  toggle.on_click({},cx);
  expect(calls).toEqual([]);
  expect(ids()).toEqual([section.id,parent.id,second.id,"agent-role-s1-b-dev","agent-role-s1-b-qa"]);
  const [expand,foldedFeed]=rows()[1].childrenList;
  expectSheetButton(expand,tr("Expand roles")+" · 联调");
  expect(foldedFeed.aria_selected).toBeTrue();
  expect(rows()[1].bg).toBe("selected");
  expect(Object.hasOwn(foldedFeed,"bg")).toBeFalse();
  expect(Object.hasOwn(foldedFeed,"hover")).toBeFalse();
  expect(foldedFeed.childrenList.at(-1).bg).toBe("blocked");
  foldedFeed.on_click({},cx);
  tabs.views[0].terminal=null;
  expand.on_click({},cx);
  expect(rows()[1].childrenList[1].aria_selected).toBeTrue();
  rows()[3].on_click({},cx);
  const target={op:"tab.new",space:"s1",mod:"herdr-team",name:"联调",
    props:{page:"team",space:"s1",team:"a",project:"/repo"}};
  expect(calls).toEqual([
    {...target,props:{...target.props,team_target:"feed"}},
    {...target,props:{...target.props,team_target:{member:"qa",terminal:"a2",owner:"a-qa"}}},
  ]);
  expect(saved.has("helpers.folded")).toBeFalse();
  expect(side.agents.source().every((a:any)=>!a.parent)).toBeTrue();
  expect(state.orders.flat()).toEqual([]);
  state.grouped=false;
  expect(ids()).toEqual(["agent-section-status-blocked",parent.id,"agent-role-s1-a-qa","agent-role-s1-a-dev",
    second.id,"agent-role-s1-b-qa","agent-role-s1-b-dev"]);
});

// Exercise the header triggers and the same popup/overlay callbacks the mod
// renders, including the bridge between the sidebar and the dialog's VM.
function sidebarElement(node:any,id:string):any {
  if (!node || typeof node !== "object") return;
  if (node.id === id) return node;
  for (const child of node.childrenList ?? []) {
    const hit = sidebarElement(child,id);
    if (hit) return hit;
  }
  if (Object.hasOwn(node,"content")) return sidebarElement(node.content,id);
}

function sheetActions(f:ReturnType<typeof sheetRows>) {
  const {side,theme,cx} = f;
  const spaces = () => side.spaceList(theme,false,false,160);
  const agents = () => side.agentList(theme,false);
  const click = (node:any,id:string) => sidebarElement(node,id).on_click({},cx);
  const menu = (id:string) => {
    const render = id === "sheet-agent-fold" ? agents : spaces;
    click(render(),id);
    const popup = sidebarElement(render(),"sheet-side-menu");
    expect(popup).toBeDefined();
    return popup;
  };
  const open = () => {
    click(spaces(),"sheet-categories");
    return f.popup("categories");
  };
  const choose = (dialog:any,id:string) => click(dialog.render(theme),id);
  return {spaces,agents,click,menu,open,choose};
}

function workspaceFilterRows(menu:any) {
  return menu.childrenList.map((_:unknown,i:number)=>sidebarElement(menu,"menu-item-"+i));
}

test("workspace headers filter whole team, agent and command branches by pane identity and retain selection",()=>{
  const f = sheetRows();
  const {side,sharedData,spaces,tabs,list,calls,cx,draw} = f;
  const a = sheetActions(f);
  const header = a.spaces();
  expectSheetButton(sidebarElement(header,"sheet-filter"),"Filter sessions");
  expectSheetButton(sidebarElement(header,"sheet-space-fold"),"Expand or collapse workspace sessions");
  expectSheetButton(sidebarElement(header,"sheet-categories"),"Workspace categories");
  expectSheetButton(sidebarElement(header,"sheet-new-space"),"New space");
  expect(draw(44,true)).toHaveLength(2);
  spaces[0].tabs = ["team","shell","agent","mod"].map(id=>({id,name:"Same",named:true,active:id==="agent"}));
  spaces[0].active = true;
  tabs.teams.set("s1",[{id:"ta",space:"s1",project:"/repo",name:"Same",roles:[{member:"dev",status:"ready"}]}]);
  tabs.views = [{page:"team",space:"s1",id:"ta",project:"/repo",tab:"team"}];
  tabs.revision++;
  tabs.panes = [{tab:"team",mod:"herdr-team"},{tab:"shell",mod:"files"},{tab:"shell",terminal:"t2"},
    {tab:"agent",terminal:"t3"},{tab:"agent",terminal:"t4",program:{agent:true,name:"Agent"}},{tab:"mod",mod:"editor"}];
  const ids = () => draw().map((r:any) => Object.hasOwn(r,"id") ? r.id : r.childrenList[1].id);
  expect(ids()).toEqual(["space-s1","space-team-s1-ta","space-role-s1-ta-dev","space-tab-shell","space-tab-agent","space-tab-mod","space-s2"]);
  const filter = () => sidebarElement(a.spaces(),"sheet-side-menu");
  const selected = () => workspaceFilterRows(filter()).map((r:any) => r.aria_selected);
  const first = a.menu("sheet-filter");
  expect(workspaceFilterRows(first).map((r:any) => r.accessibility_label)).toEqual(["All","Teams","Agent sessions","Command lines","Show categories"]);
  expect(selected()).toEqual([true,true,true,true,true]);
  expect(first.childrenList[0].tooltip).toBe("Clear all");
  first.on_key_down({key:"down"},cx);
  first.on_key_down({key:"enter"},cx);
  expect(selected()).toEqual([false,false,true,true,true]);
  expect(filter().childrenList[0].childrenList.at(-1).childrenList[0].path).toEndWith("/minus.svg");
  expect(ids()).toEqual(["space-s1","space-tab-shell","space-tab-agent","space-s2"]);
  expect(list.activeAt).toBe(2);
  a.click(filter(),"menu-item-3");
  expect(ids()).toEqual(["space-s1","space-tab-agent","space-s2"]);
  expect(list.activeAt).toBe(1);
  a.click(filter(),"menu-item-1");
  expect(selected()).toEqual([false,true,true,false,true]);
  expect(ids()).toEqual(["space-s1","space-team-s1-ta","space-role-s1-ta-dev","space-tab-agent","space-s2"]);
  filter().on_key_down({key:"space"},cx);
  expect(selected()).toEqual([false,false,true,false,true]);
  expect(filter().childrenList[0].tooltip).toBe("Select all");
  a.click(filter(),"menu-item-0");
  expect(ids()).toHaveLength(7);
  a.click(filter(),"menu-item-0");
  expect(selected()).toEqual([false,false,false,false,true]);
  expect(ids()).toEqual(["space-s1","space-s2"]);
  expect(list.activeAt).toBe(0);
  a.click(filter(),"menu-item-3");
  filter().on_key_down({key:"escape"},cx);
  expect(side.dropdown).toBeNull();
  expect(ids()).toEqual(["space-s1","space-tab-shell","space-s2"]);
  const restored = sheetRows(false,sharedData);
  const restoredActions = sheetActions(restored);
  expect(sidebarElement(restoredActions.spaces(),"sheet-filter").aria_selected).toBeTrue();
  expect(workspaceFilterRows(restoredActions.menu("sheet-filter")).map((r:any)=>r.aria_selected)).toEqual([false,false,false,true,true]);
  expect(calls).toEqual([]);
});

test("legacy single filters remain selected and upgrade to multiple types at the first change",()=>{
  for (const [legacy,expected] of [
    ["all",[true,true,true,true]],["teams",[false,true,false,false]],["commands",[false,false,false,true]],
    ["agents",[false,false,true,false]],["other",[true,true,true,true]],[[],[false,false,false,false]],
  ] as const) {
    const f = sheetRows();
    f.sharedData.set("cn.workspace.filter",legacy);
    const a = sheetActions(f);
    const menu = a.menu("sheet-filter");
    expect(workspaceFilterRows(menu).map((row:any) => row.aria_selected)).toEqual([...expected,true]);
    expect(f.sharedData.get("cn.workspace.filter")).toEqual(legacy);
    if (legacy === "teams") {
      a.click(menu,"menu-item-2");
      expect(f.sharedData.get("cn.workspace.filter")).toEqual(["teams","agents"]);
    }
  }
});

test("both fold menus keep keyboard actions and show text without leading glyphs",()=>{
  for (const id of ["sheet-space-fold","sheet-agent-fold"]) {
    const f = sheetRows();
    const menu = sheetActions(f).menu(id);
    expect(menu.childrenList.map((row:any)=>row.tooltip)).toEqual(["Expand all","Collapse all"]);
    for (const row of menu.childrenList) {
      expect(row.childrenList).toHaveLength(1);
      expect(row.childrenList[0].childrenList).toEqual([row.tooltip]);
    }
    menu.on_key_down({key:"enter"},f.cx);
    expect(f.side.dropdown).toBeNull();
  }
});

test("fold all keeps workspaces visible and expands through folded categories, machines and roles",()=>{
  const f = sheetRows();
  const a = sheetActions(f);
  const {list,spaces,tabs,saved,draw,calls} = f;
  spaces[1].tabs = [{id:"terminal"}];
  tabs.teams.set("s1",[{id:"a",space:"s1",project:"/repo",name:"Team",roles:[{member:"qa",status:"idle"}]}]);
  expect(draw()).toHaveLength(5);
  const menu = () => a.menu("sheet-space-fold");
  a.click(menu(),"menu-item-1");
  expect(draw().map((r:any)=>r.id)).toEqual(["space-s1","space-s2"]);
  expect(sheetRows(false,new Map(),saved).list.tree.foldedTeams.size).toBe(2);
  list.folded.add("remote");list.tree.foldedRoles.add("a");list.tree.categories.folded.add("group");
  a.click(menu(),"menu-item-0");
  expect(draw()).toHaveLength(5);
  for (const key of ["machines.folded","teams.folded","roles.folded","categories.folded"])
    expect(saved.get(key)).toBe("[]");
  expect(calls).toEqual([]);
});

test("agent fold menu affects status and workspace groups, nested teams and helpers without reordering or focusing",()=>{
  for (const grouped of [true,false]) {
    const f = sheetRows();
    const a = sheetActions(f);
    const {side,state,tabs,calls,saved} = f;
    side.agents.persist = true;
    state.grouped = grouped;
    state.native.push({address:"t9",space:"s1",space_name:"Project",tab:"tab9",pane:"p9",title:"Same",
      status:"idle",seq:1,program:{name:"Codex",agent:true,icon:"codex.svg"}});
    state.terminals.push({address:"t10",state:"live",parent:"t9",status:"idle",name:"helper"});
    tabs.teams.set("s1",[{id:"a",space:"s1",project:"/repo",name:"Same",
      roles:["qa","dev"].map(member=>({member,status:"idle"}))}]);
    const menu = () => a.menu("sheet-agent-fold");
    const ids = () => sidebarElement(a.agents(),"sheet-agents").childrenList.map((r:any)=>r.id);
    const section = grouped ? "agent-section-space-s1" : "agent-section-status-idle";
    expectSheetButton(sidebarElement(a.agents(),"sheet-agent-fold"),"Expand or collapse agent groups");
    const original = ids();
    expect(original).toHaveLength(6);
    a.click(menu(),"menu-item-1");
    expect(ids()).toEqual([section]);
    expect(JSON.parse(saved.get("helpers.folded")!)).toEqual({t9:true});
    a.click(a.agents(),section);
    expect(ids()).toEqual([section,"agent-t9","agent-team-s1-a"]);
    a.click(menu(),"menu-item-0");
    expect(ids()).toEqual(original);
    expect(state.orders.every(order=>order.join() === "t9")).toBeTrue();
    expect(calls).toEqual([]);
  }
});

test("category manager groups stable workspace IDs, assigns from context, persists and deletes without closing sessions",()=>{
  const f = sheetRows();
  const a = sheetActions(f);
  const {sharedData,saved,spaces,theme,calls,draw,cx,list} = f;
  Object.assign(spaces[0],{name:"Project",folder:"/same",active:true,tabs:[{id:"original",active:true}]});
  Object.assign(spaces[1],{name:"Project",folder:"/same"});
  const key = (id:string) => JSON.stringify([null,id]);
  const category = () => sharedData.get("cn.workspace.categories");
  const first = a.open();
  first.name.set_value("  ");
  a.choose(first,"category-save");
  expect(first.error).toBeTruthy();
  first.name.set_value("Backend");
  a.choose(first,"category-space-"+key("s2"));
  a.choose(first,"category-save");
  const id = category()[0].id;
  expect(category()).toEqual([{id,name:"Backend",members:[key("s2")]}]);
  const ids = () => draw().map((r:any)=>r.id);
  const header = "sheet-category-"+key(id);
  expect(ids()).toEqual([header,"space-s2","sheet-category-"+key(""),"space-s1","space-tab-original"]);
  expect(list.activeAt).toBe(4);
  a.click(a.spaces(),header);
  expect(ids()).not.toContain("space-s2");
  const restored = sheetRows(false,sharedData,saved);
  expect(restored.draw().map((r:any)=>r.id)).toEqual([header,"sheet-category-"+key(""),"space-s1"]);
  a.click(a.spaces(),header);
  const second = a.open();
  a.choose(second,"category-new");
  second.name.set_value("backend");
  a.choose(second,"category-save");
  expect(second.error).toBeTruthy();
  second.name.set_value("Frontend");
  a.choose(second,"category-space-"+key("s2"));
  a.choose(second,"category-save");
  expect(category().map((c:any)=>c.members)).toEqual([[],[key("s2")]]);
  const s1 = sidebarElement(a.spaces(),"space-s1");
  s1.on_mouse_down_right({},cx);
  const menu = f.popup();
  expectSheetButton(sidebarElement(menu.render(theme),"menu-item-1"),"Set category…");
  a.click(menu.render(theme),"menu-item-1");
  a.choose(f.popup("assign"),"category-item-"+id);
  expect(category().map((c:any)=>c.members)).toEqual([[key("s1")],[key("s2")]]);
  expect(ids().slice(0,3)).toEqual([header,"space-s1","space-tab-original"]);
  const edit = () => {const dialog = a.open(); a.choose(dialog,"category-item-"+id); return dialog;};
  const cancel = edit();
  cancel.name.set_value("Ignore");
  a.choose(cancel,"category-cancel");
  expect(category()[0].name).toBe("Backend");
  const rename = edit();
  rename.name.set_value("Renamed");
  a.choose(rename,"category-save");
  expect(category()[0]).toEqual({id,name:"Renamed",members:[key("s1")]});
  const remove = edit();
  a.choose(remove,"category-delete");
  expect(category()).toHaveLength(2);
  a.choose(remove,"category-confirm");
  expect(category()).toHaveLength(1);
  expect(ids().slice(-3)).toEqual(["sheet-category-"+key(""),"space-s1","space-tab-original"]);
  expect(calls).toEqual([]);
});

test("workspace category edits refuse stale writes and preserve hidden IDs",()=>{
  const f = sheetRows();
  const a = sheetActions(f);
  const {sharedData} = f;
  const key = (machine:string|null,id:string) => JSON.stringify([machine,id]);
  const group = {id:"one",name:"One",members:[key(null,"s1"),key("offline","offline/s3")]};
  sharedData.set("cn.workspace.categories",[group]);
  const edit = () => {
    const dialog = a.open();
    a.choose(dialog,"category-item-one");
    return dialog;
  };
  const current = edit();
  current.name.set_value("Current");
  a.choose(current,"category-save");
  expect(sharedData.get("cn.workspace.categories")).toEqual([{...group,name:"Current"}]);
  const stale = edit();
  stale.name.set_value("Stale");
  sharedData.set("cn.workspace.categories",[{...group,name:"From another window"}]);
  a.choose(stale,"category-save");
  expect(stale.error).toBeTruthy();
  expect(sharedData.get("cn.workspace.categories")).toEqual([{...group,name:"From another window"}]);
});

test("dragging a workspace across category rows and headers preserves all of its sessions and stays on the same machine",()=>{
  const f = sheetRows();
  const {spaces,sharedData,saved,cx,calls,list} = f;
  const a = sheetActions(f);
  const key = (id:string,machine:string|null=null) => JSON.stringify([machine,id]);
  const header = (id:string,machine:string|null=null) => "sheet-category-"+key(id,machine);
  Object.assign(spaces[0],{name:"Project",folder:"/same",tabs:[{id:"original",active:true}],active:true});
  Object.assign(spaces[1],{name:"Project",folder:"/same"});
  spaces.push({id:"lab/s1",machine:"lab",name:"Project",folder:"/same",tabs:[]});
  list.shown.add("lab/s1");
  const original = structuredClone(spaces);
  const groups = "cn.workspace.categories";
  sharedData.set(groups,[
    {id:"one",name:"One",members:[key("s1"),key("lab/s1","lab")]},
    {id:"two",name:"Two",members:[key("s2")]},
    {id:"empty",name:"Empty",members:[]},
  ]);
  const row = (id:string) => sidebarElement(a.spaces(),id);
  const members = () => sharedData.get(groups).map((c:any)=>c.members);
  const drag = (from:string,to:string) => {
    row("space-"+from).on_mouse_down_left({},cx);
    row(to).on_mouse_move({pressed_button:"left"},cx);
    row(to).on_mouse_up({},cx);
    expect(list.pressed).toBeNull();
    expect(list.over).toBeNull();
  };
  expect(row(header("empty")).tooltip).toContain("Empty");
  expect(row(header(""))).toBeDefined();
  drag("s1","space-s2");
  expect(members()).toEqual([[key("lab/s1","lab")],[key("s2"),key("s1")],[]]);
  drag("s1",header("empty"));
  expect(members()).toEqual([[key("lab/s1","lab")],[key("s2")],[key("s1")]]);
  drag("s1",header(""));
  expect(members()).toEqual([[key("lab/s1","lab")],[key("s2")],[]]);
  a.click(a.spaces(),header("two"));
  expect(row("space-s2")).toBeUndefined();
  drag("s1",header("two"));
  expect(members()).toEqual([[key("lab/s1","lab")],[key("s2"),key("s1")],[]]);
  expect(row("space-s2")).toBeDefined();
  expect(saved.get("categories.folded")).toBe("[]");
  drag("s1",header("one","lab"));
  drag("s1","space-lab/s1");
  expect(members()).toEqual([[key("lab/s1","lab")],[key("s2"),key("s1")],[]]);
  drag("lab/s1",header("empty","lab"));
  expect(members()).toEqual([[],[key("s2"),key("s1")],[key("lab/s1","lab")]]);
  expect(spaces).toEqual(original);
  expect(calls).toEqual([]);
  expect(row("space-tab-original").aria_selected).toBeTrue();
  const restored = sheetRows(false,sharedData,saved);
  expect(restored.draw().map((r:any)=>r.id)).toEqual([header("one"),header("two"),"space-s1","space-s2",header("empty"),header("")]);
  drag("s1","space-s2");
  expect(calls).toEqual([{op:"space.move",id:"s1",index:2}]);
});

test("stale drag targets and cancelled drags cannot change categories or invoke Core moves",()=>{
  const f = sheetRows();
  const {sharedData,cx,calls,side,spaces} = f;
  const a = sheetActions(f);
  const key = (id:string) => JSON.stringify([null,id]);
  const groups = "cn.workspace.categories";
  const initial = [{id:"one",name:"One",members:[key("s1")]},{id:"two",name:"Two",members:[key("s2")]}];
  for (const mode of ["cancel","deleted","moved","source","target"]) {
    sharedData.set(groups,structuredClone(initial));
    const panel = a.spaces();
    const first = sidebarElement(panel,"space-s1");
    const to = sidebarElement(panel,mode === "deleted" ? "sheet-category-"+key("two") : "space-s2");
    first.on_mouse_down_left({},cx);
    to.on_mouse_move({pressed_button:"left"},cx);
    if (mode === "cancel") side.cancelSpaceDrag(cx);
    if (mode === "deleted") sharedData.set(groups,[initial[0]]);
    if (mode === "moved") sharedData.set(groups,[{...initial[0],members:[]},initial[1]]);
    const before = structuredClone(sharedData.get(groups));
    const hidden = mode === "source" ? spaces.shift() : mode === "target" ? spaces.pop() : undefined;
    to.on_mouse_up({},cx);
    if (hidden) mode === "source" ? spaces.unshift(hidden) : spaces.push(hidden);
    expect(sharedData.get(groups)).toEqual(before);
    expect(calls).toEqual([]);
  }
});

test("category assignment separates the workspace and path with full keyboard and hover details",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const {theme,spaces,cx,sharedData}=f;
  sharedData.set("cn.workspace.categories",[{id:"dev",name:"开发",members:[]}]);
  const name="目录切换验证".repeat(18), folder="/projects/"+"长目录 with spaces/".repeat(18)+"原项目";
  Object.assign(spaces[0],{name,folder});
  const open=()=>{
    sidebarElement(a.spaces(),"space-s1").on_mouse_down_right({},cx);
    a.click(f.popup().render(theme),"menu-item-1");
    return sidebarElement(f.popup("assign").render(theme),"category-target");
  };
  const summary=open();
  expect(summary).toBeDefined();
  expect(summary.tooltip).toBe(name+"\n"+folder);
  expect(summary.accessibility_label).toBe(summary.tooltip);
  expect(summary.tab_index).toBe(0);
  expect(Object.hasOwn(summary,"focus")).toBeTrue();
  expect(Object.hasOwn(summary,"flex_none")).toBeTrue();
  expect(summary.childrenList.map((line:any)=>line.childrenList)).toEqual([[name],[folder]]);
  for (const line of summary.childrenList) {
    expect(Object.hasOwn(line,"truncate")).toBeTrue();
    expect(Object.hasOwn(line,"flex_none")).toBeTrue();
    expect(line.min_w).toBe(0);
    expect(parseInt(line.line_height)).toBeGreaterThan(line.text_size);
  }
  expect(Object.hasOwn(summary.childrenList[1],"text_ellipsis_middle")).toBeTrue();
  const edit=a.open();
  a.choose(edit,"category-item-dev");
  const row=sidebarElement(edit.render(theme),'category-space-[null,"s1"]');
  expect(row.tooltip).toContain(folder);
  expect(Object.hasOwn(row.childrenList[1].childrenList[1],"text_ellipsis_middle")).toBeTrue();
  spaces[0].folder="";
  const folderless=open();
  expect(folderless.childrenList).toHaveLength(1);
  expect(folderless.tooltip).toBe(name);
});

function categoryDeleteFixture(statuses:string[],count=1) {
  const f=sheetRows();
  const spaces=Array.from({length:count},(_,i)=>({
    id:"s"+i, name:"项目".repeat(40), folder:"/projects/"+"very long path/".repeat(18)+i,
    machine:i%2?"test-host":null, tabs:2, terminals:3,
    teams:[{id:"team"+i,name:"同名小队",project:"/previous/"+i,shells:i,
      roles:statuses.map((status,j)=>({member:"dev-"+i+"-"+j,status}))}]
  }));
  const snapshot={name:"工作区分类".repeat(12),spaces};
  f.overlays.push({props:{categoryDelete:snapshot}});
  const dialog=f.popup("batch");
  const draw=()=>dialog.render(f.theme);
  const control=(name:string)=>sidebarElement(draw(),"category-delete-"+name);
  const click=(node:any)=>node.on_click({},f.cx);
  return {f,dialog,snapshot,draw,control,click};
}

test("batch deletion reviews every workspace, team, extra shell and member before one host commit",()=>{
  const {f,control,click,snapshot}=categoryDeleteFixture(["idle","done","failed","exited","offline","closed"],20);
  const list=control("list");
  expect(list.max_h).toBeGreaterThan(0);
  expect(list.max_h).toBeLessThanOrEqual(300);
  expect(Object.hasOwn(list,"overflow_y_scrollbar")).toBeTrue();
  expect(list.childrenList).toHaveLength(20);
  for(const i of [0,19]){
    const {name,folder,machine}=snapshot.spaces[i];
    const space=sidebarElement(list,"category-delete-space-"+i);
    expect(space.tab_index).toBe(0);
    expect(space.tooltip).toContain(name);
    expect(space.tooltip).toContain(folder);
    expect(space.tooltip).toContain(machine ?? tr("This computer"));
    expect(space.tooltip).toContain("2");
    expect(space.tooltip).toContain("3");
    const team=sidebarElement(list,"category-delete-team-"+i+"-0");
    expect(team.tooltip).toContain("同名小队");
    expect(team.tooltip).toContain("/previous/"+i);
    expect(team.tooltip).toContain(String(i));
    expect(sidebarElement(list,"category-delete-role-"+i+"-0-5").tooltip).toContain("@dev-"+i+"-5");
  }
  expect(control("idle")).toBeUndefined();
  const ok=control("confirm");
  expect(ok.disabled).toBeFalse();
  click(ok); click(ok); click(control("cancel"));
  expect(f.calls).toEqual([{op:"category_commit",confirm_idle:false}]);
  expect(f.state.closed).toEqual([]);
});

test("batch deletion needs an explicit idle check for unreported roles, and cancelling expires the review",()=>{
  const {f,control,click}=categoryDeleteFixture(["idle","unreported"]);
  const before=control("confirm");
  expect(before.disabled).toBeTrue();
  click(before);
  const idle=control("idle");
  expect(idle.tab_index).toBe(0);
  expect(idle.tooltip).toBe(idle.accessibility_label);
  expect(idle.aria_selected).toBeFalse();
  click(idle);
  const enabled=control("confirm");
  expect(enabled.disabled).toBeFalse();
  expect(control("idle").aria_selected).toBeTrue();
  click(control("idle")); click(enabled);
  expect(f.calls).toEqual([]);
  click(control("idle")); click(control("confirm"));
  expect(f.calls).toEqual([{op:"category_commit",confirm_idle:true}]);
  for (const escape of [true,false]){
    const cancel=categoryDeleteFixture(["done"]);
    const old=cancel.control("confirm");
    if (escape) cancel.draw().on_key_down({key:"escape"},cancel.f.cx);
    else cancel.click(cancel.control("cancel"));
    cancel.click(old);
    expect(cancel.f.calls).toEqual([]);
    expect(cancel.f.state.closed).toEqual(["batch"]);
  }
});

test("one busy, unrecognized or transitional role blocks the entire category deletion",()=>{
  for(const status of ["working","waiting_permission","busy","ready","stopping","disconnected","unknown",""]){
    const {f,dialog,control,click}=categoryDeleteFixture(["unreported","idle",status]);
    expect(control("confirm").disabled).toBeTrue();
    expect(control("blocked")).toBeDefined();
    click(control("confirm"));
    dialog.confirm(f.cx);
    expect(f.calls).toEqual([]);
    expect(f.state.closed).toEqual([]);
  }
});

test("a rejected batch commit stays read-only until the user dismisses the dialog",()=>{
  const {f,control,click}=categoryDeleteFixture(["idle"]);
  let attempts=0;
  f.calls.push=()=>{attempts++;throw Error("Stale review");};
  const ok=control("confirm");
  click(ok);
  expect(control("confirm").disabled).toBeTrue();
  click(ok);
  expect(attempts).toBe(1);
  expect(f.state.closed).toEqual([]);
  click(control("cancel"));
  expect(f.state.closed).toEqual(["batch"]);
});

test("all category headings use one folder glyph, right-click edits the exact category and keyboard deletion keeps workspaces",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const {draw,sharedData,theme,cx,calls,popup}=f;
  const pref="cn.workspace.categories";
  const groups=[{id:"one",name:"Dev",members:[JSON.stringify([null,"s2"])]},{id:"empty",name:"Other",members:[]}];
  sharedData.set(pref,groups);
  const header=(id:string)=>draw().find((r:any)=>r.id==="sheet-category-"+JSON.stringify([null,id]));
  for (const id of ["one","empty",""]) {
    const row=header(id);
    expect(row.childrenList[0].path).toEndWith("/folder.svg");
    expect(row.tooltip).toBeTruthy();
    expect(Object.hasOwn(row,"on_mouse_down_right")).toBe(!!id);
  }
  header("one").on_click({},cx);
  expect(header("one").childrenList[0].path).toEndWith("/folder.svg");
  header("empty").on_mouse_down_right({},cx);
  const edit=popup().render(theme);
  for (const [i,caption] of ["Edit category","Delete category","Delete category and all workspaces…"].entries()) {
    const row=sidebarElement(edit,"menu-item-"+i);
    expect(row.accessibility_label).toBe(caption);
    expect(row.tooltip).toBeTruthy();
  }
  a.click(edit,"menu-item-0");
  const form=popup("edit");
  expect(form.name.value()).toBe("Other");
  form.name.set_value("Release");
  a.choose(form,"category-save");
  expect(sharedData.get(pref)[1].name).toBe("Release");
  const remove=()=>{
    header("one").on_key_down({keystroke:"shift-f10"},cx);
    const menu=popup().render(theme);
    menu.on_key_down({key:"down"},cx);
    menu.on_key_down({key:"enter"},cx);
    return popup("only");
  };
  const cancel=remove();
  a.choose(cancel,"category-cancel");
  expect(sharedData.get(pref)).toHaveLength(2);
  a.choose(remove(),"category-confirm");
  expect(sharedData.get(pref).map((c:any)=>c.id)).toEqual(["empty"]);
  expect(draw().map((r:any)=>r.id)).toContain("space-s2");
  expect(calls).toEqual([]);
});

test("bulk category action requests a native review once without modifying the list or blindly dispatching space.close",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const {draw,sharedData,theme,cx,calls,popup}=f;
  const pref="cn.workspace.categories";
  const group={id:"one",name:"QA",members:[JSON.stringify([null,"s2"])]};
  sharedData.set(pref,[group]);
  const open=()=>{draw()[0].on_mouse_down_right({},cx);return popup().render(theme);};
  const menu=open();
  a.click(menu,"menu-item-2");a.click(menu,"menu-item-1");
  expect(calls).toEqual([{op:"category_review"}]);
  expect(sharedData.get(pref)).toEqual([group]);
  const old=open();
  sharedData.set(pref,[{...group,members:[]}]);
  a.click(old,"menu-item-2");
  expect(calls).toHaveLength(2);
  expect(calls[1]).toMatchObject({op:"notify"});
});

function categoryDragFixture() {
  const f=sheetRows(), a=sheetActions(f);
  const {cx,spaces,list,sharedData}=f;
  const key=(id:string,machine:string|null=null)=>JSON.stringify([machine,id]);
  const header=(id:string,machine:string|null=null)=>"sheet-category-"+key(id,machine);
  const pref="cn.workspace.categories";
  const one={id:"one",name:"One",members:[key("s1"),key("lab/s1","lab")]};
  const two={id:"two",name:"Two",members:[key("s2")]};
  const empty={id:"empty",name:"Empty",members:[]};
  sharedData.set(pref,structuredClone([one,empty,two]));
  Object.assign(spaces[0],{active:true,tabs:[{id:"original",active:true}]});
  spaces.push({id:"lab/s1",machine:"lab",name:"Remote",tabs:[]});
  list.shown.add("lab/s1");
  const row=(id:string)=>sidebarElement(a.spaces(),id);
  const drag=(from:string,to:string,beforeRelease?:()=>void)=>{
    row(from).on_mouse_down_left({},cx);
    row(to).on_mouse_move({pressed_button:"left"},cx);
    beforeRelease?.();
    row(to).on_mouse_up({},cx);
    expect(list.pressed).toBeNull();
    expect(list.over).toBeNull();
  };
  const localRows=()=>{
    const ids=f.draw().map((r:any)=>r.id);
    return ids.slice(ids.indexOf("machine-local")+1,ids.indexOf("machine-lab"));
  };
  return {f,a,key,header,pref,one,two,empty,row,drag,localRows};
}

test("category drag reorders folded and empty headings at the destination index without moving sessions",()=>{
  const {f,a,key,header,pref,one,two,empty,row,drag}=categoryDragFixture();
  const {spaces,sharedData,saved,calls}=f;
  const original=structuredClone(spaces);
  a.click(a.spaces(),header("one"));
  expect(row("space-s1")).toBeUndefined();
  drag(header("one"),header("two"));
  expect(sharedData.get(pref)).toEqual([empty,two,one]);
  drag(header("one"),header("empty"));
  expect(sharedData.get(pref)).toEqual([one,empty,two]);
  drag(header("empty"),header("two"));
  expect(sharedData.get(pref)).toEqual([one,two,empty]);
  const restored=sheetRows(false,sharedData,saved);
  expect(restored.draw().map((r:any)=>r.id)).toEqual([header("one"),header("two"),"space-s2",header("empty"),header("")]);
  a.click(a.spaces(),header("one"));
  expect(row("space-tab-original").aria_selected).toBeTrue();
  drag("space-s1",header("empty"));
  expect(sharedData.get(pref)).toEqual([
    {...one,members:[key("lab/s1","lab")]},two,{...empty,members:[key("s1")]}]);
  expect(spaces).toEqual(original);
  expect(calls).toEqual([]);
  expect(f.overlays).toEqual([]);
});

test("Uncategorized sorts first, middle and last, without becoming editable or owning workspace data",()=>{
  const {f,header,pref,one,two,empty,row,drag,localRows}=categoryDragFixture();
  const {sharedData,calls,overlays,saved}=f;
  const names=()=>localRows().filter((id:string)=>id.startsWith("sheet-category-"));
  const order=(...ids:string[])=>ids.map(id=>header(id));
  const {spaces}=f;
  const original=structuredClone(spaces);
  expect(row(header("")).tooltip).toContain(tr("Drag onto another category to reorder."));
  drag(header(""),header("one"));
  expect(names()).toEqual(order("","one","empty","two"));
  drag(header(""),header("empty"));
  expect(names()).toEqual(order("one","empty","","two"));
  expect(sharedData.get(pref)).toEqual([one,empty,two]);
  expect(Object.hasOwn(row(header("")),"on_mouse_down_right")).toBeFalse();
  expect(sharedData.get("cn.workspace.selectedCategory")).toBeUndefined();
  expect(saved.has("categories.folded")).toBeFalse();
  expect(spaces).toEqual(original);
  expect(calls).toEqual([]);
  expect(overlays).toEqual([]);
  // Recreate the sheet using only its persisted settings.
  const restored=sheetRows(false,structuredClone(sharedData),new Map(saved));
  expect(restored.draw().map((r:any)=>r.id).filter((id:string)=>id.startsWith("sheet-category-")))
    .toEqual(order("one","empty","","two"));
  const a=sheetActions(restored);
  sidebarElement(a.spaces(),"space-s1").on_mouse_down_right({},restored.cx);
  a.click(restored.popup().render(restored.theme),"menu-item-1");
  const assign=restored.popup("assign");
  expect(sidebarElement(assign.render(restored.theme),"category-choices").childrenList.map((r:any)=>r.id))
    .toEqual(["category-item-one","category-item-empty","category-unset","category-item-two"]);
  a.choose(assign,"category-unset");
  expect(restored.sharedData.get(pref)).toEqual([{...one,members:[one.members[1]]},empty,two]);
  const manager=a.open().render(restored.theme);
  expect(sidebarElement(manager,"category-unset")).toBeUndefined();
});

test("Uncategorized accepts categories and same-machine workspaces at its new position, including when empty",()=>{
  const {f,a,key,header,pref,one,two,empty,row,drag,localRows}=categoryDragFixture();
  for (const w of f.spaces) w.name="Same";
  const original=structuredClone(f.spaces);
  drag(header("one"),header(""));
  expect(f.sharedData.get(pref)).toEqual([empty,two,one]);
  expect(localRows()).toEqual([header("empty"),header("two"),"space-s2",header(""),header("one"),"space-s1","space-tab-original"]);
  drag(header(""),header("one"));
  expect(localRows().at(-1)).toBe(header(""));
  drag(header("","lab"),header("empty","lab"));
  expect(localRows()[0]).toBe(header(""));
  drag("space-lab/s1",header(""));
  expect(f.sharedData.get(pref)).toEqual([empty,two,one]);
  drag("space-s1",header(""));
  expect(f.sharedData.get(pref)).toEqual([empty,two,{...one,members:[key("lab/s1","lab")]}]);
  expect(localRows().slice(0,3)).toEqual([header(""),"space-s1","space-tab-original"]);
  a.click(a.spaces(),header(""));
  expect(row("space-s1")).toBeUndefined();
  drag(header(""),header("empty"));
  expect(row("space-s1")).toBeUndefined();
  expect(row(header("")).aria_selected).toBeTrue();
  expect(f.spaces).toEqual(original);
  expect(f.calls).toEqual([]);
});

test("Uncategorized keeps its neighbors through category deletion and creation, even with a single custom category",()=>{
  const {f,a,header,pref,two,empty,drag,localRows}=categoryDragFixture();
  drag(header(""),header("two"));
  const headings=()=>localRows().filter((id:string)=>id.startsWith("sheet-category-"));
  f.sharedData.set(pref,[empty,two]);
  expect(headings()).toEqual([header("empty"),header(""),header("two")]);
  f.sharedData.set(pref,[two]);
  expect(headings()).toEqual([header(""),header("two")]);
  drag(header(""),header("two"));
  expect(headings()).toEqual([header("two"),header("")]);
  drag(header(""),header("two"));
  const form=a.open();a.choose(form,"category-new");form.name.set_value("New");a.choose(form,"category-save");
  const created=f.sharedData.get(pref).at(-1);
  expect(headings()).toEqual([header(""),header("two"),header(created.id)]);
  expect(f.sharedData.get(pref)).toEqual([two,created]);
  expect(f.calls).toEqual([]);
});

test("category drag ignores workspace rows, cross-machine drops, cancellation and stale order without writing",()=>{
  const {f,a,header,pref,one,two,empty,drag,localRows}=categoryDragFixture();
  const {calls,cx,sharedData}=f;
  const first=header("one"),last=header("two");
  const initial=sharedData.get(pref);
  drag(header(""),header("two","lab"));
  drag(header(""),"space-s2");
  drag(header(""),header(""));
  drag(header(""),first,()=>a.spaces().on_window_mouse_move({pressed_button:null},cx));
  drag(first,first);
  drag(first,"space-s2");
  drag(first,header("two","lab"));
  drag(first,last,()=>a.spaces().on_window_mouse_move({pressed_button:null},cx));
  drag(first,last,()=>sidebarElement(a.spaces(),"sheet-spaces").on_mouse_up({},cx));
  expect(sharedData.get(pref)).toBe(initial);
  expect(localRows().at(-1)).toBe(header(""));
  expect(initial).toEqual([one,empty,two]);
  // A move in another sheet may change only the virtual heading position.
  drag(first,last,()=>sharedData.set("cn.workspace.beforeUncategorized",[]));
  expect(sharedData.get(pref)).toBe(initial);
  expect(localRows()[0]).toBe(header(""));
  const changed=[empty,one,two];
  drag(first,last,()=>sharedData.set(pref,changed));
  expect(sharedData.get(pref)).toBe(changed);
  expect(changed).toEqual([empty,one,two]);
  expect(calls).toEqual([]);
});

test("category drag preserves concurrent edits when the order is still current",()=>{
  const {f,header,pref,one,two,empty,drag}=categoryDragFixture();
  const edited={...empty,name:"Renamed",members:two.members};
  const moved={...two,members:[]};
  drag(header("two"),header("one"),()=>f.sharedData.set(pref,[one,edited,moved]));
  expect(f.sharedData.get(pref)).toEqual([moved,one,edited]);
  expect(f.calls).toEqual([]);
});

test("Show categories toggles folded workspaces immediately and persists independently of session type filters",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const {spaces,sharedData,saved,tabs}=f;
  const key=(id:string)=>JSON.stringify([null,id]);
  const header=(id:string)=>"sheet-category-"+key(id);
  const pref="cn.workspace.categories";
  const groups=[
    {id:"two",name:"Two",members:[key("s2")]},
    {id:"empty",name:"Empty",members:[]},
    {id:"one",name:"One",members:[key("s1")]},
  ];
  sharedData.set(pref,structuredClone(groups));
  spaces[0].tabs=[{id:"shell"},{id:"agent"}];
  tabs.panes=[{tab:"shell",terminal:"t1"},{tab:"agent",terminal:"t2",program:{agent:true,name:"Agent"}}];
  const ids=(fixture:ReturnType<typeof sheetRows>)=>fixture.draw().map((r:any)=>r.id);
  const grouped=[header("two"),"space-s2",header("empty"),header("one"),header("")];
  a.click(a.spaces(),header("one"));
  expect(ids(f)).toEqual(grouped);
  const folded=saved.get("categories.folded");
  const menu=()=>sidebarElement(a.spaces(),"sheet-side-menu");
  const selected=()=>workspaceFilterRows(menu()).map((r:any)=>r.aria_selected);
  const initial=a.menu("sheet-filter");
  const show=sidebarElement(initial,"menu-item-4");
  expect(show.accessibility_label).toBe("Show categories");
  expect(show.tooltip).toBeTruthy();
  expect(show.aria_selected).toBeTrue();
  a.click(initial,"menu-item-4");
  expect(selected()).toEqual([true,true,true,true,false]);
  expect(ids(f)).toEqual(["space-s1","space-tab-shell","space-tab-agent","space-s2"]);
  a.click(menu(),"menu-item-0");
  expect(selected()).toEqual([false,false,false,false,false]);
  expect(ids(f)).toEqual(["space-s1","space-s2"]);
  a.click(menu(),"menu-item-3");
  expect(selected()).toEqual([false,false,false,true,false]);
  expect(ids(f)).toEqual(["space-s1","space-tab-shell","space-s2"]);
  const restored=sheetRows(false,sharedData,saved), b=sheetActions(restored);
  restored.spaces[0].tabs=spaces[0].tabs;
  restored.tabs.panes=tabs.panes;
  expect(ids(restored)).toEqual(["space-s1","space-tab-shell","space-s2"]);
  const row=(id:string)=>sidebarElement(b.spaces(),id);
  row("space-s1").on_mouse_down_left({},restored.cx);
  row("space-s2").on_mouse_move({pressed_button:"left"},restored.cx);
  row("space-s2").on_mouse_up({},restored.cx);
  expect(restored.calls).toEqual([{op:"space.move",id:"s1",index:2}]);
  expect(sharedData.get(pref)).toEqual(groups);
  const toggle=sidebarElement(b.menu("sheet-filter"),"menu-item-4");
  expect(toggle.aria_selected).toBeFalse();
  toggle.on_key_down({key:"space"},restored.cx);
  expect(row("menu-item-4").aria_selected).toBeTrue();
  expect(ids(restored)).toEqual(grouped);
  expect(ids(sheetRows(false,sharedData,saved))).toEqual(grouped);
  expect(sharedData.get("cn.workspace.filter")).toEqual(["commands"]);
  expect(sharedData.get(pref)).toEqual(groups);
  expect(saved.get("categories.folded")).toEqual(folded);
  b.click(b.spaces(),header("one"));
  expect(ids(restored)).toContain("space-tab-shell");
  expect(ids(restored)).not.toContain("space-tab-agent");
});

test("issue 4 category creation exposes all workspaces and keeps the last keyboard choice visible",()=>{
  const f=sheetRows(), a=sheetActions(f);
  f.spaces.splice(0,2,...Array.from({length:70},(_,i)=>({id:"s"+i,name:"Same",folder:"/dev/"+i,tabs:[]})));
  const dialog=a.open();
  dialog.name.set_value("Group");
  const key=(i:number)=>"category-space-"+JSON.stringify([null,"s"+i]);
  f.state.height=420;
  f.state.zoom=1.25;
  const panel=dialog.render(f.theme);
  for (let i=0;i<70;i++) expect(sidebarElement(panel,key(i))).toBeDefined();
  const list=sidebarElement(panel,"category-choices");
  expect(list.track_scroll).toBe(dialog.scroll);
  expect(list.mode).toBe("always");
  expect(list.h).toBeGreaterThanOrEqual(54);
  expect(list.h).toBeLessThan(110);
  expect(Object.hasOwn(sidebarElement(list,key(69)),"flex_none")).toBeTrue();
  const row=(i:number)=>sidebarElement(dialog.render(f.theme),key(i));
  row(0).on_key_down({key:"end"},f.cx);
  expect(dialog.scroll.calls.at(-1)).toBe(69);
  expect(row(69).track_focus).toBe(dialog.rowFocus);
  row(69).on_key_down({key:"up"},f.cx);
  expect(dialog.scroll.calls.at(-1)).toBe(68);
  row(68).on_key_down({key:"down"},f.cx);
  const last=row(69);
  last.on_key_down({key:"space"},f.cx);
  expect(row(69).aria_selected).toBeTrue();
  a.choose(dialog,"category-save");
  expect(f.sharedData.get("cn.workspace.categories")[0].members).toEqual([JSON.stringify([null,"s69"])]);
  expect(f.sharedData.get("cn.workspace.selectedCategory").id).toBe(f.sharedData.get("cn.workspace.categories")[0].id);
});

test("issue 4 selecting a category before the workspace plus opens creation in that category",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const id="dev";
  f.sharedData.set("cn.workspace.categories",[{id,name:"Dev",members:[]}]);
  a.click(a.spaces(),"sheet-category-"+JSON.stringify([null,id]));
  expect(f.sharedData.get("cn.workspace.selectedCategory")).toEqual({id,machine:null});
  expect(sidebarElement(a.spaces(),"sheet-new-space").tooltip).toContain("Dev");
  a.click(a.spaces(),"sheet-new-space");
  expect(f.calls).toEqual([{op:"space.new",machine:""}]);
});

test("category selection tracks the exact machine, ignores stale clicks and clears when hidden",()=>{
  const {f,a,key,header,pref,row}=categoryDragFixture();
  const picked="cn.workspace.selectedCategory";
  a.click(a.spaces(),header("empty","lab"));
  expect(row(header("empty","lab")).aria_selected).toBeTrue();
  expect(row(header("empty")).aria_selected).toBeFalse();
  const old=row("sheet-new-space");
  old.on_click({},f.cx);
  expect(f.calls).toEqual([{op:"space.new",machine:"lab"}]);
  a.click(a.spaces(),header("two"));
  old.on_click({},f.cx);
  expect(f.calls).toHaveLength(1);
  expect(row("space-s2")).toBeUndefined();
  f.sharedData.get(pref)[2].members.push(key("new"));
  f.spaces.push({id:"new",name:"Second",tabs:[]});
  f.list.shown.add("new");
  f.sharedData.set(picked,{id:"two",machine:null,created:"new"});
  expect(row("space-new")).toBeDefined();
  expect(row("space-s2")).toBeDefined();
  a.click(a.spaces(),header(""));
  expect(f.sharedData.get(picked)).toEqual({machine:null,id:""});
  a.click(a.spaces(),header("empty"));
  a.click(a.menu("sheet-filter"),"menu-item-4");
  expect(f.sharedData.get(picked)).toBeNull();
  expect(row("sheet-new-space").tooltip).toBe("New space");
  row("sheet-new-space").on_click({},f.cx);
  expect(f.calls.at(-1)).toEqual({op:"space.new"});
});

test("an empty project list still exposes its saved categories as creation targets",()=>{
  const f=sheetRows(),a=sheetActions(f);
  f.spaces.splice(0);
  f.sharedData.set("cn.workspace.categories",[{id:"first",name:"First",members:[]}]);
  a.click(a.spaces(),'sheet-category-[null,"first"]');
  expect(sidebarElement(a.spaces(),"sheet-new-space").tooltip).toContain("First");
  a.click(a.spaces(),"sheet-new-space");
  expect(f.calls).toEqual([{op:"space.new",machine:""}]);
});

test("disabled teams hide templates, roles and filter choices without hiding detached sessions",()=>{
  const f=sheetRows(), a=sheetActions(f);
  const {side,theme,state,tabs,draw,cx,calls,spaces,sharedData}=f;
  const role={member:"dev",terminal:"t1",owner:"owner",verified_terminal:true,status:"idle"};
  spaces[0].tabs=[{id:"cli",name:"CLI"}];
  tabs.panes=[{tab:"cli",pane:"p1",terminal:"t1",program:{agent:true}}];
  tabs.teams.set("s1",[{id:"tm",space:"s1",name:"Team",project:"/demo",roles:[role]}]);
  state.native.push({space:"s1",space_name:"Project",address:"t1",tab:"cli",pane:"p1",
    title:"Dev",status:"idle",seq:1,program:{agent:true,name:"Codex"}});
  sharedData.set("cn.workspace.filter",["teams"]);
  const oldNew=sidebarElement(draw()[0],"space-team-new-s1");
  const templates=sidebarElement(side.footer(theme,false),"sheet-templates");
  expect(side.agents.source()[0].role.member).toBe("dev");
  state.teamsEnabled=false;
  oldNew.on_click({},cx);templates.on_click({},cx);
  expect(calls).toHaveLength(0);
  for (const rail of [true,false]) expect(side.footer(theme,rail).childrenList.map((b:any)=>b.id)).toEqual(["sheet-settings"]);
  expect(sidebarElement(draw()[0],"space-team-new-s1")).toBeUndefined();
  expect(sidebarElement(draw()[0],"space-tab-new-s1")).toBeDefined();
  expect(draw()[1].id).toBe("space-tab-cli");
  expect(side.agents.source().map((r:any)=>r.address)).toEqual(["t1"]);
  const rows=workspaceFilterRows(a.menu("sheet-filter"));
  expect(rows.map((r:any)=>r.accessibility_label)).toEqual(["All","Agent sessions","Command lines","Show categories"]);
  rows[0].on_click({},cx);
  expect(draw()).toHaveLength(2);
  expect(sharedData.get("cn.workspace.filter")).toEqual(["teams"]);
  state.teamsEnabled=true;
  tabs.revision++;
  tabs.teams.set("s1",[]);
  expect(side.agents.source().map((r:any)=>r.address)).toEqual(["t1"]);
  expect(sidebarElement(draw()[0],"space-team-new-s1")).toBeDefined();
});

test("disabled teams invalidate a previously reviewed category deletion",()=>{
  const {f,control,click}=categoryDeleteFixture(["idle"],1);
  const old=control("confirm");
  f.state.teamsEnabled=false;
  click(old);
  expect(f.calls).toHaveLength(0);
  expect(control("confirm")).toBeUndefined();
  click(control("cancel"));
  expect(f.state.closed).toEqual(["batch"]);
});
