"""Incremental native CN builds, isolated development and local test suites."""
from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from pathlib import Path

from package import CORE, MAC, ROOT, TARGETS, VERSION, WIN, require_native_host, sha

RUNTIME = "crates/herdr-cn-runtime/Cargo.toml"
UPDATE = "crates/herdr-cn-update/Cargo.toml"


def run(env, *args, capture=False):
    print("+", *args, flush=True)
    result = subprocess.run(args, cwd=ROOT, env=env, check=True,
                            stdout=subprocess.PIPE if capture else None)
    return result.stdout


@contextmanager
def exclusive(target: Path):
    """Serialize whole recipes, including the gap between Cargo and staging."""
    target.mkdir(parents=True, exist_ok=True)
    with (target / ".herdr-cn-local.lock").open("a+b") as lock:
        try:
            if os.name == "nt":
                import msvcrt
                lock.seek(0)
                msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise RuntimeError(f"Another local command is using {target}") from error
        yield


def environment(target: Path) -> dict[str, str]:
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("HC_", "HERDR_CN_", "APPLE_", "WINDOWS_CERTIFICATE_"))
           and k not in ("HERDR_APP_HOME", "HERDR_APP_RELEASE", "UPDATE_SIGNING_KEY", "GITHUB_TOKEN")}
    env.update(CARGO_TARGET_DIR=str(target), HERDR_APP_NO_UPDATE="1", PYTHONUTF8="1")
    env.setdefault("CARGO_INCREMENTAL", "1")
    return env


def tests(env, scratch: Path, fast: bool, serial: bool):
    session = "test-" + secrets.token_hex(8)
    socket = rf"\\.\pipe\herdr-{session}.sock" if os.name == "nt" else str(scratch / "test.sock")
    env = dict(env, HERDR_CN_HOME=str(scratch / "home"), HERDR_TEST_TMPDIR=str(scratch),
               HC_SESSION=session, HC_SOCKET=socket, HC_TEST_ISOLATED="1")
    if os.name == "nt":
        # Shell dependency fixtures can exceed MAX_PATH. Never edit global Git config.
        n = int(env.get("GIT_CONFIG_COUNT") or 0)
        env.update({"GIT_CONFIG_COUNT": str(n + 1), f"GIT_CONFIG_KEY_{n}": "core.longpaths",
                    f"GIT_CONFIG_VALUE_{n}": "true"})
        env.setdefault("RUST_TEST_THREADS", "2")
        git = shutil.which("git")
        if git and not shutil.which("openssl"):
            tools = Path(git).parents[1] / "usr/bin"
            if (tools / "openssl.exe").is_file():
                env["PATH"] += os.pathsep + str(tools)

    def scripts():
        if not fast:
            run(env, "bun", "run", "test:scripts")
        run(env, "bun", "test", "scripts/cn-ui.test.ts")

    def rust():
        for manifest in (RUNTIME, UPDATE):
            run(env, "cargo", "test", "--locked", "--manifest-path", manifest)
        if not fast:
            run(env, sys.executable, "packaging/zig.py")
            run(env, "cargo", "test", "--locked", "-p", "herdr-app", "-p", "herdr-shell")

    if fast:
        print("CN quick checks only. Run test for the full suite.", flush=True)
        run(env, sys.executable, "packaging/test_local.py")
    else:
        # Windows putenv can discard empty Git values when a fixture restores
        # os.environ. Keep the original process environment for every suite.
        for suite in sorted((ROOT / "packaging").glob("test_*.py")):
            run(env, sys.executable, "-m", "unittest", "discover", "-s", "packaging", "-p", suite.name)
        run(env, "bun", "install", "--frozen-lockfile")

    cpus = os.cpu_count() or 1
    if fast or serial or cpus <= 2:
        scripts()
        rust()
        return

    # Reserve CPU capacity for Bun. Never run two Cargo commands concurrently.
    env.setdefault("CARGO_BUILD_JOBS", str(cpus - 2))
    env.setdefault("RUST_TEST_THREADS", str(cpus - 2))
    with ThreadPoolExecutor(max_workers=2) as pool:
        groups = {label: pool.submit(job) for label, job in (("Bun", scripts), ("Rust", rust))}
    failures = []
    for label, group in groups.items():
        if error := group.exception():
            print(f"{label} failed: {error}", file=sys.stderr)
            failures.append(error)
    if failures:
        raise failures[0]


def build(env, *, binaries_needed=True) -> dict[str, Path]:
    run(env, sys.executable, "packaging/zig.py")
    # The test profile can also produce debug/herdr-app. Take only the executables
    # Cargo selected for this build, including when it reports them as fresh.
    binaries = {}
    for args in (("--manifest-path", RUNTIME, "--bin", "herdr-cn-report"), ("-p", "herdr-app")):
        if not binaries_needed:
            run(env, "cargo", "build", "--locked", *args)
            continue
        output = run(env, "cargo", "build", "--locked", "--message-format=json-render-diagnostics",
                     *args, capture=True)
        for line in output.splitlines():
            record = json.loads(line)
            if record["reason"] == "compiler-artifact" and record["executable"]:
                binaries[record["target"]["name"]] = Path(record["executable"])
    return binaries


def native_target() -> str:
    product = MAC if sys.platform == "darwin" else WIN
    require_native_host(product)
    return product


def dev_root(product: str) -> Path:
    cache = Path(os.environ["LOCALAPPDATA"]) if product == WIN else Path.home() / "Library/Caches"
    checkout = hashlib.sha256(os.fsencode(ROOT)).hexdigest()[:12]
    # Stable across rebuilds. A changed Core gets a separate home and endpoint.
    root = cache.resolve() / "herdr-cn-dev" / checkout / CORE
    if root.resolve().is_relative_to(ROOT):
        raise RuntimeError("Development cache must be outside the checkout")
    if any(path.resolve() != path for path in (root, root / "bin", root / "home")):
        raise RuntimeError("Development cache cannot redirect binaries or data through links")
    return root


