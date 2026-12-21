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
const sheetSource = (await Promise.all(["portraits","teams","delete-team","rename-team",
  "team-actions","workspace-tree","team-agents","spaces","agents","menus","main"].map(
  name => modSource("sheet-side/"+name+".js")))).join("\n");
const zh = JSON.parse(await readFile(new URL("../defaults/zh-CN.json", import.meta.url), "utf8"));
const tr = (text:string) => zh[text] ?? text;

function sheetRows(letters = false) {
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
  const saved = new Map<string,string>(), calls: unknown[] = [], overlays: unknown[] = [];
  const spaces: any[] = [{ id:"s1", name:"Project", tabs:[] }, { id:"s2", name:"Second", tabs:[] }];
  const tabs = { teams:new Map<string,any[]>(), views:[] as any[], panes:[] as any[], revision:1, seenRevision:0, reads:[] as any[] };
  const state = {native:[] as any[], terminals:[] as any[], orders:[] as string[][], grouped:false,renames:[] as any[],closed:[] as string[]};
  let checking = true;
  let options: any;
  const { SpaceList, AgentList, SheetSide } = new Function(
    "v_flex", "h_flex", "div", "svg", "layoutOptions", "spaces", "checking", "localStorage", "run", "cn", "openOverlay",
    "image", "panes", "agents", "terminals", "focused", "shared", "setAgentOrder", "View",
    "props","closeOverlay","keys","window","InputState","Input","updates",
    sheetSource + "; return { SpaceList, AgentList, SheetSide };")(
    element, element, element, element, () => ({space_marks:letters ? "letter" : "color"}), () => spaces, () => checking,
    { getItem:(k:string) => saved.get(k), setItem:(k:string,v:string) => saved.set(k,v) },
    (op:string, args:any) => calls.push({op,...args}),
    (req:any) => {
      if (req.op === "revision") return req.roles ? tabs.revision+tabs.seenRevision : tabs.revision;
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
    (key:string) => key === "agents.sort" && state.grouped ? "grouped" : null,
    (order:string[]) => state.orders.push(order), class {},
    ()=>options,(id:string)=>state.closed.push(id),()=>[],()=>({platform:"windows"}),
    {new:({value}:{value:string})=>({value:()=>value,set_value:(next:string)=>value=next,
      on(){},focus(){},set_selected_range(){},release(){}})}, {new:element}, () => ({app:{}}),
  );
  const cx = { notify(){}, stop_propagation(){cx.stops++;}, stops:0, focus_handle:()=>({focus(){}}),spawn(){} };
  const list = new SpaceList(cx,true);
  const side = new SheetSide();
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
  return {row, list, calls, overlays, saved, cx, spaces,tabs,draw,state,side,theme,popup,rename};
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
  expect(calls).toEqual(Array(2).fill({op:"mod.open", name:"herdr-cn"}));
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
  expect(remove.childrenList[0].path).toBe("mods/herdr-cn/trash.svg");
  remove.on_mouse_down_left({},cx);
  remove.on_click({},cx);
  expect(cx.stops).toBe(2);
  expect(calls).toEqual([]);
  expect(overlays).toHaveLength(1);
  expect(overlays[0]).not.toHaveProperty("height");
  expect(overlays[0]).toMatchObject({mod:"sheet-side",kind:"dialog",frame:"none",modal:true,
    props:{deleteTeam:{id:"b",space:"s2",name,project:"/two"}}});
  first.childrenList[0].on_click({},cx);
  expect(calls).toEqual([{op:"tab.new",space:"s1",name,mod:"herdr-cn",
    props:{page:"team",space:"s1",team:"a",project:"/one",team_target:"feed"}}]);
  expect(overlays).toHaveLength(1);
  expect(cx.stops).toBe(3);
});

test("arrow navigation from a tab-focused close button executes only the newly highlighted action",()=>{
  const {draw,popup,theme,cx,spaces,calls}=sheetRows();
  spaces[0].tabs=[{id:"t8",name:"Demo"}];
  draw()[1].on_mouse_down_right({},cx);
  const menu=popup();
  const close=menu.render(theme).childrenList[1].childrenList[1];
  let focused=false;
  menu.focus.focus=()=>{focused=true};
  close.on_key_down({key:"up"},cx);
  expect(focused).toBeTrue();
  expect(menu.at).toBe(0);
  menu.render(theme).on_key_down({key:"enter"},cx);
  expect(calls).toEqual([{op:"tab.rename",id:"t8"}]);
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
  closeTab.on_key_down({key:"down"},cx);closeTab.on_key_down({key:"enter"},cx);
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
    expect(overlays.at(-1)).toMatchObject({mod:"herdr-cn",modal:true,kind:"dialog",frame:"none",props:{
      page:"role-action",action,member:"dev",owner:"route3",team:"a",space:"s1",project:"/one"}});
  }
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
  tabs.panes = [{tab:"shell",program:{name:"cmd",icon:"shell.svg",tint:true}},{tab:"create",mod:"herdr-cn"}];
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
  expect(rows[3].childrenList[0].path).toBe("mods/herdr-cn/avatars/cat.svg");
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
  const target = {op:"tab.new",space:"s1",mod:"herdr-cn",name:"联调",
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
      expect(calls.at(-1)).toMatchObject({op:"tab.new",space:"s1",mod:"herdr-cn",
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
  expect(rows[3].childrenList[1].path).toBe("mods/herdr-cn/avatars/fox.svg");
  expect(rows[3].childrenList.at(-1).bg).toBe("idle");
  rows[3].on_click({},cx);
  rows[2].on_click({},cx);
  const target = {op:"tab.new",space:"s1",mod:"herdr-cn",name:"联调",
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
  const target={op:"tab.new",space:"s1",mod:"herdr-cn",name:"联调",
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
