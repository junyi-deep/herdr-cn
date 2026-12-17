"""Compare both upstreams and trial-apply only the host in a *clean* checkout.
Never updates production pins, publishes a branch or uses signing secrets.
"""
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPORT = ROOT / "target/upstream"


def git(*args, **kwargs):
    return subprocess.check_output(["git", *args], **kwargs)


def main():
    os.chdir(ROOT)
    if git("status", "--porcelain").strip():
        raise SystemExit("Use a clean disposable checkout")
    REPORT.mkdir(parents=True, exist_ok=True)
    sources = json.loads(Path("upstream.json").read_text())
    for name in ("core", "app"):
        info = sources[name]
        if info["repo"] != f"herdrdev/herdr-{name}":
            raise ValueError("Unexpected upstream")
        old = info["commit"]
        url = "https://github.com/" + info["repo"] + ".git"
        git("fetch", "--no-tags", "--depth=1", url, old, "HEAD")
        tip = git("ls-remote", url, "HEAD", text=True).split()[0]
        git("fetch", "--no-tags", "--depth=1", url, tip)
        stat = git("diff", "--stat", old, tip, text=True, encoding="utf-8")
        report = f"{info['repo']}\n{old} -> {tip}\n{stat or 'No changes'}\n"
        (REPORT / f"{name}.txt").write_text(report, encoding="utf-8")
        print(report)
        if name == "core":
            contract = "schema/hc.openrpc.json"
            (REPORT / "core-schema.diff").write_bytes(git("diff", old, tip, "--", contract))
            current = json.loads(git("show", f"{tip}:{contract}"))
            available = {item["name"] for item in current["methods"]}
            source = Path("src/hc.rs").read_text(encoding="utf-8")
            uses = re.search(r"pub const USES:.*?=\s*&\[(.*?)\];", source, re.S).group(1)
            needed = set(re.findall(r'"([.\w]+)"', uses)) | {"server.restart", "server.status"}
            missing = needed - available
            if missing:
                raise SystemExit(f"Core is missing required methods: {missing}")
            continue
        # Keep repository ownership, branding and release policy local.
        patch = git("diff", "--binary", "--full-index", old, tip, "--", ".",
                    ":(exclude).github", ":(exclude)AGENTS.md", ":(exclude)CHANGELOG.md",
                    ":(exclude)README.md", ":(exclude)SECURITY.md")
        (REPORT / "host.patch").write_bytes(patch)
        if patch:
            ap = subprocess.run(["git", "apply", "--3way", "--index"], input=patch,
                                stderr=subprocess.STDOUT, stdout=subprocess.PIPE)
            (REPORT / "merge.log").write_bytes(ap.stdout)
            (REPORT / "conflicts.txt").write_bytes(git("diff", "--name-only", "--diff-filter=U"))
            if ap.returncode:
                sys.stderr.buffer.write(ap.stdout)
                raise SystemExit("Review the conflict report before syncing")
            if git("diff", "--cached", "--name-only", "--", ".gitmodules").strip():
                raise SystemExit("Review submodule sources before syncing")
            git("submodule", "update", "--init", "--depth", "1", "--", "vendor/ghostty")


if __name__ == "__main__":
    main()
