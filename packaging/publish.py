"""Local release coordinator. Only the explicit release command writes remote refs."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode

import package
from release import REPO, release_notes
from verify_release import published, require

MAIN = "refs/heads/main"
TAG = "v" + package.VERSION
TAG_REF = "refs/tags/" + TAG


def git(*args):
    return subprocess.check_output(["git", *args]).decode("utf-8").strip()


def snapshot():
    require(not git("diff", "--name-only", "--ignore-submodules=none")
            and not git("ls-files", "--others", "--exclude-standard"),
            "Stage the exact release changes or commit them. Unstaged/untracked files found.")
    git("diff", "--cached", "--check")
    return git("rev-parse", "HEAD"), git("write-tree")


def remote():
    urls = {f"https://github.com/{REPO}.git", f"https://github.com/{REPO}",
            f"git@github.com:{REPO}.git", f"ssh://git@github.com/{REPO}.git"}
    for flags in ((), ("--push",)):
        require(git("remote", "get-url", *flags, "--all", "origin") in urls,
                "Expected a single origin URL for the release repository")
    require(not git("tag", "--list", TAG), f"Local tag {TAG} already exists")
    refs = {ref: sha for sha, ref in (line.split() for line in
            git("ls-remote", "origin", MAIN, "refs/tags/v*").splitlines())}
    require(TAG_REF not in refs, f"{TAG} already exists. Never move a published tag.")
    versions = [tuple(map(int, hit.groups())) for name in refs
                if (hit := re.fullmatch(r"refs/tags/v(\d+)\.(\d+)\.(\d+)", name))]
    require(not versions or tuple(map(int, package.VERSION.split("."))) > max(versions),
            "Version must increase")
    return refs[MAIN]


def validate():
    package.metadata()
    release_notes(package.VERSION)
    for name in ("herdr.d.ts", "gpui-kit.d.ts"):
        require((Path("api") / name).read_bytes() == (Path("api/released") / name).read_bytes(),
                f"Review the API baseline before release: {name}")
    require(git("rev-parse", ":vendor/ghostty") == package.UPSTREAM["ghostty"]["commit"]
            == git("-C", "vendor/ghostty", "rev-parse", "HEAD"), "Check the pinned Ghostty submodule")
    subprocess.run(["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"],
                   check=True, stdout=subprocess.DEVNULL)


def current_upstream(commit, tree):
    # Never run the upstream merge probe inside a developer's worktree.
    with tempfile.TemporaryDirectory(prefix="hcn-upstream-") as directory:
        dest = Path(directory) / "candidate"
        subprocess.run(["git", "-c", "core.autocrlf=false", "clone", "--quiet", "--no-hardlinks",
                        "--no-checkout", str(package.ROOT), dest], check=True)
        def candidate(*args, **kwargs):
            return subprocess.run(["git", "-c", "core.autocrlf=false", *args], cwd=dest, check=True, **kwargs)
        candidate("checkout", "-q", "--detach", commit)
        if git("rev-parse", commit + "^{tree}") != tree:
            patch = subprocess.check_output(["git", "diff", "--no-ext-diff", "--binary", "--cached", commit])
            candidate("apply", "--index", "-", input=patch)
            candidate("-c", "user.name=Herdr CN", "-c", "user.email=check@invalid.local",
                      "commit", "-q", "--no-gpg-sign", "-m", "Disposable release check")
        actual = candidate("rev-parse", "HEAD^{tree}", stdout=subprocess.PIPE).stdout.decode().strip()
        require(actual == tree, "Disposable checkout differs from the tested tree")
        subprocess.run([sys.executable, "-B", "packaging/upstream.py", "--check-current"],
                       cwd=dest, check=True)


def latest_run(workflow, branch, commit):
    query = urlencode(dict(event="push", head_sha=commit, branch=branch, per_page=10))
    path = f"repos/{REPO}/actions/workflows/{workflow}.yml/runs?{query}"
    data = json.loads(subprocess.check_output(["gh", "api", "--hostname", "github.com", path]))
    runs = data["workflow_runs"]
    if not runs:
        return None
    run = max(runs, key=lambda r: r["id"])
    require(run["path"] == f".github/workflows/{workflow}.yml" and run["event"] == "push"
            and run["head_branch"] == branch and run["head_sha"] == commit
            and run["repository"]["full_name"] == run["head_repository"]["full_name"] == REPO
            and run["repository"]["id"] == run["head_repository"]["id"],
            "Unexpected workflow source")
    return run


def wait(workflow, branch, commit):
    start = time.monotonic()
    previous = None
    while time.monotonic() - start < 9000:
        run = latest_run(workflow, branch, commit)
        if run:
            state = run["id"], run["run_attempt"], run["status"]
            if previous != state:
                print(workflow, run["html_url"], run["status"], flush=True)
                previous = state
            if run["status"] == "completed":
                require(run["conclusion"] == "success", f"{workflow} failed. See {run['html_url']}")
                return
        elif time.monotonic() - start >= 300:
            raise TimeoutError(f"No matching {workflow} push run found")
        time.sleep(15)
    raise TimeoutError(f"Timed out waiting for {workflow}. Inspect Actions before continuing.")


def advance(commit, tree, base):
    def unchanged():
        require(git("symbolic-ref", "HEAD") == MAIN and snapshot() == (commit, tree),
                "Branch, commit or tested files changed. Stop before publishing.")

    unchanged()
    require(remote() == base, "Remote main changed during testing")
    if git("rev-parse", commit + "^{tree}") != tree:
        git("commit", "-m", f"Release Herdr CN {TAG}")
        old, commit = commit, git("rev-parse", "HEAD")
        require(git("rev-parse", "HEAD^") == old and git("rev-parse", "HEAD^{tree}") == tree,
                "Commit differs from the tested candidate")
        unchanged()
    if commit != base:
        git("push", "--no-follow-tags", "origin", f"{commit}:{MAIN}")
    require(remote() == commit, "Remote main differs from candidate")
    wait("ci", "main", commit)
    unchanged()
    require(remote() == commit, "Remote main changed during CI")
    git("tag", "-a", TAG, commit, "-m", f"Herdr CN {TAG}")
    require(git("rev-parse", TAG_REF + "^{commit}") == commit, "Wrong tag target")
    tag_object = git("rev-parse", TAG_REF)
    git("push", "--no-follow-tags", "origin", f"{tag_object}:{TAG_REF}")
    wait("release", TAG, commit)
    unchanged()
    published()


def main(command):
    os.chdir(package.ROOT)
    if command == "verify":
        published()
        return
    if command == "release":
        require(git("symbolic-ref", "HEAD") == MAIN, "Releases require the main branch")
    validate()
    base = remote()
    commit, tree = snapshot()
    git("merge-base", "--is-ancestor", base, commit)
    subprocess.run(["gh", "auth", "status", "--hostname", "github.com"], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    current_upstream(commit, tree)
    subprocess.run([sys.executable, "packaging/local.py", "test"], check=True)
    require(snapshot() == (commit, tree), "Candidate changed during checks")
    if command == "release":
        advance(commit, tree, base)
    else:
        print(f"Release checks passed for {TAG}, tree {tree}. No refs pushed.")


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("command", choices=["check", "release", "verify"])
    try:
        main(cli.parse_args().command)
    except (ValueError, OSError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
