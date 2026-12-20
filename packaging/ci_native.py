"""Reuse a successful main build only when GitHub and the native manifest agree.

Caches are transport, never proof of provenance. The independent receipt name
comes from GitHub's public Actions API. No signing key or additional token
permission is needed by the release workflow.
"""
import argparse
import http.client
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time
from urllib.parse import urlencode

import native_bundle
import package
from release import REPO

PREFIX = "cn-native-v1-"
BENCH = "codex/cn-pipeline-benchmark"
PTY = "cn::real_tests::isolated_core_pty"


def get(path):
    conn = http.client.HTTPSConnection("api.github.com", timeout=25)
    try:
        conn.request("GET", f"/repos/{REPO}/actions/{path}", headers={
            "User-Agent": "herdr-cn-build", "Accept": "application/vnd.github+json",
        })
        response = conn.getresponse()
        if response.status in (403, 429) or 500 <= response.status < 600:
            raise ConnectionError(f"Actions API unavailable ({response.status})")
        if response.status != 200:
            raise ValueError(f"Unexpected Actions API status {response.status}")
        body = response.read(2_000_001)
        if len(body) > 2_000_000:
            raise ValueError("Unexpected response size")
        return json.loads(body)
    finally:
        conn.close()


def require(condition, message):
    if not condition:
        raise ValueError(message)


def context(mode):
    """Only a push in our repository may write or select receipts."""
    env = os.environ
    ref = env["GITHUB_REF"]
    expected = {"ci": "ci", "release": "release", "trial": "cn-benchmark", "replay": "cn-benchmark"}[mode]
    branch = f"refs/heads/{BENCH}" if mode in {"trial", "replay"} else "refs/heads/main"
    if mode == "release":
        branch = "refs/tags/v" + package.VERSION
    require(env["GITHUB_REPOSITORY"] == REPO and env["GITHUB_EVENT_NAME"] == "push"
            and ref == branch and env["GITHUB_WORKFLOW_REF"] == f"{REPO}/.github/workflows/{expected}.yml@{ref}",
            "Unexpected workflow origin")
    sha = env["GITHUB_SHA"]
    require(re.fullmatch("[0-9a-f]{40}", sha) and sha == package.metadata()["app_commit"],
            "Checked-out commit differs from the event")
    return sha


def receipt(run, target, digest):
    require(re.fullmatch("[a-f0-9]{64}", digest), "Invalid manifest digest")
    return f"{PREFIX}{run['id']}-{run['run_attempt']}-{target}-{digest}"


class MainPending(ValueError):
    """The matching main run is visible but has not finished."""


def wait_for_main(fetch=get):
    """A simultaneous branch/tag push can start the release before CI finishes."""
    sha = context("release")
    started = time.monotonic()
    while time.monotonic() - started < 7200:
        try:
            lookup(sha, None, fetch=fetch)
            return
        except MainPending:
            # One Linux job waits before allocating the two native signers.
            time.sleep(120)
        except (ConnectionError, TimeoutError):
            time.sleep(120)
    raise TimeoutError("No successful main CI within two hours")


def lookup(sha, target, *, replay=None, fetch=get):
    """Select a single run, never combine artifacts from different attempts."""
    branch = "main" if replay is None else BENCH
    workflow = "ci.yml" if replay is None else "cn-benchmark.yml"
    if replay is None:
        query = urlencode(dict(event="push", branch=branch, head_sha=sha, per_page=10))
        runs = fetch(f"workflows/{workflow}/runs?{query}")["workflow_runs"]
        if not runs:
            if target is None:
                raise MainPending("Waiting for the main push run")
            return None
        run = max(runs, key=lambda r: r["id"])
    else:
        run = fetch(f"runs/{replay}")
        # A queued matrix sibling can leave the whole run "queued" even while
        # this job is executing. Check its completed dependencies independently.
        require(run["id"] == replay and run["status"] in ("queued", "in_progress")
                and run["conclusion"] is None and run["run_attempt"] == int(os.environ["GITHUB_RUN_ATTEMPT"]),
                "Not the current rehearsal attempt")

    require(run["path"] == f".github/workflows/{workflow}" and run["event"] == "push"
            and run["repository"]["full_name"] == run["head_repository"]["full_name"] == REPO
            and run["repository"]["id"] == run["head_repository"]["id"]
            and run["head_branch"] == branch and run["head_sha"] == sha
            and all(type(run[k]) is int and run[k] > 0 for k in ("id", "run_attempt")),
            "CI run provenance mismatch")
    if replay is None:
        if run["status"] in {"queued", "in_progress", "requested", "waiting", "pending"} and run["conclusion"] is None:
            raise MainPending("Main CI has not finished")
        require(run["status"] == "completed" and run["conclusion"] == "success",
                "Latest CI for this commit has not passed")
        if target is None:
            return
    else:
        jobs = fetch(f"runs/{replay}/attempts/{run['run_attempt']}/jobs?per_page=100")
        required = {"full / pipeline-tests", "upstream", *(
            f"full / native ({name}, {runner}, {package.TARGETS[name]['rust']})"
            for name, runner in ((package.MAC, "macos-15"), (package.WIN, "windows-2022"))
        )}
        checks = [job for job in jobs["jobs"] if job["name"] in required]
        require(jobs["total_count"] == len(jobs["jobs"]) and len(checks) == len(required)
                and {j["name"] for j in checks} == required
                and all(j["run_id"] == replay and j["run_attempt"] == run["run_attempt"]
                        and j["head_sha"] == sha and j["status"] == "completed"
                        and j["conclusion"] == "success" for j in checks),
                "Rehearsal prerequisites have not all passed")

    response = fetch(f"runs/{run['id']}/artifacts?per_page=100")
    require(response["total_count"] == len(response["artifacts"]), "Incomplete artifact listing")
    receipts = {}
    start = f"{PREFIX}{run['id']}-{run['run_attempt']}-"
    for artifact in response["artifacts"]:
        name = artifact["name"]
        if not name.startswith(start):
            continue
        producer = artifact["workflow_run"]
        require(producer["repository_id"] == producer["head_repository_id"] == run["repository"]["id"]
                and producer["id"] == run["id"] and producer["head_branch"] == branch
                and producer["head_sha"] == sha, "Artifact origin mismatch")
        product, _, digest = name[len(start):].rpartition("-")
        require(product in package.TARGETS and name == receipt(run, product, digest)
                and product not in receipts, "Invalid or duplicate build receipt")
        require(type(artifact["expired"]) is bool and artifact["size_in_bytes"] > 0,
                "Invalid artifact metadata")
        receipts[product] = None if artifact["expired"] else (name, digest)
    if not all(receipts.get(name) for name in package.TARGETS):
        return None
    return receipts[target]


