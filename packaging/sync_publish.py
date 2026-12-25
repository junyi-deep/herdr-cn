"""Promote a tested upstream tree from a clean checkout of the original main.

Never check out or import the candidate in a job with write permission.
Only the two explicit dispatches can start downstream GitHub Actions runs.
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import time
import tomllib
from urllib.parse import urlencode

import ci_native
import upstream
from release import REPO
from verify_release import require

MAIN = "refs/heads/main"
ORIGIN = f"https://github.com/{REPO}.git"
VERSION = r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}"
SHA = "[a-f0-9]{40}"


def git(*args):
    return subprocess.check_output(["git", *args], timeout=120).decode().strip()


def api(path, data=None):
    cmd = ["gh", "api", "--hostname", "github.com", "-H", "X-GitHub-Api-Version: 2026-03-10",
           f"repos/{REPO}/{path}"]
    if data is not None:
        cmd.extend(["-X", "POST", "--input", "-"])
    return json.loads(subprocess.check_output(cmd, input=json.dumps(data).encode() if data else None,
                                              timeout=60))


def emit(**data):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as f:
        for key, value in data.items():
            print(f"{key}={value}", file=f)


def context():
    env = os.environ
    base = env["GITHUB_SHA"]
    require(env["GITHUB_REPOSITORY"] == REPO and env["GITHUB_REF"] == MAIN
            and env["GITHUB_WORKFLOW_REF"] == f"{REPO}/.github/workflows/sync.yml@{MAIN}"
            and env["GITHUB_EVENT_NAME"] in ("schedule", "workflow_dispatch")
            and env["SYNC_ENABLED"] == "true", "Only an enabled main sync can write")
    require(re.fullmatch(SHA, base) and git("rev-parse", "HEAD") == base
            and not git("status", "--porcelain"), "Expected a clean checkout of the original main")
    return base


def refs():
    out = git("ls-remote", ORIGIN, MAIN, "refs/tags/main", "refs/tags/v*", "refs/heads/v*")
    return {ref: sha for sha, ref in (line.split() for line in out.splitlines())}


def current(expected, previous, version, *, tagged=False):
    """Pause rather than release across a concurrent manual version or draft."""
    base_tag = f"v{previous}"
    tag = f"v{version}"
    ref = "refs/tags/" + tag
    remote = refs()
    require(remote.get(MAIN) == expected and "refs/tags/main" not in remote,
            "main changed or is ambiguous")
    require(re.fullmatch(VERSION, previous) and re.fullmatch(VERSION, version), "Invalid version")
    stable = [name[11:] for name in remote if re.fullmatch("refs/tags/v" + VERSION, name)]
    require(stable and max(stable, key=upstream.version_key) == (version if tagged else previous),
            "Unexpected latest tag. Check the last release before continuing")
    if version != previous:
        major, minor, patch = upstream.version_key(previous)
        require(version == f"{major}.{minor}.{patch + 1}", "Only one patch increment is allowed")
        require(f"refs/heads/{tag}" not in remote, "Ambiguous branch and tag")
        if tagged:
            require(remote.get(ref + "^{}") == expected, "Tag does not point to the tested main")
        else:
            require(ref not in remote, "Tag already exists")
    latest = api("releases/latest")
    require(latest["tag_name"] == base_tag and not latest["draft"] and not latest["prerelease"],
            "Current product version has not been released yet")
    if version != previous:
        require(not any(r["tag_name"] == tag for r in api("releases?per_page=100")),
                "Release or draft exists. Inspect the existing release run")


def check_sources(rev):
    """Check both moving heads and the immutable binary pins immediately before writing."""
    pins = json.loads(git("show", rev + ":upstream.json"))
    core = pins["core"]
    for name in ("app", "core"):
        url = f"https://github.com/herdrdev/herdr-{name}.git"
        remote = git("ls-remote", url, "HEAD", "refs/tags/v*")
        tip, release, _ = upstream.refs(remote, pins[name]["version"])
        require(tip == pins[name]["commit"], f"Upstream {name} advanced. Run a fresh sync")
        if name == "core":
            require(release == core["release_commit"], "Core tag moved")
    manifest = upstream.core_manifest()
    require(manifest["version"] == core["version"], "Latest Core version changed")
    generation = re.search(r"pub const GENERATION: u64 = (\d+);", git("show", rev + ":src/hc.rs"))
    require(generation and int(generation[1]) == manifest["generation"], "Core generation changed")
    targets = json.loads(git("show", rev + ":packaging/targets.json"))
    for product, platform in upstream.PLATFORMS.items():
        target = targets[product]
        asset = manifest["targets"][platform]
        require(asset["sha256"] == target["sha256"] and asset["url"] ==
                f'{upstream.CORE_URL}/{core["version"]}/{target["core_archive"]}',
                "Official Core asset changed")


def push(sha, ref):
    # The token is supplied to the credential helper via GH_TOKEN, never in a
    # URL, checkout, process argument or persistent Git configuration.
    git("-c", "credential.helper=", "-c", "credential.helper=!gh auth git-credential",
        "push", "--no-follow-tags", ORIGIN, sha + ":" + ref)


def integrate(base, previous, version, tree, kind, report):
    require(kind in ("track", "release") and (kind == "track") == (previous == version),
            "Unexpected promotion type")
    require(re.fullmatch(SHA, tree) and tree != git("rev-parse", "HEAD^{tree}"), "Invalid candidate")
    require((report / "cn-base.txt").read_text().strip() == base, "Mismatched patch base")
    # This operation only populates the Git index. The trusted scripts in
    # the working tree and the workflow itself remain at GITHUB_SHA.
    git("apply", "--cached", "--whitespace=nowarn", str(report / "candidate.patch"))
    require(git("write-tree") == tree, "The patch is not the tree tested on both platforms")
    require(tomllib.loads(git("show", "HEAD:Cargo.toml"))["package"]["version"] == previous
            and tomllib.loads(git("show", ":Cargo.toml"))["package"]["version"] == version,
            "Product version does not match the inspected candidate")
    if kind == "track":
        require(git("diff", "--cached", "--name-only", "HEAD") == "upstream.json",
                "Tracking cannot change packaged sources")
        message = "Track upstream Herdr Core development without changing the bundled release"
    else:
        message = f"Sync upstream Herdr for CN v{version}"
    sha = git("commit-tree", tree, "-p", base, "-m", message)
    check_sources(sha)
    # A failed job may have lost the push response. A retry with the same
    # inspection timestamp must reproduce the exact commit before resuming.
    if refs().get(MAIN) == sha:
        current(sha, previous, version)
    else:
        current(base, previous, version)
        push(sha, MAIN)
    require(refs()[MAIN] == sha, "main changed after push")
    emit(sha=sha)
    upstream.summarize(f"- 已同步 `{sha}`。" + ("仅更新 Core 跟踪记录，本轮不发包。" if kind == "track" else ""))


def number(value):
    require(re.fullmatch("[1-9][0-9]*", value), "Invalid workflow identifier")
    return int(value)


def check_caches(receipts):
    # A cache-save warning can leave a valid receipt but no bytes to sign.
    # The signer still checks the actual manifest and every binary on restore.
    require(set(receipts) == set(upstream.PLATFORMS), "Expected both native receipts")
    for key, _ in receipts.values():
        query = urlencode(dict(ref=MAIN, key=key))
        entries = api("actions/caches?" + query)["actions_caches"]
        require(any(c["ref"] == MAIN and c["key"] == key and c["size_in_bytes"] > 0
                    for c in entries), "Missing native cache. Re-run all jobs of the matching CI")


def tag_main(base, sha, previous, version, tree, ci_id, attempt):
    require(previous != version, "Tracking commits must not be tagged")
    git("fetch", "--no-tags", "--depth=2", ORIGIN, MAIN)
    require(git("rev-parse", "FETCH_HEAD") == sha and git("rev-parse", sha + "^") == base
            and git("rev-parse", sha + "^{tree}") == tree, "Commit does not match the tested candidate")
    check_sources(sha)
    check_caches(ci_native.verify_dispatch(sha, number(ci_id), number(attempt)))
    name = "v" + version
    ref = "refs/tags/" + name
    git("tag", "-a", name, sha, "-m", f"Herdr CN {name}")
    annotated = git("rev-parse", ref)
    if refs().get(ref) == annotated:
        current(sha, previous, version, tagged=True)
    else:
        current(sha, previous, version)
        push(annotated, ref)
    require(refs().get(ref + "^{}") == sha, "Wrong tag target")


def validate_run(run, workflow, branch, sha, run_id):
    require(run["id"] == run_id and run["event"] == "workflow_dispatch"
            and run["path"] == f".github/workflows/{workflow}.yml"
            and run["head_sha"] == sha and run["head_branch"] == branch
            and run["repository"]["full_name"] == run["head_repository"]["full_name"] == REPO
            and run["repository"]["id"] == run["head_repository"]["id"], "Wrong workflow origin")


def dispatch(workflow, sha, previous, version):
    require(workflow in ("ci", "release") and version != previous, "Unexpected workflow")
    release = workflow == "release"
    branch = "v" + version if release else "main"
    path = f"actions/workflows/{workflow}.yml"
    inputs = {"sync_sha": sha}
    if release:
        inputs.update(ci_run_id=str(number(os.environ["CI_RUN_ID"])),
                      ci_attempt=str(number(os.environ["CI_ATTEMPT"])))
    # Never repeat a dispatch whose response was lost. A retry attaches to
    # the existing run. Failed runs are retried explicitly in GitHub Actions.
    query = urlencode(dict(event="workflow_dispatch", head_sha=sha, branch=branch, per_page=10))
    runs = api(f"{path}/runs?{query}")["workflow_runs"]
    if runs:
        run_id = max(r["id"] for r in runs)
    else:
        current(sha, previous, version, tagged=release)
        result = api(path + "/dispatches", {"ref": branch, "inputs": inputs})
        run_id = result["workflow_run_id"]
    require(type(run_id) is int and run_id > 0, "Missing workflow run ID")
    url = f"https://github.com/{REPO}/actions/runs/{run_id}"
    upstream.summarize(f"- [{workflow} · {sha[:10]}]({url})")
    print(url, flush=True)
    return run_id


def wait(workflow, sha, version, run_id):
    branch = "main" if workflow == "ci" else "v" + version
    deadline = time.monotonic() + 3 * 3600
    failures = 0
    while time.monotonic() < deadline:
        try:
            run = api(f"actions/runs/{run_id}")
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            failures += 1
            if failures >= 5:
                raise
        else:
            failures = 0
            validate_run(run, workflow, branch, sha, run_id)
            if run["status"] == "completed":
                require(run["conclusion"] == "success", f"{workflow} did not pass. Check run {run_id}")
                emit(run_id=run_id, attempt=number(str(run["run_attempt"])))
                return
        time.sleep(30)
    raise TimeoutError(f"Check run {run_id} before continuing")


def main(command):
    base = context()
    env = os.environ
    version, previous = env["SYNC_VERSION"], env["BASE_VERSION"]
    if command == "integrate":
        integrate(base, previous, version, env["SYNC_TREE"], env["SYNC_KIND"],
                  Path(env["RUNNER_TEMP"]) / "upstream")
        return
    sha = env["SYNC_SHA"]
    require(re.fullmatch(SHA, sha), "Invalid main commit")
    if command == "tag":
        tag_main(base, sha, previous, version, env["SYNC_TREE"], env["CI_RUN_ID"], env["CI_ATTEMPT"])
    else:
        wait(command, sha, version, dispatch(command, sha, previous, version))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["integrate", "ci", "tag", "release"])
    main(parser.parse_args().command)
