"""Finalize a reviewed upstream patch. Only Git and the standard library run here."""
import argparse
import datetime
import json
import os
import re
import subprocess
import tomllib
from pathlib import Path


REPORT = Path("target/upstream")
PRODUCT = ("Cargo.toml", "Cargo.lock", "CHANGELOG.md", "THIRD-PARTY-NOTICES")
PINS = {"src/cn_paths.rs", "packaging/targets.json"}


def git(*args):
    return subprocess.check_output(["git", *args])


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def version(value):
    require(isinstance(value, str) and re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", value),
            "Expected a stable version")
    return tuple(map(int, value.split(".")))


def check_checkout(base):
    require(not git("rev-parse", "--show-prefix").strip() and git("rev-parse", "HEAD").strip() == base,
            "Candidate belongs to another checkout")
    require(not git("ls-files", "-u") and not git("ls-files", "--others", "--exclude-standard")
            and not git("diff", "--name-only", "--no-ext-diff", "--ignore-submodules=none"),
            "Resolve conflicts or unexpected working tree changes")


def names(*args):
    return set(git("diff", "--no-renames", "--name-only", "-z", *args).decode().split("\0")) - {""}


def check_core(old, new):
    pin = "src/cn_paths.rs"
    before = git("show", "HEAD:" + pin)
    line = 'pub const PIN: &str = "{}";'
    original = line.format(old).encode()
    require(before.count(original) == 1 and
            before.replace(original, line.format(new).encode()) == git("show", ":" + pin),
            "Unexpected Core pin change")
    path = "packaging/targets.json"
    targets = json.loads(git("show", "HEAD:" + path))
    updated = json.loads(git("show", ":" + path))
    for platform in ("macos-arm64", "windows-amd64"):
        digest = updated[platform]["sha256"]
        require(re.fullmatch("[a-f0-9]{64}", digest), "Invalid Core checksum")
        targets[platform]["sha256"] = digest
    require(updated == targets, "Unexpected Core target change")


def classify(old, new, changed):
    app, core = new["app"], new["core"]
    previous, bundled = old["app"], old["core"]
    for before, after in ((previous, app), (bundled, core)):
        require(version(after["version"]) >= version(before["version"]), "Refusing upstream downgrade")
        require(re.fullmatch("[a-f0-9]{40}", after["commit"]), "Invalid upstream commit")
    require(re.fullmatch("[a-f0-9]{40}", core["release_commit"]), "Invalid Core release commit")
    expected = {**old,
                "app": {**previous, "version": app["version"], "commit": app["commit"]},
                "core": {**bundled, "version": core["version"], "commit": core["commit"],
                         "release_commit": core["release_commit"]}}
    require(new == expected, "Unexpected upstream source change")
    app_changed = previous["commit"] != app["commit"]
    upgrade = bundled["version"] != core["version"]
    require(app_changed or app["version"] == previous["version"], "App version without a new commit")
    require(upgrade or core["release_commit"] == bundled["release_commit"], "Moved Core release tag")

    allowed = {"upstream.json"} if new != old else set()
    if app_changed:
        allowed.update(names(previous["commit"], app["commit"]))
        manifest = tomllib.loads(git("show", app["commit"] + ":Cargo.toml").decode())
        require(manifest["package"]["version"] == app["version"], "App version disagrees with source")
    if upgrade:
        require(PINS <= changed, "Incomplete Core upgrade")
        check_core(bundled["version"], core["version"])
        allowed.update(PINS)
    require(changed <= allowed and not changed.intersection(PRODUCT), "Unexpected staged files")
    if app_changed or upgrade:
        return "release"
    return "track" if new != old else "none"


def notes(old, new, target, day):
    app, core = new["app"], new["core"]
    lines = [f"## [{target}] - {day}", "", "### 同步官方更新", ""]
    if app["commit"] != old["app"]["commit"]:
        start, end = old["app"]["commit"], app["commit"]
        url = f"https://github.com/herdrdev/herdr-app/compare/{start}...{end}"
        lines.append(f'- 同步 Herdr App {app["version"]} 主线，包含[从 `{start[:10]}` 到 `{end[:10]}` 的改动]({url})。')
    if core["version"] != old["core"]["version"]:
        lines.append(f'- 随包的官方 Herdr Core 从 {old["core"]["version"]} 升级到 {core["version"]}，'
                     f'对应正式版提交 `{core["release_commit"][:10]}`。')
    else:
        lines.append(f'- 随包继续使用官方 Herdr Core {core["version"]}。')
    return "\n".join(lines) + "\n\n"


