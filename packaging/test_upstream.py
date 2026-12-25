"""Offline regression tests for the upstream workflow."""
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import upstream as sync


class UpstreamTest(unittest.TestCase):
    def test_tags(self):
        remote = """tip HEAD
old refs/tags/v0.1.9
commit refs/tags/v0.1.9^{}
new refs/tags/v0.1.10
preview refs/tags/v1.0.0-rc1"""
        self.assertEqual(sync.refs(remote, "0.1.9"), ("tip", "commit", "0.1.10"))
        self.assertEqual(sync.refs(remote, "0.1.10"), ("tip", "new", "0.1.10"))
        self.assertIsNone(sync.refs(remote, "0.1.11")[1])

    def test_moved_core_tag_stops_sync(self):
        with patch.object(sync, "git", return_value=b"tip HEAD\nmoved refs/tags/v1.0.0"):
            with self.assertRaisesRegex(SystemExit, "moved"):
                sync.compare("core", {"repo": "herdrdev/herdr-core", "version": "1.0.0",
                                      "commit": "0" * 40, "release_commit": "original"})

    def checkout(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(tmp.name)
        self.enterContext(patch.object(sync, "ROOT", Path.cwd()))
        self.enterContext(patch.object(sync, "REPORT", Path.cwd() / "target/upstream"))
        self.enterContext(patch.object(sync, "summarize"))
        sync.git("init", "-q")
        sync.git("config", "core.autocrlf", "false")
        sync.git("config", "commit.gpgsign", "false")
        self.manifest = self.release("1.0.0", "a")
        targets = {product: {"core_archive": platform, "sha256": "a" * 64}
                   for product, platform in sync.PLATFORMS.items()}
        self.core = {"version": "1.0.0"}
        methods = ["terminal.run", "server.restart", "server.status"]
        self.base = self.commit({
            ".gitignore": "target/\n",
            "Cargo.toml": '[package]\nversion = "1.0.0"\n',
            "packaging/targets.json": json.dumps(targets),
            sync.CONTRACT: json.dumps({"methods": [{"name": m} for m in methods]}),
            "src/hc.rs": 'pub const GENERATION: u64 = 1;\npub const USES: &[&str] = &["terminal.run"];\n',
            "src/cn_paths.rs": 'pub const PIN: &str = "1.0.0";\n',
            "src/main.rs": "original\n",
            "README.md": "official\n",
        })

    def release(self, version, digit):
        return {"version": version, "generation": 1, "targets": {
            platform: {"url": f"{sync.CORE_URL}/{version}/{platform}", "sha256": digit * 64}
            for platform in sync.PLATFORMS.values()
        }}

    def commit(self, files):
        for path, text in files.items():
            Path(path).parent.mkdir(parents=True, exist_ok=True)
            Path(path).write_bytes(text.encode())
        sync.git("add", ".")
        sync.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                 "commit", "-qm", "fixture")
        return sync.git("rev-parse", "HEAD").decode().strip()

    def inspect(self, changes, local=None, check_current=False, auto=False):
        self.checkout()
        self.tip = self.commit(changes) if changes else self.base
        sync.git("checkout", "-q", "--detach", self.base)
        sources = {"app": {"version": "1.0.0", "commit": self.base},
                   "core": {**self.core, "commit": self.base, "release_commit": self.base}}
        self.cn = self.commit({"upstream.json": json.dumps(sources), **(local or {})})
        with patch.object(sync, "compare", side_effect=[
            (self.base, self.tip, self.base), (self.base, self.base, self.base)
        ]), patch.object(sync, "core_manifest", return_value=self.manifest):
            sync.main(check_current, auto)

    def test_auto_checks_both_binaries_and_contract_before_updating(self):
        with patch.object(sync.sync_core, "check", side_effect=ValueError("archive")) as check:
            with self.assertRaisesRegex(ValueError, "archive"):
                self.inspect({"README.md": "new docs\n"}, auto=True)
            check.assert_called_once_with(self.base, self.base, self.base, self.base, self.manifest,
                                          json.loads(Path("packaging/targets.json").read_text()))
        self.assertFalse((sync.REPORT / "candidate.patch").exists())
        self.assertEqual(json.loads(Path("upstream.json").read_text())["app"]["commit"], self.base)

    def test_auto_no_new_code_no_binary_download(self):
        with patch.object(sync.sync_core, "check") as check:
            self.inspect({}, auto=True)
            check.assert_not_called()

    def test_auto_preserves_all_sensitive_and_ordinary_changes_for_review(self):
        protected = ["Cargo.lock", "crates/lib/build.rs", "Scripts/check", ".github/actions/a",
                     "other/.cargo/config", "api/test", "vendor/herdr-core/lib", "bin/Install.PS1",
                     "src/core_bin/cli_link.rs", "src/mods/cn_bridge.rs", "docs/read.key"]
        with self.assertRaisesRegex(SystemExit, "review.txt"):
            self.inspect({name: "new\n" for name in [*protected, "README.md"]}, auto=True)
        self.assertEqual(set((sync.REPORT / "review.txt").read_text().splitlines()), set(protected))
        self.assertIn("README.md", (sync.REPORT / "host.patch").read_text())
        self.assertFalse(sync.git("diff", "--cached"))

    def test_auto_checks_old_name_modes_and_gitlinks(self):
        self.checkout()
        before = self.commit({"scripts/old": "old\n"})
        sync.git("mv", "scripts/old", "innocent")
        sync.git("update-index", "--chmod=+x", "src/main.rs")
        blob = sync.git("rev-parse", "HEAD:README.md").decode().strip()
        sync.git("update-index", "--add", "--cacheinfo", f"120000,{blob},link")
        sync.git("update-index", "--add", "--cacheinfo", f"160000,{before},module")
        after = sync.git("write-tree").decode().strip()
        self.assertEqual(set(sync.sensitive_changes(before, after)),
                         {b"scripts/old", b"link", b"module", b"src/main.rs"})

    def test_full_patch_preserves_cn_changes_and_updates_baseline(self):
        self.inspect({"src/main.rs": "updated\n", "README.md": "new docs\n"},
                     {"defaults/mods/herdr-team/main.js": "custom\n"})
        candidate = sync.REPORT / "candidate.patch"
        self.assertEqual((sync.REPORT / "cn-base.txt").read_text().strip(), self.cn)
        sync.git("restore", "--staged", "--worktree", ".")
        sync.git("apply", "--index", str(candidate))
        self.assertEqual(Path("src/main.rs").read_text(), "updated\n")
        self.assertEqual(Path("README.md").read_text(), "new docs\n")
        self.assertEqual(Path("defaults/mods/herdr-team/main.js").read_text(), "custom\n")
        self.assertEqual(json.loads(Path("upstream.json").read_text())["app"]["commit"], self.tip)

    def test_patch_audit_distinguishes_overlay_from_upstream_and_keeps_index(self):
        self.checkout()
        path = Path("defaults/mods/untouched/main.js")
        name = path.as_posix()
        pin = self.commit({name: "original\n"})
        self.commit({"defaults/mods/sheet-side/extension.js": "cn only\n"})
        Path("src/main.rs").write_bytes(b"original\r\n")
        path.write_bytes(b"first\n")
        sync.git("add", name)
        index = sync.git("diff", "--cached", "--binary")
        path.write_bytes(b"first\nsecond\n")
        root = Path.cwd()
        self.assertEqual(sync.cn_patches.measure(root, root, pin), {name: (2, 1)})
        with self.assertRaisesRegex(SystemExit, "untouched/main.js"):
            sync.cn_patches.audit(root, root, pin, root / "audit.txt")
        self.assertEqual(sync.git("diff", "--cached", "--binary"), index)
        self.assertEqual(path.read_bytes(), b"first\nsecond\n")
        path.unlink()
        with self.assertRaisesRegex(SystemExit, "missing or replaced"):
            sync.cn_patches.measure(root, root, pin)

    def test_excess_patch_stops_trial_before_baseline_changes(self):
        with self.assertRaisesRegex(SystemExit, "src/main.rs"):
            self.inspect({"README.md": "updated\n"}, {"src/main.rs": "custom\n" * 175})
        self.assertIn("src/main.rs", (sync.REPORT / "cn-patches.txt").read_text())
        self.assertFalse((sync.REPORT / "candidate.patch").exists())
        self.assertEqual(json.loads(Path("upstream.json").read_text())["app"]["commit"], self.base)

    def test_review_keeps_all_changes_in_patch_and_blocks_baseline(self):
        self.inspect_review({".github/workflows/ci.yml": "new", "packaging/release.py": "changed",
                             "README.md": "changed", "src/main.rs": "updated\n"})

    def inspect_review(self, changes):
        with self.assertRaisesRegex(SystemExit, "review.txt"):
            self.inspect(changes)
        full = (sync.REPORT / "host.patch").read_text()
        for path in changes:
            self.assertIn(path, full)
        self.assertTrue((sync.REPORT / "review.txt").read_text().strip())
        self.assertFalse((sync.REPORT / "candidate.patch").exists())
        self.assertFalse(sync.git("diff", "--cached"))

    def test_submodule_requires_review(self):
        self.inspect_review({".gitmodules": "changed"})

    def test_core_source_cannot_be_imported_by_app_patch(self):
        self.inspect_review({"vendor/herdr-core/src/lib.rs": "example"})

    def test_merged_app_must_work_with_bundled_core(self):
        with self.assertRaisesRegex(SystemExit, "terminal.new"):
            self.inspect({"src/hc.rs": 'pub const USES: &[&str] = &["terminal.new"];\n'})
        self.assertFalse((sync.REPORT / "candidate.patch").exists())

    def test_conflict_stops_before_build(self):
        with self.assertRaisesRegex(SystemExit, "conflict"):
            self.inspect({"src/main.rs": "official\n"}, {"src/main.rs": "local\n"})
        self.assertIn("src/main.rs", (sync.REPORT / "conflicts.txt").read_text())
        self.assertFalse((sync.REPORT / "candidate.patch").exists())

    def test_release_requires_latest_app(self):
        with self.assertRaisesRegex(SystemExit, "pending"):
            self.inspect({"README.md": "updated\n"}, check_current=True)

    def test_current_release_needs_no_candidate(self):
        self.inspect({}, check_current=True)
        self.assertFalse((sync.REPORT / "candidate.patch").exists())

    def test_core_upgrade_changes_only_references(self):
        self.checkout()
        sync.pin_core(self.core, self.release("1.1.0", "b"))
        self.assertEqual(self.core["version"], "1.1.0")
        self.assertIn('"1.1.0"', Path("src/cn_paths.rs").read_text())
        targets = json.loads(Path("packaging/targets.json").read_text())
        self.assertEqual([t["sha256"] for t in targets.values()], ["b" * 64] * 2)
        self.assertEqual(sync.git("diff", "--cached", "--name-only").splitlines(),
                         [b"packaging/targets.json", b"src/cn_paths.rs"])

    def test_reject_invalid_core_before_writes(self):
        self.checkout()
        incomplete = self.release("1.1.0", "b")
        del incomplete["targets"]["windows-x86_64"]
        foreign = self.release("1.1.0", "b")
        foreign["targets"]["macos-aarch64"]["url"] = "https://example.org/other"
        for manifest in (incomplete, foreign, {**self.manifest, "generation": 2},
                         self.release("1.0.0", "b"), self.release("0.9.0", "d")):
            with self.assertRaises((KeyError, SystemExit)):
                sync.pin_core(self.core, manifest)
            self.assertFalse(sync.git("status", "--porcelain"))


if __name__ == "__main__":
    unittest.main()