def output(**values):
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as dest:
        for name, value in values.items():
            print(f"{name}={value}", file=dest)


def select(target, mode):
    sha = context(mode)
    replay = int(os.environ["GITHUB_RUN_ID"]) if mode == "replay" else None
    try:
        result = lookup(sha, target, replay=replay)
    except (ConnectionError, TimeoutError) as exc:
        print(f"{exc}. Rebuild from the checked-out source.")
        result = None
    if result:
        output(key=result[0], digest=result[1])
    elif replay:
        raise RuntimeError("The benchmark must reuse both verified bundles")
    else:
        print("No reusable CI bundle. Run the full native pipeline.")


def restore(target, mode):
    context(mode)
    env = os.environ
    if env.get("EXACT_HIT") == "true":
        require(env["MATCHED_KEY"] == env["EXPECTED_KEY"], "Wrong cache key")
        native_bundle.transfer(target, restore=True, digest=env["MANIFEST_SHA"])
        output(ready="true")
    else:
        require(not env.get("MATCHED_KEY") and not os.path.lexists(package.ROOT / "target/cn-native"),
                "Partial or unexpected cache contents")
        require(mode != "replay", "The benchmark must hit the cache")
        print("Cache evicted. Run the full native pipeline.")


def publish_receipt(target, mode):
    context(mode)
    digest = native_bundle.transfer(target, restore=False)
    run = {"id": int(os.environ["GITHUB_RUN_ID"]), "run_attempt": int(os.environ["GITHUB_RUN_ATTEMPT"])}
    output(key=receipt(run, target, digest))


def pty_binary():
    """Keep the precise harness for verifying the re-signed macOS package."""
    triple = package.TARGETS[package.MAC]["rust"]
    build = package.ROOT / "target" / triple / "release"
    data = subprocess.check_output([
        "cargo", "test", "--locked", "--release", "--target", triple, "-p", "herdr-app",
        "--bin", "herdr-app", "--no-run", "--message-format=json-render-diagnostics",
    ])
    tests = [Path(item["executable"]) for line in data.splitlines() if (item := json.loads(line))
             and item["reason"] == "compiler-artifact" and item.get("executable")
             and item["profile"]["test"] and item["target"]["name"] == "herdr-app"]
    require(len(tests) == 1 and tests[0].resolve().parent == (build / "deps").resolve(), "Missing PTY harness")
    shutil.copy2(tests[0], build / "herdr-pty-tests")


def smoke_pty():
    triple = package.TARGETS[package.MAC]["rust"]
    binary = package.ROOT / "target" / triple / "release" / "herdr-pty-tests"
    args = [binary, "--ignored", "--exact", PTY]
    listing = subprocess.check_output([*args, "--list"], text=True)
    require(f"{PTY}: test" in listing.splitlines(), "Missing isolated PTY test")
    helpers = package.WORK / "verify/Herdr CN.app/Contents/MacOS"
    subprocess.run([*args, "--nocapture", "--test-threads=1"], check=True, env={
        **os.environ, "HERDR_CN_TEST_CORE": str(helpers / "herdr-core"),
        "HERDR_CN_TEST_REPORT": str(helpers / "herdr-cn-report"),
    })


if __name__ == "__main__":
    os.chdir(package.ROOT)
    cli = argparse.ArgumentParser()
    cli.add_argument("command", choices=("select", "save", "restore", "stage-pty", "test-pty"))
    cli.add_argument("mode", nargs="?", choices=("ci", "release", "trial", "replay"))
    opts = cli.parse_args()
    if opts.command in ("stage-pty", "test-pty"):
        package.require_native_host(package.MAC)
        (pty_binary if opts.command == "stage-pty" else smoke_pty)()
    else:
        product = os.environ["PRODUCT"]
        package.require_native_host(product)
        if opts.command == "save":
            require(opts.mode in ("ci", "trial"), "Unexpected producer")
            publish_receipt(product, opts.mode)
        else:
            require(opts.mode in ("release", "replay"), "Unexpected consumer")
            (select if opts.command == "select" else restore)(product, opts.mode)