def archive_bytes(env, product: str, root: Path, archive: Path | None) -> bytes:
    info = TARGETS[product]
    name = info["core_archive"]
    pin = (ROOT / "src/cn_paths.rs").read_text(encoding="utf-8")
    if f'PIN: &str = "{CORE}"' not in pin:
        raise RuntimeError("Core pin disagrees with upstream.json")

    def verified(path):
        data = path.read_bytes()
        if hashlib.sha256(data).hexdigest() != info["sha256"]:
            raise RuntimeError(f"Core {CORE} archive SHA-256 mismatch: {path}")
        return data

    if archive:
        return verified(archive)
    cached = root / name
    if cached.exists():
        return verified(cached)
    packaged = ROOT / "target/core-download" / name
    if packaged.is_file() and sha(packaged) == info["sha256"]:
        return verified(packaged)
    root.mkdir(parents=True, exist_ok=True)
    curl = Path(os.environ["SystemRoot"]) / "System32/curl.exe" if product == WIN else "/usr/bin/curl"
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        path = Path(tmp) / name
        run(env, curl, "-q", "--fail", "--location", "--proto", "=https", "--proto-redir", "=https",
            "--retry", "3", "--max-time", "180", "-o", path, f"https://releases.herdr.dev/core/{CORE}/{name}")
        data = verified(path)
        path.replace(cached)
        return data


def prepare(env, product: str, root: Path, data: bytes, binaries: dict[str, Path]) -> Path:
    """Keep Cargo outputs writable even while the isolated Windows Core is running."""
    required = {"herdr-app", "herdr-cn-report"}
    if product == WIN:
        required.add("hc")
    if missing := required - binaries.keys():
        raise RuntimeError(f"Missing Cargo output: {', '.join(sorted(missing))}")
    folder = root / "bin"
    folder.mkdir(parents=True, exist_ok=True)
    suffix = ".exe" if product == WIN else ""
    app = folder / ("herdr-app" + suffix)
    report = folder / ("herdr-cn-report" + suffix)
    core = folder / ("herdr-core" + suffix)
    alias = folder / ("hc" + suffix)
    with tempfile.TemporaryDirectory(dir=root) as tmp:
        stage = Path(tmp)
        if product == WIN:
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                for member in (core.name, "conpty/conpty.dll", "conpty/x64/OpenConsole.exe"):
                    archive.extract(member, stage)
            shutil.copy2(binaries["hc"], stage / alias.name)
        else:
            with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
                archive.extract(core.name, stage, filter="data")
            run(env, "/usr/bin/codesign", "--verify", "--strict", stage / core.name)
            shutil.copy2(stage / core.name, stage / alias.name)
        for binary in (app, report):
            shutil.copy2(binaries[binary.stem], stage / binary.name)
        for source in stage.rglob("*"):
            if source.is_file():
                dest = folder / source.relative_to(stage)
                if dest.is_symlink() or not dest.resolve().is_relative_to(folder.resolve()):
                    raise RuntimeError(f"Unexpected link in dev directory: {dest}")
                if dest.is_file() and sha(dest) == sha(source):
                    continue
                dest.parent.mkdir(parents=True, exist_ok=True)
                source.replace(dest)
    for binary, expected in ((core, f"hc {CORE}"), (alias, f"hc {CORE}"), (app, f"herdr-app {VERSION}")):
        if run(env, binary, "--version", capture=True).decode().strip() != expected:
            raise RuntimeError(f"Version mismatch: {binary.name}")
    if b"--spool" not in run(env, report, "--help", capture=True):
        raise RuntimeError("Cannot execute herdr-cn-report")
    return app


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("build", help="build the report helper and desktop binaries incrementally")
    suite = commands.add_parser("test", help="run all Python, script, UI and Rust tests")
    suite.add_argument("--serial", action="store_true", help="finish Bun tests before starting Cargo")
    commands.add_parser("test-fast", help="quick CN checks only, excluding the desktop and Shell suites")
    dev = commands.add_parser("dev", help="build and launch an isolated desktop instance")
    dev.add_argument("--core-archive", type=Path, default=os.getenv("HERDR_CN_CORE_ARCHIVE"),
                     help="use a local official archive instead of downloading Core")
    dev.add_argument("--prepare-only", action="store_true", help="verify the development bundle without opening a window")
    args = parser.parse_args(argv)
    target = Path(os.getenv("CARGO_TARGET_DIR") or ROOT / "target").resolve()
    env = environment(target)
    with exclusive(target):
        if args.command.startswith("test"):
            with tempfile.TemporaryDirectory(prefix="hcn-") as tmp:
                tests(env, Path(tmp), args.command == "test-fast", getattr(args, "serial", False))
            return
        if args.command == "build":
            build(env, binaries_needed=False)
            return
        product = native_target()
        root = dev_root(product)
        data = archive_bytes(env, product, root, args.core_archive)
        binaries = build(env)
        home = root / "home"
        home.mkdir(parents=True, exist_ok=True)
        env["HERDR_CN_HOME"] = str(home)
        print(f"HERDR_CN_HOME={home}", flush=True)
        app = prepare(env, product, root, data, binaries)
    if not args.prepare_only:
        run(env, app)


if __name__ == "__main__":
    try:
        main()
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    except (OSError, RuntimeError, ValueError) as error:
        sys.exit(str(error))
