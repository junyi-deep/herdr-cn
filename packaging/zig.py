"""Prefetch Ghostty VT dependencies through curl. Zig authenticates the content."""
import os
import re
import subprocess
import tempfile
from pathlib import Path

GHOSTTY = Path(__file__).resolve().parents[1] / "vendor/ghostty"


def fetch(manifest: Path, name: str):
    content = manifest.read_text(encoding="utf-8")
    pairs = re.findall(r'\.url\s*=\s*"(https://[^"]+)",\s*\.hash\s*=\s*"([\w.-]+)"', content)
    [(url, wanted)] = [(url, key) for url, key in pairs if name in url]
    directory = GHOSTTY / "zig-pkg" / wanted
    if directory.is_dir():
        return directory
    print("Preloading", name, flush=True)
    with tempfile.TemporaryDirectory(dir=GHOSTTY) as tmp:
        archive = (Path(tmp) / "src.tar.gz").relative_to(GHOSTTY)
        subprocess.run(["curl", "-q", "--fail", "--location", "--silent", "--show-error",
                        "--retry", "4", "--proto", "=https", "--proto-redir", "=https",
                        "--max-time", "180", "-o", archive, url], cwd=GHOSTTY, check=True)
        actual = subprocess.check_output([os.getenv("ZIG", "zig"), "fetch", archive],
                                         cwd=GHOSTTY, text=True).strip()
        if actual != wanted or not directory.is_dir():
            raise ValueError(f"Bad Zig package {name}: {actual} != {wanted}")
    return directory


def main():
    for dep in ["jacobsandlund/uucode", "ghostty-themes-release"]:
        fetch(GHOSTTY / "build.zig.zon", dep)
    translate = fetch(GHOSTTY / "pkg/translate-c/build.zig.zon", "vancluever/translate-c")
    fetch(translate / "build.zig.zon", "vancluever/arocc")
    for pkg, dep in [("zlib", "zlib-"), ("highway", "highway-"), ("wuffs", "wuffs-"), ("wuffs", "pixels-")]:
        fetch(GHOSTTY / "pkg" / pkg / "build.zig.zon", dep)


if __name__ == "__main__":
    main()
