"""Offline native artifact promotion tests. No compiler or signing credentials."""
import hashlib
import json
import os
import stat
import struct
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import native_bundle as bundle
import package
from package import MAC, WIN


def executable(target, name):
    # Only the header fields checked before signing are needed. Never execute these.
    data = bytearray(256)
    if target == MAC:
        struct.pack_into("<IIII", data, 0, 0xFEEDFACF, 0x0100000C, 0, 2)
    else:
        data[:2] = b"MZ"
        struct.pack_into("<I", data, 60, 64)
        struct.pack_into("<4sH16xHH", data, 64, b"PE\0\0", 0x8664, 0x22, 0x20B)
    return data + name.encode()


class NativeBundleTest(unittest.TestCase):
    def setUp(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.object(package, "ROOT", root))
        self.env = {
            "HERDR_APP_RELEASE": "1", "RUST_VERSION": "1.99.0", "CARGO_INCREMENTAL": "0",
            "CARGO_PROFILE_RELEASE_DEBUG": "0", "CARGO_PROFILE_RELEASE_OPT_LEVEL": "2",
            "CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "64",
            "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS": "-C target-feature=+crt-static",
        }
        self.enterContext(patch.dict(os.environ, self.env))
        self.workflow = root / ".github/workflows/native.yml"
        self.workflow.parent.mkdir(parents=True)
        self.workflow.write_bytes(b"native fixture")
        self.metadata = {"app_commit": "a" * 40, "mods": "b" * 40, "core": "2.3.4",
                         "version": "1.2.3", "schema": 5, "upstream": {"app": {"commit": "c" * 40}}}
        self.enterContext(patch.object(package, "metadata", return_value=self.metadata))

    def fixture(self, target):
        self.target = target
        system, machine = ("darwin", "arm64") if target == MAC else ("win32", "AMD64")
        self.enterContext(patch.object(package.sys, "platform", system))
        self.enterContext(patch.object(package.platform, "machine", return_value=machine))
        root = package.ROOT / "target"
        self.builds = root / package.TARGETS[target]["rust"] / "release"
        self.artifact = root / "cn-native" / target
        self.manifest = self.artifact / bundle.MANIFEST
        self.builds.mkdir(parents=True)
        self.names = bundle.filenames(target)
        for name in self.names:
            (self.builds / name).write_bytes(executable(target, name))
        (self.builds / "unrelated.pdb").write_bytes(b"excluded")

    def pack(self):
        self.digest = bundle.transfer(self.target, restore=False)
        self.assertEqual(self.digest, hashlib.sha256(self.manifest.read_bytes()).hexdigest())
        self.builds.rename(self.builds.with_name("original"))

    def reject(self, digest=None):
        with self.assertRaises(ValueError):
            bundle.transfer(self.target, restore=True, digest=digest or self.digest)
        self.assertFalse(self.builds.exists())

    def test_both_platforms_transfer_only_required_files(self):
        for target, names in (
            (WIN, {"herdr-app.exe", "herdr-cn-report.exe", "hc.exe", "herdr-cn-setup.exe"}),
            (MAC, {"herdr-app", "herdr-cn-report", "herdr-pty-tests"}),
        ):
            with self.subTest(target=target):
                self.fixture(target)
                self.pack()
                self.assertEqual({p.name for p in self.artifact.iterdir()}, names | {"manifest.json"})
                info = json.loads(self.manifest.read_bytes())
                self.assertEqual(info["metadata"], self.metadata)
                self.assertEqual(info["target"], target)
                self.assertEqual(info["triple"], package.TARGETS[target]["rust"])
                self.assertEqual(info["build"]["workflow_sha256"], package.sha(self.workflow))
                self.assertEqual(info["files"].keys(), names)
                for path in self.artifact.iterdir():
                    path.chmod(0o644)
                bundle.transfer(target, restore=True, digest=self.digest)
                self.assertEqual({p.name for p in self.builds.iterdir()}, names)
                for name in names:
                    path = self.builds / name
                    self.assertEqual(path.read_bytes(), executable(target, name))
                    self.assertEqual(info["files"][name], {"size": path.stat().st_size, "sha256": package.sha(path)})
                    if target == MAC and os.name != "nt":
                        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o755)

    def test_mismatched_workflow_profile_commit_or_tag_metadata(self):
        self.fixture(WIN)
        self.pack()
        for key in self.metadata:
            with self.subTest(key=key), patch.dict(self.metadata, {key: "mismatch"}):
                self.reject()
        for key in self.env:
            with self.subTest(key=key), patch.dict(os.environ, {key: "changed"}):
                self.reject()
        self.workflow.write_bytes(b"other workflow")
        self.reject()

    def test_tampered_binary_and_rewritten_manifest(self):
        self.fixture(MAC)
        self.pack()
        self.reject("0" * 64)
        with self.assertRaises(ValueError):
            bundle.transfer(MAC, restore=True)
        path = self.artifact / "herdr-pty-tests"
        path.write_bytes(path.read_bytes()[:-1] + b"X")
        self.reject()
        forged = json.loads(self.manifest.read_bytes())
        forged["files"][path.name]["sha256"] = package.sha(path)
        self.manifest.write_bytes(json.dumps(forged, sort_keys=True, indent=2).encode() + b"\n")
        self.reject()

    def test_malformed_manifest_rejected_even_with_matching_external_digest(self):
        self.fixture(WIN)
        self.pack()
        original = self.manifest.read_bytes()
        for key in json.loads(original):
            with self.subTest(key=key):
                content = json.loads(original)
                del content[key]
                self.manifest.write_bytes(json.dumps(content, sort_keys=True, indent=2).encode() + b"\n")
                self.reject(package.sha(self.manifest))
        for data in (b'{"format": 1,' + original[1:], original.replace(b'"format": 1', b'"format": true'),
                     original.replace(b"hc.exe", b"../../hc.exe"), bytes(65537)):
            self.manifest.write_bytes(data)
            self.reject(package.sha(self.manifest))

    def test_reject_extra_missing_and_linked_files(self):
        self.fixture(WIN)
        self.pack()
        extra = self.artifact / "other"
        extra.mkdir()
        self.reject()
        extra.rmdir()
        path = self.artifact / "hc.exe"
        path.unlink()
        self.reject()
        original = self.builds.with_name("original") / path.name
        path.hardlink_to(original)
        self.reject()
        if os.name != "nt":
            path.unlink()
            path.symlink_to(original)
            self.reject()

    def test_no_overwrite_of_existing_build_or_artifact(self):
        self.fixture(MAC)
        digest = bundle.transfer(MAC, restore=False)
        for restore in (False, True):
            with self.assertRaisesRegex(ValueError, "fresh destination"):
                bundle.transfer(MAC, restore=restore, digest=digest)
        self.assertEqual((self.builds / "unrelated.pdb").read_bytes(), b"excluded")

    def test_wrong_host_wrong_executable_or_incomplete_profile(self):
        self.fixture(WIN)
        with self.assertRaisesRegex(RuntimeError, "native build host"):
            bundle.transfer(MAC, restore=False)
        with patch.dict(os.environ, {"HERDR_APP_RELEASE": "0"}), self.assertRaises(ValueError):
            bundle.transfer(WIN, restore=False)
        setup = self.builds / "herdr-cn-setup.exe"
        signed = executable(WIN, setup.name)
        signed[64 + 24 + 144] = 1
        for data in (b"", executable(MAC, setup.name), signed):
            setup.write_bytes(data)
            with self.assertRaisesRegex(ValueError, "Cargo executable"):
                bundle.transfer(WIN, restore=False)
            self.assertFalse(self.artifact.exists())


if __name__ == "__main__":
    unittest.main()
