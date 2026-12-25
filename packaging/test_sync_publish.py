"""Exercise guarded writes against a temporary bare repository, with no GitHub access."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch, call
from urllib.parse import parse_qs, urlparse

import sync_publish as sync


class PromoteTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.addCleanup(os.chdir, Path.cwd())
        os.chdir(tmp.name)
        origin = str(Path.cwd() / "remote.git")
        self.enterContext(patch.object(sync, "ORIGIN", origin))
        self.enterContext(patch.object(sync.upstream, "summarize"))
        self.enterContext(patch.dict(os.environ, {
            "GIT_AUTHOR_NAME": "Testing", "GIT_COMMITTER_NAME": "Testing",
            "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z", "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
            "GIT_AUTHOR_EMAIL": "test@example.invalid", "GIT_COMMITTER_EMAIL": "test@example.invalid",
            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
            "GITHUB_OUTPUT": str(Path.cwd() / "output"),
            "GITHUB_REF": sync.MAIN, "GITHUB_REPOSITORY": sync.REPO,
            "GITHUB_WORKFLOW_REF": f"{sync.REPO}/.github/workflows/sync.yml@{sync.MAIN}",
            "GITHUB_EVENT_NAME": "schedule", "SYNC_ENABLED": "true",
            "RUNNER_TEMP": str(Path.cwd()), "BASE_VERSION": "1.2.3", "SYNC_VERSION": "1.2.4",
            "SYNC_KIND": "release", "CI_RUN_ID": "55", "CI_ATTEMPT": "2"}))
        self.report = Path.cwd() / "upstream"
        self.report.mkdir()
        sync.git("init", "--bare", "--quiet", origin)
        sync.git("init", "--quiet", "-b", "main", "work")
        os.chdir("work")
        self.cargo = Path("Cargo.toml")
        self.cargo.write_text('[package]\nversion = "1.2.3"\n')
        Path("upstream.json").write_text("{}")
        sync.git("add", ".")
        sync.git("commit", "-qm", "baseline")
        self.base = os.environ["GITHUB_SHA"] = sync.git("rev-parse", "HEAD")
        sync.git("tag", "v1.2.3")
        sync.git("push", "-q", origin, "main", "v1.2.3")
        (self.report / "cn-base.txt").write_text(self.base)
        self.api = self.enterContext(patch.object(sync, "api", side_effect=self.fixture))
        self.sources = self.enterContext(patch.object(sync, "check_sources"))

    @staticmethod
    def fixture(path, data=None):
        if path == "releases/latest":
            return {"tag_name": "v1.2.3", "draft": False, "prerelease": False}
        if path == "releases?per_page=100":
            return []
        if path.startswith("actions/caches?"):
            key = parse_qs(urlparse(path).query)["key"][0]
            return {"actions_caches": [{"key": key, "ref": sync.MAIN, "size_in_bytes": 100}]}
        if "/runs?" in path:
            return {"workflow_runs": []}
        if path.endswith("/dispatches"):
            return {"workflow_run_id": 55}
        raise AssertionError("Unexpected request " + path)

    def candidate(self, track=False):
        if track:
            os.environ.update(SYNC_KIND="track", SYNC_VERSION="1.2.3")
        else:
            self.cargo.write_text('[package]\nversion = "1.2.4"\n')
        Path("upstream.json").write_text('{"updated":true}\n')
        sync.git("add", ".")
        os.environ["SYNC_TREE"] = sync.git("write-tree")
        (self.report / "candidate.patch").write_bytes(
            sync.subprocess.check_output(["git", "diff", "--cached", "--binary", "--full-index"]))
        sync.git("restore", "--source=HEAD", "--staged", "--worktree", ".")

    def promote(self):
        self.candidate()
        sync.main("integrate")
        sha = sync.refs()[sync.MAIN]
        self.assertNotEqual(sha, self.base)
        self.sources.assert_called_once_with(sha)
        self.assertEqual(Path(os.environ["GITHUB_OUTPUT"]).read_text().strip(), f"sha={sha}")
        self.assertIn("1.2.3", self.cargo.read_text())
        self.assertEqual(sync.git("rev-parse", sha + "^{tree}"), os.environ["SYNC_TREE"])
        os.environ["SYNC_SHA"] = sha
        sync.git("restore", "--staged", ".")
        return sha

    def test_track_only_main_no_tag(self):
        self.candidate(track=True)
        sync.main("integrate")
        refs = sync.refs()
        self.assertNotEqual(refs[sync.MAIN], self.base)
        self.assertEqual(set(refs), {sync.MAIN, "refs/tags/v1.2.3"})
        self.assertEqual(sync.git("diff", "--name-only", self.base, refs[sync.MAIN]), "upstream.json")
        with self.assertRaisesRegex(ValueError, "Tracking"):
            sync.tag_main(self.base, refs[sync.MAIN], "1.2.3", "1.2.3", "", "55", "2")

    def test_real_push_dispatch_and_annotated_tag(self):
        sha = self.promote()
        self.assertEqual(sync.dispatch("ci", sha, "1.2.3", "1.2.4"), 55)
        self.assertIn(call("actions/workflows/ci.yml/dispatches",
                           {"ref": "main", "inputs": {"sync_sha": sha}}), self.api.mock_calls)
        with patch.object(sync.ci_native, "verify_dispatch") as receipts:
            receipts.return_value = {platform: (platform, "digest") for platform in sync.upstream.PLATFORMS}
            sync.main("tag")
            receipts.assert_called_once_with(sha, 55, 2)
        self.assertEqual(sync.refs()["refs/tags/v1.2.4^{}"], sha)
        self.assertEqual(sync.dispatch("release", sha, "1.2.3", "1.2.4"), 55)
        self.assertIn(call("actions/workflows/release.yml/dispatches", {
            "ref": "v1.2.4", "inputs": {"sync_sha": sha, "ci_run_id": "55", "ci_attempt": "2"}}),
            self.api.mock_calls)

    def test_missing_receipts_never_tag(self):
        self.promote()
        with patch.object(sync.ci_native, "verify_dispatch", side_effect=ValueError("missing receipts")):
            with self.assertRaisesRegex(ValueError, "receipts"):
                sync.main("tag")
        self.assertNotIn("refs/tags/v1.2.4", sync.refs())

    def test_retry_reconstructs_only_the_same_commit_and_tag(self):
        sha = self.promote()
        with patch.object(sync, "push") as push:
            sync.main("integrate")
            push.assert_not_called()
        sync.git("restore", "--staged", ".")
        with patch.object(sync.ci_native, "verify_dispatch") as receipts:
            receipts.return_value = {platform: (platform, "digest") for platform in sync.upstream.PLATFORMS}
            sync.main("tag")
            tag = sync.refs()["refs/tags/v1.2.4"]
            sync.git("tag", "-d", "v1.2.4")
            with patch.object(sync, "push") as push:
                sync.main("tag")
                push.assert_not_called()
        self.assertEqual(sync.refs()["refs/tags/v1.2.4"], tag)
        self.assertEqual(sync.refs()[sync.MAIN], sha)
        os.environ["GIT_COMMITTER_DATE"] = "2026-01-01T00:00:01Z"
        with self.assertRaisesRegex(ValueError, "main changed"):
            sync.main("integrate")

    def test_missing_or_unrelated_cache_is_not_enough_to_tag(self):
        names = list(sync.upstream.PLATFORMS)
        receipts = {name: (name, "digest") for name in names}
        good = {"key": names[0], "ref": sync.MAIN, "size_in_bytes": 123}
        for wrong in (dict(size_in_bytes=0), dict(ref="refs/tags/test"), dict(key=names[1] + "-old")):
            self.api.side_effect = [{"actions_caches": [good]},
                                    {"actions_caches": [{**good, "key": names[1], **wrong}]}]
            with self.assertRaisesRegex(ValueError, "cache"):
                sync.check_caches(receipts)

    def test_wrong_tree_never_pushes(self):
        self.candidate()
        os.environ["SYNC_TREE"] = "b" * 40
        with self.assertRaisesRegex(ValueError, "tree"):
            sync.main("integrate")
        self.assertEqual(sync.refs()[sync.MAIN], self.base)

    def test_upstream_advanced_never_pushes(self):
        self.candidate()
        self.sources.side_effect = ValueError("stale pin")
        with self.assertRaisesRegex(ValueError, "stale pin"):
            sync.main("integrate")
        self.assertEqual(sync.refs()[sync.MAIN], self.base)

    def test_disabled_foreign_or_wrong_checkout(self):
        self.assertEqual(sync.context(), self.base)
        for field in ("GITHUB_SHA", "GITHUB_REPOSITORY", "GITHUB_WORKFLOW_REF", "GITHUB_REF",
                      "GITHUB_EVENT_NAME", "SYNC_ENABLED"):
            with self.subTest(field=field), patch.dict(os.environ, {field: "false"}):
                with self.assertRaises(ValueError):
                    sync.context()

    def test_reject_ref_races_and_wrong_versions(self):
        for delta in ({sync.MAIN: "stale"}, {"refs/heads/v1.2.4": "other"},
                      {"refs/tags/main": "other"}, {"refs/tags/v1.2.4": "exists"},
                      {"refs/tags/v1.3.0": "newer"}):
            with patch.object(sync, "refs", return_value={**sync.refs(), **delta}):
                with self.assertRaises(ValueError):
                    sync.current(self.base, "1.2.3", "1.2.4")
        with self.assertRaisesRegex(ValueError, "patch"):
            sync.current(self.base, "1.2.3", "1.2.5")
        with self.assertRaisesRegex(ValueError, "latest tag"):
            sync.current(self.base, "1.2.3", "1.2.4", tagged=True)
        self.api.side_effect = [self.fixture("releases/latest"), [{"tag_name": "v1.2.4"}]]
        with self.assertRaisesRegex(ValueError, "draft"):
            sync.current(self.base, "1.2.3", "1.2.4")

    def test_dispatch_retry_only_attaches_to_existing_run(self):
        self.api.side_effect = [{"workflow_runs": [{"id": 77}, {"id": 55}]}]
        self.assertEqual(sync.dispatch("ci", self.base, "1.2.3", "1.2.4"), 77)
        self.api.assert_called_once()

    def test_failed_or_wrong_workflow_cannot_pass(self):
        repo = {"id": 1, "full_name": sync.REPO}
        run = dict(event="workflow_dispatch", path=".github/workflows/ci.yml", repository=repo,
                   head_repository=repo, id=55, head_branch="main", head_sha=self.base,
                   status="completed", conclusion="success", run_attempt=2)
        for delta in (dict(id=56), dict(event="push"), dict(path="unexpected"), dict(head_sha="stale"),
                      dict(head_repository={**repo, "id": 2}), dict(head_branch="other"),
                      dict(conclusion="failure"), dict(conclusion="cancelled")):
            self.api.side_effect = [{**run, **delta}]
            with self.assertRaises(ValueError):
                sync.wait("ci", self.base, "1.2.4", 55)
        self.assertFalse(Path(os.environ["GITHUB_OUTPUT"]).exists())
        self.api.side_effect = [{**run, "status": "queued"}, run]
        with patch.object(sync.time, "sleep"):
            sync.wait("ci", self.base, "1.2.4", 55)
        self.assertEqual(Path(os.environ["GITHUB_OUTPUT"]).read_text(), "run_id=55\nattempt=2\n")


if __name__ == "__main__":
    unittest.main()
