"""Offline checks for the CN development entry point. No Cargo build or desktop launch."""
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import threading
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import local


class LocalTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.target = self.root / "shared target"
        self.enterContext(patch.object(os, "environ", {**os.environ,
            "CARGO_TARGET_DIR": str(self.target), "HERDR_APP_RELEASE": "1",
            "HERDR_CN_HOME": "daily", "HERDR_APP_HOME": "daily", "HC_SESSION": "daily",
            "HC_SOCKET": "daily.sock", "HC_TERMINAL_ID": "daily", "UPDATE_SIGNING_KEY": "unused",
        }))
        self.run_command = self.enterContext(patch.object(local, "run"))

    def test_full_suite_runs_all_gates_with_one_isolated_environment(self):
        local.main(["test", "--serial"])
        calls = [c.args for c in self.run_command.call_args_list]
        python = [args[1:] for args in calls if args[2] == "-m"]
        self.assertTrue({"test_local.py", "test_upstream.py", "test_release.py"} <= {args[-1] for args in python})
        self.assertEqual([args[1:] for args in calls[len(python):]], [
            ("bun", "install", "--frozen-lockfile"),
            ("bun", "run", "test:scripts"),
            ("bun", "test", "scripts/cn-ui.test.ts"),
            ("cargo", "test", "--locked", "--manifest-path", local.RUNTIME),
            ("cargo", "test", "--locked", "--manifest-path", local.UPDATE),
            (sys.executable, "packaging/zig.py"),
            ("cargo", "test", "--locked", "-p", "herdr-app", "-p", "herdr-shell"),
        ])
        for env, *_ in calls:
            self.assertEqual(Path(env["CARGO_TARGET_DIR"]), self.target)
            self.assertNotEqual(env["HC_SOCKET"], "daily.sock")
            self.assertTrue(env["HC_SESSION"].startswith("test-"))
            self.assertEqual(env["HC_TEST_ISOLATED"], "1")
            self.assertEqual(env["HERDR_APP_NO_UPDATE"], "1")
            self.assertNotEqual(env["HERDR_CN_HOME"], "daily")
            self.assertFalse(Path(env["HERDR_TEST_TMPDIR"]).exists())
            self.assertFalse({"HC_TERMINAL_ID", "HERDR_APP_HOME", "HERDR_APP_RELEASE", "UPDATE_SIGNING_KEY"} & env.keys())
        self.assertEqual(os.environ["HC_SESSION"], "daily")

    def test_parallel_suite_overlaps_only_independent_groups_and_reports_both_errors(self):
        ready = threading.Barrier(2, timeout=5)

        def fail(env, tool, action, *args, **kwargs):
            if (tool, action) in (("bun", "run"), ("cargo", "test")):
                ready.wait()
                raise subprocess.CalledProcessError(42, [tool, action])

        self.run_command.side_effect = fail
        with patch.object(os, "cpu_count", return_value=6), patch("sys.stderr", new=io.StringIO()) as output:
            with self.assertRaises(subprocess.CalledProcessError):
                local.main(["test"])
        self.assertIn("Bun failed", output.getvalue())
        self.assertIn("Rust failed", output.getvalue())
        calls = [c.args[1:3] for c in self.run_command.call_args_list]
        self.assertEqual(calls[-3], ("bun", "install"))
        self.assertCountEqual(calls[-2:], [("bun", "run"), ("cargo", "test")])

    def test_fast_suite_runs_cn_files_and_crates_without_test_filters(self):
        local.main(["test-fast"])
        self.assertEqual([c.args[1:] for c in self.run_command.call_args_list], [
            (sys.executable, "packaging/test_local.py"),
            ("bun", "test", "scripts/cn-ui.test.ts"),
            ("cargo", "test", "--locked", "--manifest-path", local.RUNTIME),
            ("cargo", "test", "--locked", "--manifest-path", local.UPDATE),
        ])

    def test_lock_released_on_failure_and_no_subsequent_step(self):
        with local.exclusive(self.target):
            with self.assertRaisesRegex(RuntimeError, "Another local command"):
                local.main(["build"])
        self.run_command.assert_not_called()
        self.run_command.side_effect = subprocess.CalledProcessError(42, ["cargo"])
        with self.assertRaises(subprocess.CalledProcessError):
            local.main(["build"])
        self.run_command.assert_called_once()
        with local.exclusive(self.target):
            pass

    def test_incremental_build_uses_selected_artifacts_including_fresh_binaries(self):
        def artifact(name):
            return json.dumps({"reason": "compiler-artifact", "fresh": True,
                               "target": {"name": name}, "executable": f"selected/{name}"}).encode()

        self.run_command.side_effect = [None, artifact("herdr-cn-report"),
                                        b"\n".join([artifact("herdr-app"), artifact("hc")])]
        binaries = local.build(local.environment(self.target))
        self.assertEqual(binaries, {n: Path("selected") / n for n in ("herdr-app", "hc", "herdr-cn-report")})
        for call in self.run_command.call_args_list[1:]:
            self.assertEqual(call.args[0]["CARGO_TARGET_DIR"], str(self.target))
            self.assertEqual(call.args[1:4], ("cargo", "build", "--locked"))
            self.assertNotIn("--release", call.args)

    def test_build_only_uses_the_same_locked_targets_without_capturing_artifacts(self):
        local.main(["build"])
        calls = self.run_command.call_args_list
        self.assertEqual([c.args[1:] for c in calls[1:]], [
            ("cargo", "build", "--locked", "--manifest-path", local.RUNTIME, "--bin", "herdr-cn-report"),
            ("cargo", "build", "--locked", "-p", "herdr-app"),
        ])
        self.assertTrue(all(c.args[0]["CARGO_TARGET_DIR"] == str(self.target) for c in calls))

    def test_bad_explicit_archive_fails_before_any_build_download_or_execution(self):
        archive = self.root / "invalid.zip"
        archive.write_bytes(b"corrupt")
        with patch.object(local, "native_target", return_value=local.WIN), \
             patch.object(local, "dev_root", return_value=self.root):
            with self.assertRaisesRegex(RuntimeError, "SHA-256"):
                local.main(["dev", "--core-archive", str(archive)])
        self.run_command.assert_not_called()
        self.run_command.side_effect = lambda *args: args[-2].write_bytes(b"corrupt")
        with patch.object(local, "ROOT", self.root):
            (self.root / "src").mkdir()
            (self.root / "src/cn_paths.rs").write_text(f'pub const PIN: &str = "{local.CORE}";')
            with self.assertRaisesRegex(RuntimeError, "SHA-256"):
                local.archive_bytes({}, local.MAC, self.root, None)
            cached = self.root / local.TARGETS[local.MAC]["core_archive"]
            self.assertFalse(cached.exists())
            self.assertTrue(self.run_command.call_args.args[-1].startswith("https://releases.herdr.dev/core/"))

    def test_dev_stages_only_verified_components_and_preserves_the_cargo_output(self):
        archive = self.root / "official.zip"
        with zipfile.ZipFile(archive, "w") as z:
            for name in ("herdr-core.exe", "conpty/conpty.dll", "conpty/x64/OpenConsole.exe", "extra"):
                z.writestr(name, b"archive")
        self.enterContext(patch.dict(local.TARGETS[local.WIN], {"sha256": local.sha(archive)}))
        self.enterContext(patch.object(local, "native_target", return_value=local.WIN))
        self.enterContext(patch.object(local, "dev_root", return_value=self.root))
        self.enterContext(patch.dict(os.environ, {"HERDR_CN_CORE_ARCHIVE": str(archive)}))
        binaries = self.fake_binaries()
        self.enterContext(patch.object(local, "build", return_value=binaries))
        self.run_command.side_effect = self.fake_probe
        local.main(["dev", "--prepare-only"])
        folder = self.root / "bin"
        self.assertEqual([c.args[2] for c in self.run_command.call_args_list],
                         ["--version", "--version", "--version", "--help"])
        self.assertTrue((folder / "conpty/x64/OpenConsole.exe").is_file())
        self.assertTrue((folder / "conpty/conpty.dll").is_file())
        self.assertFalse((folder / "extra").exists())
        self.assertEqual((folder / "hc.exe").read_bytes(), b"hc")
        (folder / "herdr-core.exe").write_bytes(b"tampered")
        local.main(["dev"])
        self.assertEqual((folder / "herdr-core.exe").read_bytes(), b"archive")
        env, app = self.run_command.call_args.args
        self.assertEqual(app, folder / "herdr-app.exe")
        self.assertEqual(Path(env["HERDR_CN_HOME"]), self.root / "home")
        self.assertFalse({"HC_SOCKET", "HC_SESSION", "HERDR_CN_CORE_ARCHIVE"} & env.keys())
        self.assertFalse(app.samefile(binaries["herdr-app"]))

    def test_mac_alias_and_signature_check_before_version_probes(self):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as tar:
            member = tarfile.TarInfo("herdr-core")
            member.size, member.mode = 4, 0o755
            tar.addfile(member, io.BytesIO(b"core"))
        self.run_command.side_effect = self.fake_probe
        app = local.prepare({}, local.MAC, self.root, data.getvalue(), self.fake_binaries())
        self.assertEqual(self.run_command.call_args_list[0].args[1:4],
                         ("/usr/bin/codesign", "--verify", "--strict"))
        self.assertEqual((app.parent / "hc").read_bytes(), b"core")

    def fake_binaries(self):
        paths = {name: self.root / name for name in ("hc", "herdr-app", "herdr-cn-report")}
        for name, path in paths.items():
            path.write_bytes(name.encode())
        return paths

    @staticmethod
    def fake_probe(env, program, *args, capture=False):
        if capture:
            if args == ("--help",):
                return b"--spool"
            if program.stem == "herdr-app":
                return f"herdr-app {local.VERSION}".encode()
            return f"hc {local.CORE}".encode()


if __name__ == "__main__":
    unittest.main()
