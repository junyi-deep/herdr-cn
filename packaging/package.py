"""Native-only packaging and checks. No credentials are needed for ad hoc builds."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import plistlib
import re
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGETS = json.loads((ROOT / "packaging/targets.json").read_text())
UPSTREAM = json.loads((ROOT / "upstream.json").read_text())
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
CORE = UPSTREAM["core"]["version"]
DIST = ROOT / "dist"
WORK = ROOT / "target/cn-package"
MAC = "macos-arm64"
WIN = "windows-amd64"


def run(*args, env=None, capture=False):
    result = subprocess.run([str(x) for x in args], env=env, check=True, timeout=2400,
                            stdout=subprocess.PIPE if capture else None)
    if capture:
        return result.stdout.decode("utf-8").strip()


def sha(path: Path) -> str:
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def tree_hash(root: Path) -> str:
    """Each record is relative UTF-8 path, NUL and 32 raw bytes, in path order."""
    digest = hashlib.sha256()
    paths = {}
    for p in root.rglob("*"):
        if p.is_symlink():
            raise RuntimeError(f"Symlink in package: {p}")
        if p.is_file():
            paths[p.relative_to(root).as_posix()] = p
    if not paths:
        raise RuntimeError("Empty package")
    for name, path in sorted(paths.items()):
        digest.update(name.encode() + b"\0" + bytes.fromhex(sha(path)))
    return digest.hexdigest()


def metadata():
    if not re.fullmatch(r"\d+\.\d+\.\d+", VERSION):
        raise ValueError("Cargo.toml must have a stable version")
    if os.getenv("GITHUB_REF_TYPE") == "tag" and os.getenv("GITHUB_REF_NAME") != f"v{VERSION}":
        raise ValueError("Tag must match Cargo.toml")
    if f'PIN: &str = "{CORE}"' not in Path("src/cn_paths.rs").read_text(encoding="utf-8"):
        raise ValueError("Core pin disagrees with upstream.json")
    schema = Path("crates/herdr-cn-runtime/src/schema.sql").read_text(encoding="utf-8")
    schema_version = int(re.search(r"PRAGMA\s+user_version\s*=\s*(\d+)", schema, re.I).group(1))
    return {
        "version": VERSION,
        "core": CORE,
        "schema": schema_version,
        "app_commit": run("git", "rev-parse", "HEAD", capture=True),
        "mods": run("git", "rev-parse", "HEAD:defaults", capture=True),
        "upstream": UPSTREAM,
    }


def core(target: str) -> Path:
    item = TARGETS[target]
    folder = WORK / "core"
    folder.mkdir()
    name = item["core_archive"]
    cached = ROOT / "target/core-download" / name
    cached.parent.mkdir(parents=True, exist_ok=True)
    if not cached.exists() or sha(cached) != item["sha256"]:
        run("curl.exe" if target == WIN else "/usr/bin/curl", "-q", "--fail", "--location",
            "--proto", "=https", "--proto-redir", "=https", "--retry", "4", "--max-time", "180",
            "-o", cached, f"https://releases.herdr.dev/core/{CORE}/{name}")
    if sha(cached) != item["sha256"]:
        raise RuntimeError("Core archive checksum mismatch")
    if target == WIN:
        with zipfile.ZipFile(cached) as z:
            z.extractall(folder)
    else:
        run("/usr/bin/tar", "-xzf", cached, "-C", folder)
        run("codesign", "--verify", "--strict", folder / "herdr-core")
    return folder


def mac_bundle(app: Path, bin_dir: Path):
    info = {
        "CFBundleExecutable": "Herdr",
        "CFBundleIdentifier": "io.github.junyi-deep.herdr-cn",
        "CFBundleName": "Herdr CN",
        "CFBundleDisplayName": "Herdr CN",
        "CFBundleIconFile": "Herdr",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": VERSION,
        "CFBundleVersion": VERSION,
        "NSMicrophoneUsageDescription": "终端程序请求使用麦克风 / Terminal microphone access",
        "NSCameraUsageDescription": "终端程序请求使用摄像头 / Terminal camera access",
        "NSAppleEventsUsageDescription": "终端程序请求控制其他应用 / Terminal automation",
        "NSPrincipalClass": "NSApplication",
        "NSHighResolutionCapable": True,
    }
    (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    shutil.copy2("assets/icons/Herdr.icns", app / "Contents/Resources")
    for file in bin_dir.iterdir():
        # Xcode 16 lipo consumes every argument after -verify_arch as a CPU.
        run("lipo", file, "-verify_arch", "arm64")
    run("bash", "packaging/mac-sign.sh", app)


def dmg_size(source: Path) -> str:
    # hdiutil's automatic -srcfolder estimate can run out of space inside
    # the mounted volume. Count logical bytes and leave room for filesystem
    # metadata and alignment. Never follow the /Applications shortcut.
    mib = 1024 * 1024
    payload = sum(p.stat().st_size for p in source.rglob("*")
                  if not p.is_symlink() and p.is_file())
    return f"{(payload + mib - 1) // mib + 64}m"


def mac_dmg(app: Path, installer: Path, signed: bool):
    source = WORK / "dmg"
    source.mkdir()
    run("ditto", app, source / app.name)
    (source / "Applications").symlink_to("/Applications")
    run("hdiutil", "create", "-size", dmg_size(source), "-volname", "Herdr CN", "-srcfolder", source,
        "-format", "UDZO", "-ov", installer)
    if signed:
        run("bash", "packaging/mac-sign.sh", installer)
    run("hdiutil", "verify", installer)
    mount = WORK / "mount"
    run("hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", mount, installer)
    try:
        smoke(mount / app.name, MAC)
    finally:
        run("hdiutil", "detach", mount)


def win_sign(path: Path):
    if os.getenv("WINDOWS_CERTIFICATE_PFX"):
        run("pwsh", "-NoProfile", "-File", "packaging/windows-sign.ps1", "-File", path)


def win_installer(installer: Path):
    compiler = shutil.which("ISCC.exe") or Path(os.environ["ProgramFiles(x86)"]) / "Inno Setup 6/ISCC.exe"
    run(compiler, f"/DVersion={VERSION}", "packaging/windows.iss")
    win_sign(installer)
    if os.getenv("GITHUB_ACTIONS") == "true":
        import winreg
        installed = Path(os.environ["LOCALAPPDATA"]) / "Programs/herdr-cn"
        silent = ("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART")

        def user_path():
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as key:
                    return winreg.QueryValueEx(key, "Path")[0]
            except FileNotFoundError:
                return ""

        original = user_path()
        run(installer, *silent)
        if str(installed).lower() not in user_path().lower().split(";"):
            raise ValueError("Missing installed hc on user PATH")
        smoke(installed, WIN)
        run(installer, *silent, "/MERGETASKS=!hcpath")
        if user_path() != original:
            raise ValueError("Deselecting hc must restore the previous PATH")
        run(installer, *silent, "/TASKS=hcpath")
        if str(installed).lower() not in user_path().lower().split(";"):
            raise ValueError("Enabling hc failed after upgrade")


def smoke(app: Path, target: str):
    mac = target == MAC
    bin_dir = app / "Contents/MacOS" if mac else app
    resources = app / "Contents/Resources" if mac else app
    paths = ["LICENSE", "THIRD-PARTY-NOTICES", "Core-LICENSE", "components.json"]
    if mac:
        paths += ["Core-NOTICES"]
        run("codesign", "--verify", "--deep", "--strict", app)
    else:
        paths += ["Core-NOTICES/herdr-core.txt", "Core-NOTICES/Microsoft.Windows.Console.ConPTY-NOTICE.md",
                  "conpty/conpty.dll", "conpty/x64/OpenConsole.exe", "herdr-app.svg"]
    for name in paths:
        if (resources / name).stat().st_size == 0:
            raise ValueError(f"Empty {name}")
    exe = "" if mac else ".exe"
    report = bin_dir / ("herdr-cn-report" + exe)
    if report.stat().st_size == 0:
        raise ValueError("Missing report helper")
    host = bin_dir / ("Herdr" if mac else "herdr-app.exe")
    hc = bin_dir / ("herdr-core" + exe)
    alias = bin_dir / ("hc" + exe)
    if mac and sha(hc) != sha(alias):
        raise ValueError("Core alias mismatch")
    with tempfile.TemporaryDirectory() as path:
        env = {**os.environ, "HERDR_CN_HOME": path, "HERDR_APP_NO_UPDATE": "1",
               "HC_SESSION": "package-" + secrets.token_hex(6)}
        env.pop("HC_SOCKET", None)
        for name in list(env):
            if name.startswith(("APPLE_", "WINDOWS_CERTIFICATE_", "ACTIONS_RUNTIME_", "GITHUB_TOKEN")):
                env.pop(name)
        if run(host, "--version", env=env, capture=True) != f"herdr-app {VERSION}":
            raise ValueError("App version mismatch")
        if "--spool" not in run(report, "--help", env=env, capture=True):
            raise ValueError("Cannot execute reporting helper")
        if run(hc, "--version", env=env, capture=True) != f"hc {CORE}":
            raise ValueError("Core version mismatch")
        if run(alias, "--version", env=env, capture=True) != f"hc {CORE}":
            raise ValueError("hc launcher mismatch")


def require_native_host(target: str):
    mac = target == MAC
    machine = platform.machine().lower()
    if (mac and (sys.platform != "darwin" or machine != "arm64")) or (
            not mac and (sys.platform != "win32" or machine not in ("amd64", "x86_64"))):
        raise RuntimeError(f"{target} requires a matching native build host")


def package(target: str, binary_dir: Path | None = None):
    os.chdir(ROOT)
    info = TARGETS[target]
    mac = target == MAC
    require_native_host(target)
    version_info = metadata()
    DIST.mkdir(exist_ok=True)
    if WORK.exists():
        shutil.rmtree(WORK)
    WORK.mkdir(parents=True)
    source = core(target)
    app = WORK / info["root"]
    bin_dir = app / "Contents/MacOS" if mac else app
    resources = app / "Contents/Resources" if mac else app
    bin_dir.mkdir(parents=True)
    resources.mkdir(parents=True, exist_ok=True)
    for file in ("THIRD-PARTY-NOTICES", "LICENSE"):
        shutil.copy2(file, resources)
    shutil.copy2(source / "LICENSE", resources / "Core-LICENSE")
    (shutil.copy2 if mac else shutil.copytree)(source / "THIRD-PARTY-NOTICES", resources / "Core-NOTICES")
    (resources / "components.json").write_text(json.dumps(version_info, indent=2), encoding="utf-8")
    exe = "" if mac else ".exe"
    builds = binary_dir or Path("target") / info["rust"] / "release"
    shutil.copy2(source / ("herdr-core" + exe), bin_dir)
    shutil.copy2(source / "herdr-core" if mac else builds / "hc.exe", bin_dir / ("hc" + exe))
    helper = "herdr-cn-report" + exe
    shutil.copy2(builds / helper, bin_dir)
    host = "Herdr" if mac else "herdr-app.exe"
    shutil.copy2(builds / ("herdr-app" + exe), bin_dir / host)
    name = f"herdr-cn-{VERSION}-{target}"
    installer = DIST / f"{name}.{info['installer']}"
    if mac:
        signed = bool(os.getenv("APPLE_CERTIFICATE_P12"))
        mac_bundle(app, bin_dir)
        mac_dmg(app, installer, signed)
        signature = "developer-id-notarized" if signed else "ad-hoc"
    else:
        shutil.copy2("packaging/inno/LICENSE", app / "Inno-LICENSE")
        shutil.copytree(source / "conpty", app / "conpty")
        shutil.copy2("assets/icons/herdr-ui-icon-clean.svg", app / "herdr-app.svg")
        vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
        dumpbin = run(vswhere, "-latest", "-products", "*", "-find",
                      r"VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe", capture=True).splitlines()[-1]
        for file in [host, helper, "hc.exe"]:
            imports = subprocess.check_output([dumpbin, "/DEPENDENTS", bin_dir / file]).lower()
            if any(x in imports for x in (b"vcruntime140", b"msvcp140")):
                raise ValueError(f"{file} needs a dynamic Visual C++ runtime. Rebuild with +crt-static.")
            win_sign(bin_dir / file)
        setup_helper = WORK / "herdr-cn-setup.exe"
        shutil.copy2(builds / setup_helper.name, setup_helper)
        win_sign(setup_helper)
        win_installer(installer)
        signature = "authenticode" if os.getenv("WINDOWS_CERTIFICATE_PFX") else "unsigned"
    smoke(app, target)
    archive = DIST / f"{name}.tar.gz"
    with tarfile.open(archive, "w:gz", compresslevel=6) as tar:
        tar.add(app, arcname=app.name)
    verify = WORK / "verify"
    verify.mkdir()
    run(Path(os.environ["SystemRoot"]) / "System32/tar.exe" if not mac else "/usr/bin/tar", "-xzf", archive, "-C", verify)
    if tree_hash(verify / app.name) != tree_hash(app):
        raise RuntimeError("Archive differs from application tree")
    smoke(verify / app.name, target)
    (DIST / f"{target}.json").write_text(json.dumps({
        **version_info, "tree_sha256": tree_hash(app),
        "sha256": sha(archive), "installer_sha256": sha(installer), "signature": signature
    }, indent=2), encoding="utf-8")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("target", choices=TARGETS)
    package(parser.parse_args().target)
