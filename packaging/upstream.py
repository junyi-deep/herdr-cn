"""Prepare an upstream candidate in a disposable checkout, never publish or build Core."""
import argparse
import json
import os
import re
import subprocess
import tomllib
from pathlib import Path

import cn_patches
import sync_core

ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "target/upstream"
CONTRACT = "schema/hc.openrpc.json"
CORE_URL = "https://releases.herdr.dev/core"
PLATFORMS = {"macos-arm64": "macos-aarch64", "windows-amd64": "windows-x86_64"}
# These diffs require a maintainer. They must never disappear from host.patch.
REVIEW = (".github", ".gitmodules", "vendor/ghostty", "AGENTS.md", "packaging",
          "upstream.json", "src/cn_paths.rs", "api/released", "target",
          ":(glob)**/herdr-core/**")
# The automated path cannot review changes to the build, distribution, trust
# roots, or protocol. Keep the full patch available for a maintainer instead.
AUTO_REVIEW = (".cargo", ".gitignore", ".gitattributes", "dist", "distribution",
               "api", "scripts", "licenses", "vendor", "src/bin", "src/cn",
               "src/cn.rs", "src/core_bin.rs", "src/core_bin", "src/hc.rs", "src/update.rs",
               "src/update", "src/mods/cn_bridge.rs", "src/update_notes.rs",
               "src/setup.rs", "crates/herdr-cn-runtime", "crates/herdr-cn-update",
               "cn.just", "justfile", "CHANGELOG.md", "THIRD-PARTY-NOTICES",
               "about.toml", "deny.toml", "rust-toolchain.toml", "rust-toolchain")
BUILD_FILES = {"cargo.toml", "cargo.lock", "build.rs", "package.json", "bun.lock",
               "bun.lockb", "build.zig", "build.zig.zon", "package-lock.json"}


def git(*args):
    return subprocess.check_output(["git", *args])


