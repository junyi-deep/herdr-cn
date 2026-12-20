"""Move only the required Cargo outputs between trusted native CI and tag jobs.

The expected manifest digest must come from the independently selected CI
artifact, never from its contents. Package, sign and smoke-test on the tag.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import struct
import sys
import tempfile
from pathlib import Path

import package

MANIFEST = "manifest.json"
MAX_MANIFEST = 64 * 1024


def filenames(target: str) -> tuple[str, ...]:
    if target == package.MAC:
        return "herdr-app", "herdr-cn-report", "herdr-pty-tests"
    if target == package.WIN:
        return "herdr-app.exe", "herdr-cn-report.exe", "hc.exe", "herdr-cn-setup.exe"
    raise ValueError("Unsupported native target")


def build_config(target: str):
    keys = ["RUST_VERSION", "HERDR_APP_RELEASE", "CARGO_INCREMENTAL",
            "CARGO_PROFILE_RELEASE_DEBUG", "CARGO_PROFILE_RELEASE_OPT_LEVEL",
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS"]
    if target == package.WIN:
        keys.append("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS")
    env = {key: os.getenv(key) for key in keys}
    if not all(env.values()) or env["HERDR_APP_RELEASE"] != "1":
        raise ValueError("Expected the native workflow release configuration")
    return {
        "profile": "release", "locked": True, "env": env,
        "workflow_sha256": package.sha(package.ROOT / ".github/workflows/native.yml"),
    }


def check_path(path: Path, *, directory=False, downloaded=False):
    info = path.lstat()
    reparse = getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    expected = stat.S_ISDIR if directory else stat.S_ISREG
    # Cargo can hardlink from deps/. An artifact must contain standalone files.
    if reparse or not expected(info.st_mode) or (downloaded and info.st_nlink != 1):
        raise ValueError(f"Unexpected native bundle entry: {path.name}")


def check_executable(path: Path, target: str):
    """Catch a mislabelled build before handing files to the platform signer."""
    with path.open("rb") as binary:
        header = binary.read(64)
        if target == package.MAC:
            # Thin little-endian Mach-O, ARM64, MH_EXECUTE. The linker may ad-hoc sign it.
            if (len(header) >= 32 and struct.unpack_from("<II4xI", header) ==
                    (0xFEEDFACF, 0x0100000C, 2)):
                return
        elif len(header) == 64 and header.startswith(b"MZ"):
            binary.seek(struct.unpack_from("<I", header, 60)[0])
            # PE32+ x64, executable (not a DLL), empty certificate table.
            pe = binary.read(24 + 152)
            if (len(pe) == 176 and pe.startswith(b"PE\0\0\x64\x86")
                    and struct.unpack_from("<H", pe, 22)[0] & 0x2002 == 2
                    and pe[24:26] == b"\x0b\x02" and pe[-8:] == bytes(8)):
                return
    raise ValueError(f"Expected a native {target} Cargo executable: {path.name}")


def transfer(target: str, *, restore: bool, digest: str | None = None) -> str:
    package.require_native_host(target)
    triple = package.TARGETS[target]["rust"]
    names = filenames(target)
    root = package.ROOT / "target"
    builds = root / triple / "release"
    bundle = root / "cn-native" / target
    source, dest = (bundle, builds) if restore else (builds, bundle)
    for path in (root, source.parent, source):
        check_path(path, directory=True)
    if restore:
        if not re.fullmatch("[0-9a-f]{64}", digest or ""):
            raise ValueError("Missing or invalid trusted manifest SHA-256")
        if {p.name for p in source.iterdir()} != {*names, MANIFEST}:
            raise ValueError("Unexpected native bundle contents")
        check_path(source / MANIFEST, downloaded=True)
        with (source / MANIFEST).open("rb") as file:
            received = file.read(MAX_MANIFEST + 1)
        if len(received) > MAX_MANIFEST or hashlib.sha256(received).hexdigest() != digest:
            raise ValueError("Native bundle manifest digest mismatch")

    manifest = {
        "format": 1, "target": target, "triple": triple, "build": build_config(target),
        "metadata": package.metadata(), "files": {},
    }
    dest.parent.mkdir(exist_ok=True)
    check_path(dest.parent, directory=True)
    if os.path.lexists(dest):
        raise ValueError(f"Native bundle requires a fresh destination: {dest}")
    with tempfile.TemporaryDirectory(dir=dest.parent) as tmp:
        stage = Path(tmp) / "stage"
        stage.mkdir()
        for name in names:
            check_path(source / name, downloaded=restore)
            path = stage / name
            shutil.copyfile(source / name, path)
            check_executable(path, target)
            if restore and target == package.MAC:
                path.chmod(0o755)  # Artifact transport loses the executable bit.
            manifest["files"][name] = {"size": path.stat().st_size, "sha256": package.sha(path)}
        # Reconstruct the canonical bytes from trusted paths and the staged
        # binaries. Never accept duplicate keys, coercions or manifest-supplied paths.
        expected = json.dumps(manifest, sort_keys=True, indent=2).encode() + b"\n"
        if len(expected) > MAX_MANIFEST:
            raise ValueError("Native bundle manifest too large")
        if restore:
            if received != expected:
                raise ValueError("Native bundle metadata, configuration or executable mismatch")
        else:
            (stage / MANIFEST).write_bytes(expected)
        stage.rename(dest)
    return hashlib.sha256(expected).hexdigest()


if __name__ == "__main__":
    os.chdir(package.ROOT)
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("pack").add_argument("target", choices=package.TARGETS)
    restore = commands.add_parser("restore")
    restore.add_argument("target", choices=package.TARGETS)
    restore.add_argument("digest", help="Trusted manifest SHA-256 from the selected CI artifact name")
    args = parser.parse_args()
    digest = transfer(args.target, restore=args.command == "restore", digest=getattr(args, "digest", None))
    # Bash command substitution on Windows strips LF but would keep a trailing CR.
    sys.stdout.buffer.write(digest.encode("ascii") + b"\n")
