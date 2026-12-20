"""Measure edits to existing upstream sources without touching the user's Git index."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
LIMITS = Path(__file__).with_name("cn-patches.json")
# CN-only files have no entry in the upstream tree. Deletions and renames
# of official sources count, even when the replacement is a newly added file.
SOURCES = ("build.rs", "src/*.rs", "crates/*.rs", "vendor/*.rs", "defaults/*.js",
           "defaults/*.json", "defaults/*.d.ts", "api/*.d.ts", "tests/*.rs", "tests/*.js")


def measure(root, objects, commit):
    if not re.fullmatch("[0-9a-f]{40}", commit):
        raise ValueError("Expected the pinned App commit")
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(tmp) / "audit.index"),
                   GIT_OPTIONAL_LOCKS="0", GIT_NO_LAZY_FETCH="1")
        git = ["git", "-C", str(objects.resolve()), "--work-tree=" + str(root.resolve()),
               "-c", "core.autocrlf=false", "-c", "core.sparseCheckout=false"]
        subprocess.run([*git, "read-tree", commit], env=env, check=True)
        result = subprocess.check_output(
            [*git, "diff-files", "--numstat", "-z", "--no-ext-diff", "--no-textconv",
             "--no-renames", "--diff-algorithm=myers", "--ignore-cr-at-eol", "--", *SOURCES],
            env=env)
    edits = {}
    for line in result.decode().split("\0"):
        if not line:
            continue
        added, removed, path = line.split("\t", 2)
        if "-" in (added, removed) or not (root / path).is_file() or (root / path).is_symlink():
            raise SystemExit(f"Review missing or replaced upstream source: {path}")
        if int(added) + int(removed):
            edits[path] = (int(added), int(removed))
    return edits


def audit(root, objects, commit, report=None):
    edits = measure(root, objects, commit)
    limits = json.loads(LIMITS.read_text(encoding="utf-8"))
    exceeded = []
    lines = [f"App {commit} · {len(edits)} changed upstream sources"]
    for path, (added, removed) in sorted(edits.items()):
        limit = limits.get(path, 0)
        flag = added + removed > limit
        lines.append(f"{'!' if flag else ' '} +{added} -{removed} / {limit}  {path}")
        if flag:
            exceeded.append(path)
    for path in sorted(limits.keys() - edits.keys()):
        lines.append(f"  No remaining diff, review removal of allowance: {path}")
    if report is not None:
        report.write_text("\n".join(lines) + "\n", encoding="utf-8")
    else:
        print("\n".join(lines))
    if exceeded:
        raise SystemExit("Review CN patch growth against docs/cn-patches.md: " + ", ".join(exceeded))
    return len(edits)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--objects", type=Path, default=ROOT, help="Local Git repository containing the pinned App commit")
    args = parser.parse_args()
    pin = json.loads((ROOT / "upstream.json").read_text(encoding="utf-8"))["app"]["commit"]
    try:
        audit(ROOT, args.objects, pin)
    except subprocess.CalledProcessError as exc:
        raise SystemExit("Cannot read the App baseline. Check --objects and upstream.json.") from exc
