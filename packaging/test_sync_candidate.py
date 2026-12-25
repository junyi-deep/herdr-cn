"""Offline candidate tests. Synthetic Git objects live only in a temporary repository."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import sync_candidate as sync


DAY = "2026-12-25"
PATCH = sync.REPORT / "candidate.patch"
CLI = Path(sync.__file__).resolve()


class CandidateTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(tmp.name)
        sync.git("init", "-q")
        sync.git("config", "core.autocrlf", "false")
        self.product = {
            "Cargo.toml": '[workspace]\n[package]\nname = "herdr-app"\nversion = "0.3.9"\n',
            "Cargo.lock": 'version = 4\n[[package]]\nname = "herdr-app"\nversion = "0.3.9"\n'
                          '[[package]]\nname = "other"\nversion = "0.3.9"\n',
            "CHANGELOG.md": "# herdr-cn\n\n## [0.3.9] - 2026-12-23\n\n- 旧版本说明\n",
            "THIRD-PARTY-NOTICES": "  herdr-app 0.3.9\n  other 0.3.9\n  herdr-app 0.3.9\n",
        }
        for name, contents in self.product.items():
            Path(name).write_bytes(contents.encode())
        Path(".gitignore").write_bytes(b"/target\n")
        Path("old.bin").write_bytes(bytes(range(256)))
        Path("src").mkdir()
        Path("packaging").mkdir()
        self.pins("1.0.0", "a")
        base = self.fixture()
        Path("old.bin").rename("new.bin")
        Path("other.bin").write_bytes(b"\0\x01")
        self.tip = self.fixture(base)
        sync.git("read-tree", "--reset", "-u", base)
        self.sources = {"app": {"version": "0.3.9", "commit": base},
                        "core": {"version": "1.0.0", "commit": "b" * 40, "release_commit": "a" * 40},
                        "ghostty": {"commit": "7" * 40}}
        self.save_sources()
        self.head = self.fixture(base)
        sync.git("update-ref", "HEAD", self.head)
        sync.REPORT.mkdir(parents=True)
        (sync.REPORT / "cn-base.txt").write_bytes(sync.git("rev-parse", "HEAD"))

    def fixture(self, parent=None):
        sync.git("add", "-A")
        tree = sync.git("write-tree").decode().strip()
        args = ["-p", parent] if parent else []
        return sync.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                        "-c", "commit.gpgsign=false", "commit-tree", tree, *args, "-m", "fixture").decode().strip()

    def pins(self, version, digest):
        Path("src/cn_paths.rs").write_bytes(f'pub const PIN: &str = "{version}";\n'.encode())
        targets = {p: {"sha256": digest * 64, "rust": p} for p in ("windows-amd64", "macos-arm64")}
        Path("packaging/targets.json").write_bytes(json.dumps(targets).encode())

    def save_sources(self):
        Path("upstream.json").write_bytes(json.dumps(self.sources).encode())

    def stage(self, app=False, upgrade=False, track=False):
        if app:
            self.sources["app"]["commit"] = self.tip
            Path("old.bin").rename("new.bin")
            Path("other.bin").write_bytes(b"\0\x01")
        if upgrade:
            self.sources["core"].update(version="1.0.1", release_commit="d" * 40)
            self.pins("1.0.1", "f")
        if track:
            self.sources["core"]["commit"] = "c" * 40
        self.save_sources()
        sync.git("add", "-A")
        patch = sync.git("diff", "--cached", "--binary", "--full-index", "HEAD")
        if patch:
            PATCH.write_bytes(patch)

    def test_none_and_cli_output(self):
        self.stage()
        output = sync.REPORT / "output"
        subprocess.run([sys.executable, "-B", str(CLI), "--day", DAY],
                       env=dict(os.environ, GITHUB_OUTPUT=str(output)), check=True)
        self.assertEqual(dict(line.split("=") for line in output.read_text().splitlines()),
                         dict(kind="none", tree=sync.git("write-tree").decode().strip(),
                              version="0.3.9", base_version="0.3.9"))
        self.assertFalse(PATCH.exists())

    def test_tracking_only(self):
        self.stage(track=True)
        metadata = sync.prepare(DAY)
        self.assertEqual(metadata["kind"], "track")
        self.assertEqual(metadata["version"], "0.3.9")
        self.assertEqual(sync.names("--cached", "HEAD"), {"upstream.json"})

    def test_app_patch_replays_and_rebuilds_byte_for_byte(self):
        self.stage(app=True, track=True)
        initial = PATCH.read_bytes()
        meta = sync.prepare(DAY)
        self.assertEqual((meta["kind"], meta["base_version"], meta["version"]), ("release", "0.3.9", "0.3.10"))
        self.assertIn(self.tip, Path("CHANGELOG.md").read_text(encoding="utf-8"))
        self.assertIn(f"## [0.3.10] - {DAY}", Path("CHANGELOG.md").read_text(encoding="utf-8"))
        self.assertEqual(Path("Cargo.lock").read_text(), self.product["Cargo.lock"].replace("0.3.9", "0.3.10", 1))
        self.assertEqual(Path("THIRD-PARTY-NOTICES").read_text(),
                         "  herdr-app 0.3.10\n  other 0.3.9\n  herdr-app 0.3.10\n")
        patch = PATCH.read_bytes()
        self.assertNotIn(b"rename from", patch)
        self.assertIn(b"GIT binary patch", patch)
        sync.git("restore", "--staged", "--worktree", ".")
        sync.git("apply", "--index", str(PATCH))
        self.assertEqual(sync.git("write-tree").decode().strip(), meta["tree"])
        sync.git("restore", "--staged", "--worktree", ".")
        PATCH.write_bytes(initial)
        sync.git("apply", "--index", str(PATCH))
        self.assertEqual(sync.prepare(DAY), meta)
        self.assertEqual(PATCH.read_bytes(), patch)
        self.assertEqual(sync.git("rev-parse", "HEAD").decode().strip(), self.head)

    def test_core_release_without_head_change(self):
        self.stage(upgrade=True)
        self.assertEqual(sync.prepare(DAY)["kind"], "release")
        self.assertIn("1.0.0 升级到 1.0.1", Path("CHANGELOG.md").read_text(encoding="utf-8"))
        self.assertEqual(sync.names("--cached", "HEAD"), {*sync.PRODUCT, *sync.PINS, "upstream.json"})

    def test_combined_release_increments_once(self):
        self.stage(app=True, upgrade=True, track=True)
        self.assertEqual(sync.prepare(DAY)["version"], "0.3.10")
        notes = Path("CHANGELOG.md").read_text(encoding="utf-8")
        self.assertIn(self.tip, notes)
        self.assertIn("1.0.1", notes)
        with self.assertRaises(ValueError):
            sync.prepare(DAY)

    def test_checkout_and_date_checks(self):
        self.stage(track=True)
        for day in ("2026-02-29", "20261225", "2026-12-25\nextra=value"):
            with self.assertRaises(ValueError):
                sync.prepare(day)
        Path("extra").touch()
        with self.assertRaisesRegex(ValueError, "working tree"):
            sync.prepare(DAY)
        sync.git("add", "extra")
        with self.assertRaisesRegex(ValueError, "Index differs"):
            sync.prepare(DAY)
        (sync.REPORT / "cn-base.txt").write_text(self.tip)
        with self.assertRaisesRegex(ValueError, "another checkout"):
            sync.prepare(DAY)

    def test_staged_product_modification(self):
        Path("Cargo.toml").write_bytes(self.product["Cargo.toml"].replace("0.3.9", "9.0.0").encode())
        self.stage(app=True)
        with self.assertRaisesRegex(ValueError, "staged files"):
            sync.prepare(DAY)

    def test_unrelated_staged_files(self):
        Path("extra").touch()
        self.stage(track=True)
        with self.assertRaisesRegex(ValueError, "staged files"):
            sync.prepare(DAY)

    def test_reject_other_sources_and_moved_tags(self):
        self.sources["ghostty"]["commit"] = "6" * 40
        self.stage(track=True)
        with self.assertRaisesRegex(ValueError, "source change"):
            sync.prepare(DAY)
        self.sources["ghostty"]["commit"] = "7" * 40
        self.sources["core"]["release_commit"] = "5" * 40
        self.stage()
        with self.assertRaisesRegex(ValueError, "Moved Core"):
            sync.prepare(DAY)

    def test_missing_core_files_or_downgrade(self):
        self.sources["core"].update(version="2.0.0", release_commit="8" * 40)
        self.stage()
        with self.assertRaisesRegex(ValueError, "Incomplete Core"):
            sync.prepare(DAY)
        self.sources["core"]["version"] = "0.9.9"
        self.stage()
        with self.assertRaisesRegex(ValueError, "downgrade"):
            sync.prepare(DAY)

    def test_unexpected_app_or_pin_versions(self):
        self.sources["app"]["version"] = "0.4.0"
        self.stage(app=True)
        with self.assertRaisesRegex(ValueError, "disagrees"):
            sync.prepare(DAY)
        self.sources["app"]["version"] = "0.3.9"
        self.sources["core"].update(version="1.0.1", release_commit="8" * 40)
        self.pins("1.0.2", "e")
        self.stage()
        with self.assertRaisesRegex(ValueError, "pin change"):
            sync.prepare(DAY)

    def test_ambiguous_version_files_stop_before_any_product_write(self):
        for name, extra in (("Cargo.lock", '[[package]]\nname = "herdr-app"\nversion = "0.3.8"\n'),
                            ("THIRD-PARTY-NOTICES", "  herdr-app 0.3.8\n"),
                            ("CHANGELOG.md", "## [0.3.10] - 2026-12-25\n")):
            with self.subTest(name=name):
                Path(name).write_bytes((self.product[name] + extra).encode())
                sync.git("update-ref", "HEAD", self.fixture(self.head))
                with self.assertRaises(ValueError):
                    sync.bump("0.3.9", DAY, self.sources, self.sources)
                self.assertEqual(sync.git("status", "--porcelain"), b"")
                Path(name).write_bytes(self.product[name].encode())


if __name__ == "__main__":
    unittest.main()