def bump(base_version, day, old, new):
    major, minor, patch = version(base_version)
    target = f"{major}.{minor}.{patch + 1}"
    files = {}
    for path in PRODUCT:
        file = Path(path)
        require(not file.is_symlink() and file.is_file(), f"Unexpected product file: {path}")
        source = file.read_bytes()
        require(source == git("show", "HEAD:" + path), f"Unexpected product file: {path}")
        files[path] = source.decode("utf-8")

    # Restrict the edit to the local herdr-app package. Other packages may
    # have precisely the same version, including in the lock file.
    for path, header in (("Cargo.toml", "[package]"), ("Cargo.lock", "[[package]]")):
        source = files[path]
        package = tomllib.loads(source)["package"]
        if path == "Cargo.lock":
            own = [p for p in package if p["name"] == "herdr-app"]
            require(len(own) == 1 and "source" not in own[0], "Ambiguous herdr-app package")
            package = own[0]
        require(package["name"] == "herdr-app" and package["version"] == base_version,
                f"Wrong product version in {path}")
        prefix = header + '\nname = "herdr-app"\nversion = "'
        original = prefix + base_version + '"\n'
        require(source.count(original) == 1, f"Unexpected package declaration in {path}")
        files[path] = source.replace(original, prefix + target + '"\n')
    changelog = files["CHANGELOG.md"]
    title = "# herdr-cn\n\n"
    require(changelog.startswith(title + f"## [{base_version}] - ") and f"## [{target}]" not in changelog,
            "Unexpected changelog heading or duplicate version")
    files["CHANGELOG.md"] = title + notes(old, new, target, day) + changelog[len(title):]
    notices = files["THIRD-PARTY-NOTICES"]
    pattern = r"(?m)^  herdr-app (.*)$"
    require(set(re.findall(pattern, notices)) == {base_version}, "Unexpected product version in notices")
    files["THIRD-PARTY-NOTICES"] = re.sub(pattern, f"  herdr-app {target}", notices)
    for path, text in files.items():
        Path(path).write_bytes(text.encode("utf-8"))
    git("add", "--", *PRODUCT)
    return target


def prepare(day):
    require(datetime.date.fromisoformat(day).isoformat() == day, "Expected YYYY-MM-DD")
    require(not REPORT.parent.is_symlink() and not REPORT.is_symlink(), "Unexpected report directory")
    base_file = REPORT / "cn-base.txt"
    require(not base_file.is_symlink() and base_file.is_file(), "Missing candidate base")
    base = base_file.read_bytes().strip()
    check_checkout(base)
    candidate = REPORT / "candidate.patch"
    diff = ("diff", "--cached", "--binary", "--full-index")
    patch = git(*diff, "HEAD")
    require(not candidate.is_symlink() and
            (candidate.read_bytes() if candidate.exists() else b"") == patch,
            "Index differs from the upstream candidate")
    old = json.loads(git("show", "HEAD:upstream.json"))
    new = json.loads(git("show", ":upstream.json"))
    changed = names("--cached", "HEAD")
    kind = classify(old, new, changed)
    original = tomllib.loads(git("show", "HEAD:Cargo.toml").decode())["package"]["version"]
    version(original)
    target = bump(original, day, old, new) if kind == "release" else original
    check_checkout(base)
    require(names("--cached", "HEAD") == changed.union(PRODUCT if kind == "release" else ()),
            "Unexpected final candidate paths")
    tree = git("write-tree").decode().strip()
    if kind != "none":
        candidate.write_bytes(git(*diff, "--no-renames", "HEAD"))
    return dict(kind=kind, tree=tree, version=target, base_version=original)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--day", required=True)
    try:
        output = prepare(parser.parse_args().day)
    except (ValueError, KeyError, OSError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error
    text = "".join(f"{k}={v}\n" for k, v in output.items())
    if path := os.getenv("GITHUB_OUTPUT"):
        with open(path, "a", encoding="utf-8") as stream:
            stream.write(text)
    else:
        print(text, end="")
    if path := os.getenv("GITHUB_STEP_SUMMARY"):
        with open(path, "a", encoding="utf-8") as stream:
            message = {"none": "无更新，跳过写入和发布", "track": "仅跟踪 Core 开发进度，版本不变",
                       "release": f"准备双平台试构建 v{output['version']}"}[output["kind"]]
            print(f"- {message}。Git 树 `{output['tree']}`。", file=stream)