def summarize(line):
    print(line)
    if os.getenv("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as file:
            print(line, file=file)


def version_key(version):
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError("Expected a stable version")
    return tuple(map(int, version.split(".")))


def refs(remote, version):
    names = {name: sha for sha, name in (line.split() for line in remote.splitlines())}
    tags = [ref.removeprefix("refs/tags/v") for ref in names
            if re.fullmatch(r"refs/tags/v[0-9]+\.[0-9]+\.[0-9]+", ref)]
    tag = f"refs/tags/v{version}"
    return names["HEAD"], names.get(tag + "^{}", names.get(tag)), max(tags, key=version_key)


def compare(name, info):
    if info["repo"] != f"herdrdev/herdr-{name}" or not re.fullmatch("[0-9a-f]{40}", info["commit"]):
        raise ValueError("Unexpected upstream or commit")
    url = f"https://github.com/{info['repo']}.git"
    old = info["commit"]
    version = info["version"]
    tip, release, latest = refs(git("ls-remote", url, "HEAD", "refs/tags/v*").decode(), version)
    depth = 1 if old == tip else 256
    objects = [old, tip]
    if name == "core":
        if release != info["release_commit"]:
            raise SystemExit("Core release tag missing or moved. Review before syncing.")
        objects.append(release)
    git("fetch", "--no-tags", f"--depth={depth}", url, *dict.fromkeys(objects))
    stat = git("diff", "--stat", old, tip).decode()
    change = (f"[`{old[:10]} → {tip[:10]}`](https://github.com/{info['repo']}/compare/{old}...{tip})"
              if old != tip else f"`{tip[:10]}` 无新提交")
    label = release or "untagged"
    summarize(f"- {name} {change} · v{version} (`{label[:10]}`) · 最新正式标签 v{latest}")
    (REPORT / f"{name}.txt").write_text(
        f"{info['repo']}\n{old} -> {tip}\nv{version} = {label}\nLatest tag: v{latest}\n"
        f"{stat or 'No changes'}\n", encoding="utf-8")
    if old != tip and subprocess.run(["git", "merge-base", "--is-ancestor", old, tip]).returncode:
        raise SystemExit(f"Cannot prove {name} ancestry within {depth} commits. Review full history.")
    return old, tip, release


def sensitive_changes(old, tip):
    """Inspect both sides of renames, including file modes, without quoting paths."""
    raw = git("diff", "--no-renames", "--raw", "-z", old, tip)
    records = raw.rstrip(b"\0").split(b"\0") if raw else []
    protected = tuple(p.casefold() for p in (*REVIEW, *AUTO_REVIEW))
    for header, path in zip(records[::2], records[1::2], strict=True):
        before, after = header[1:].split()[:2]
        name = path.decode("utf-8").casefold()
        parts = name.split("/")
        if (before not in (b"000000", b"100644") or after not in (b"000000", b"100644")
                or any(name == p or name.startswith(p + "/") for p in protected)
                or parts[-1] in BUILD_FILES or "herdr-core" in parts
                or any(p.startswith(".") or p in ("__pycache__", "node_modules") for p in parts)
                or name.endswith((".py", ".pyc", ".sh", ".ps1", ".cmd", ".bat", ".exe",
                                  ".dll", ".dylib", ".so", ".pem", ".key", ".pfx", ".p12"))):
            yield path


def trial_merge(old, tip, auto=False):
    patch = git("diff", "--binary", "--full-index", "--no-renames", old, tip)
    (REPORT / "host.patch").write_bytes(patch)
    if not patch:
        return
    review = git("diff", "--name-only", "--no-renames", old, tip, "--", *REVIEW)
    if auto:
        review = b"".join(name + b"\n" for name in sensitive_changes(old, tip))
    (REPORT / "review.txt").write_bytes(review)
    if review:
        raise SystemExit("Review protected paths in review.txt and integrate the complete host.patch")
    result = subprocess.run(["git", "apply", "--3way", "--index"], input=patch,
                            stderr=subprocess.STDOUT, stdout=subprocess.PIPE)
    (REPORT / "merge.log").write_bytes(result.stdout)
    (REPORT / "conflicts.txt").write_bytes(git("diff", "--name-only", "--diff-filter=U"))
    if result.returncode:
        raise SystemExit("Review the conflict report before syncing")


def check_contract(commit):
    current = json.loads(git("show", f"{commit}:{CONTRACT}"))
    available = {item["name"] for item in current["methods"]}
    source = Path("src/hc.rs").read_text(encoding="utf-8")
    uses = re.search(r"pub const USES:.*?=\s*&\[(.*?)\];", source, re.S)
    if not uses:
        raise SystemExit("Cannot determine required RPC methods")
    needed = set(re.findall(r'"([.\w]+)"', uses[1])) | {"server.restart", "server.status"}
    if missing := needed - available:
        raise SystemExit(f"Core {commit} is missing required methods: {sorted(missing)}")


def core_manifest():
    return json.loads(subprocess.check_output([
        "curl", "-q", "--fail", "--silent", "--show-error", "--retry", "2",
        "--max-time", "60", "--proto", "=https", f"{CORE_URL}/latest.json",
    ]))


def pin_core(info, manifest):
    """Only change references. Native packaging verifies each downloaded archive."""
    old, version = info["version"], manifest["version"]
    if version_key(version) < version_key(old):
        raise SystemExit("Refusing Core downgrade")
    host = Path("src/hc.rs").read_text(encoding="utf-8")
    generation = re.search(r"pub const GENERATION: u64 = (\d+);", host)
    if not generation or int(generation[1]) != manifest["generation"]:
        raise SystemExit("Review Core protocol generation")
    path = Path("packaging/targets.json")
    targets = json.loads(path.read_text(encoding="utf-8"))
    for product, platform in PLATFORMS.items():
        asset = manifest["targets"][platform]
        target = targets[product]
        if (asset["url"] != f"{CORE_URL}/{version}/{target['core_archive']}"
                or not re.fullmatch("[0-9a-f]{64}", asset["sha256"])):
            raise SystemExit(f"Invalid Core asset for {product}")
        if old == version and target["sha256"] != asset["sha256"]:
            raise SystemExit(f"Core checksum changed without version bump for {product}")
        target["sha256"] = asset["sha256"]
    pin = Path("src/cn_paths.rs")
    source = pin.read_text(encoding="utf-8")
    previous = f'pub const PIN: &str = "{old}";'
    if source.count(previous) != 1:
        raise SystemExit("Core pin disagrees with upstream.json")
    if old != version:
        path.write_text(json.dumps(targets, indent=2) + "\n", encoding="utf-8", newline="\n")
        pin.write_text(source.replace(previous, f'pub const PIN: &str = "{version}";'),
                       encoding="utf-8", newline="\n")
        git("add", "--", str(path), str(pin))
        info["version"] = version


def main(check_current=False, auto=False):
    os.chdir(ROOT)
    if git("status", "--porcelain").strip() or REPORT.exists():
        raise SystemExit("Use a fresh, clean disposable checkout")
    REPORT.mkdir(parents=True)
    (REPORT / "cn-base.txt").write_bytes(git("rev-parse", "HEAD"))
    lock = Path("upstream.json")
    sources = json.loads(lock.read_text(encoding="utf-8"))
    app, core = sources["app"], sources["core"]
    app_old, app_tip, _ = compare("app", app)
    old, tip, release = compare("core", core)
    (REPORT / "core-schema.diff").write_bytes(git("diff", old, tip, "--", CONTRACT))
    release_diff = git("diff", release, tip, "--", CONTRACT)
    (REPORT / "core-release-schema.diff").write_bytes(release_diff)
    if release_diff:
        summarize("- Core HEAD 与随包版本的 OpenRPC 存在差异，升级前审阅 `core-release-schema.diff`。")
    trial_merge(app_old, app_tip, auto)
    # The worktree now includes the entire candidate. Count only changes to
    # files in that upstream commit, using a separate, disposable Git index.
    count = cn_patches.audit(ROOT, ROOT, app_tip, REPORT / "cn-patches.txt")
    summarize(f"- CN 定制涉及 {count} 个受检查的上游源文件，详见 `cn-patches.txt`。")
    manifest = core_manifest()
    if manifest["version"] != core["version"]:
        version_key(manifest["version"])
        url = f"https://github.com/{core['repo']}.git"
        tag = f"refs/tags/v{manifest['version']}"
        git("fetch", "--no-tags", "--depth=1", url, tag)
        release = git("rev-parse", "FETCH_HEAD^{commit}").decode().strip()
        (REPORT / "core-upgrade-schema.diff").write_bytes(
            git("diff", core["release_commit"], release, "--", CONTRACT))
    for commit in dict.fromkeys([release, tip]):
        check_contract(commit)
    old_release = core["release_commit"]
    pin_core(core, manifest)
    if auto and (old != tip or old_release != release or app_old != app_tip):
        sync_core.check(old_release, release, old, tip, manifest,
                        json.loads(Path("packaging/targets.json").read_text(encoding="utf-8")))
    app_version = tomllib.loads(git("show", f"{app_tip}:Cargo.toml").decode())["package"]["version"]
    app.update(commit=app_tip, version=app_version)
    core.update(commit=tip, release_commit=release)
    if sources != json.loads(lock.read_text(encoding="utf-8")):
        lines = [f'  "{key}": ' + json.dumps(value, separators=(",", ":")) for key, value in sources.items()]
        lock.write_text("{\n" + ",\n".join(lines) + "\n}\n", encoding="utf-8", newline="\n")
        git("add", "--", str(lock))
    candidate = git("diff", "--cached", "--binary", "--full-index", "HEAD")
    if candidate:
        (REPORT / "candidate.patch").write_bytes(candidate)
        summarize("- 已生成完整候选补丁，按 `cn-base.txt` 中的 CN 提交复核。")
        if check_current:
            raise SystemExit("Upstream changes pending. Sync before tagging a new CN version.")
    else:
        summarize("- App 与 Core 引用已是最新，无需试构建。")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check-current", action="store_true")
    mode.add_argument("--auto", action="store_true", help="Additional gates for unattended sync")
    args = parser.parse_args()
    main(args.check_current, args.auto)
