"""Offline checks for CI receipts and the boundary between a miss and a bad hit."""
import json
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import Mock, patch
from urllib.parse import parse_qs, urlsplit

import ci_native as ci
import package
from package import MAC, WIN

SHA = "a" * 40
DIGEST = "b" * 64


def run_record(branch="main", workflow="ci"):
    return {
        "id": 53, "run_attempt": 2, "path": f".github/workflows/{workflow}.yml",
        "event": "push", "head_branch": branch, "head_sha": SHA,
        "repository": {"id": 125, "full_name": ci.REPO},
        "head_repository": {"id": 125, "full_name": ci.REPO},
        "status": "completed", "conclusion": "success",
    }


def artifact(run, target, digest=DIGEST):
    return {
        "name": ci.receipt(run, target, digest), "expired": False, "size_in_bytes": 512,
        "workflow_run": {"id": run["id"], "repository_id": 125, "head_repository_id": 125,
                         "head_branch": run["head_branch"], "head_sha": SHA},
    }


class NativeReceiptTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(patch.object(package, "ROOT", self.root))
        self.enterContext(patch.object(package, "metadata", return_value={"app_commit": SHA}))
        self.enterContext(patch.dict(os.environ, {
            "GITHUB_REPOSITORY": ci.REPO, "GITHUB_SHA": SHA, "GITHUB_EVENT_NAME": "push",
            "GITHUB_RUN_ID": "53", "GITHUB_RUN_ATTEMPT": "2",
            "GITHUB_OUTPUT": str(self.root / "output"),
        }, clear=True))
        self.origin("release", "refs/tags/v" + package.VERSION)
        self.run_info = run_record()
        self.win = artifact(self.run_info, WIN)
        self.mac = artifact(self.run_info, MAC, "c" * 64)
        self.key = self.win["name"]

    def origin(self, workflow, ref):
        os.environ.update(GITHUB_REF=ref, GITHUB_WORKFLOW_REF=f"{ci.REPO}/.github/workflows/{workflow}.yml@{ref}")

    def lookup(self, *items, runs=None, count=None):
        def fetch(path):
            url = urlsplit(path)
            if url.path == "workflows/ci.yml/runs":
                query = parse_qs(url.query)
                self.assertEqual(query["head_sha"], [SHA])
                self.assertEqual(query["event"], ["push"])
                self.assertEqual(query["branch"], ["main"])
                return {"workflow_runs": [self.run_info] if runs is None else runs}
            self.assertEqual(url.path, "runs/53/artifacts")
            return {"total_count": len(items) if count is None else count, "artifacts": items}
        return ci.lookup(SHA, WIN, fetch=fetch)

    def test_main_success_uses_latest_run_and_only_its_current_attempt(self):
        old = {**self.run_info, "run_attempt": 1}
        previous = {**self.run_info, "id": 52}
        result = self.lookup(self.win, self.mac, artifact(old, WIN), {"name": "package-windows-amd64"},
                             runs=[self.run_info, previous])
        self.assertEqual(result, (f"{ci.PREFIX}53-2-{WIN}-{DIGEST}", DIGEST))
        self.assertIsNone(self.lookup(self.win, artifact(old, MAC)))
        self.assertIsNone(self.lookup(self.win, artifact(previous, MAC)))
        self.assertIsNone(self.lookup(runs=[]))
        self.assertIsNone(self.lookup(self.win, {**self.mac, "expired": True}))
        self.assertIsNone(self.lookup({**self.win, "expired": True}, self.mac))

    def test_tag_waits_for_same_commit_and_does_not_accept_failed_or_foreign_ci(self):
        def runs(**change):
            return {"workflow_runs": [dict(self.run_info, **change)]}

        fetch = Mock(side_effect=[{"workflow_runs": []}, runs(status="queued", conclusion=None),
                                  runs(status="in_progress", conclusion=None), runs()])
        with patch.object(ci.time, "sleep") as sleep:
            ci.wait_for_main(fetch)
        self.assertEqual(sleep.call_count, 3)
        for bad in (runs(conclusion="failure"), runs(conclusion="cancelled"), runs(head_sha="c" * 40)):
            with patch.object(ci.time, "sleep") as sleep, self.assertRaises(ValueError):
                ci.wait_for_main(Mock(return_value=bad))
            sleep.assert_not_called()
        with patch.object(ci.time, "monotonic", side_effect=[0, 0, 7201]), patch.object(ci.time, "sleep"):
            with self.assertRaises(TimeoutError):
                ci.wait_for_main(Mock(side_effect=ConnectionError()))

    def test_reject_untrusted_or_unsuccessful_run_even_with_older_success(self):
        previous = {**self.run_info, "id": 52}
        for change in (
            {"event": "pull_request"}, {"head_sha": "f" * 40}, {"head_branch": ci.BENCH},
            {"path": ".github/workflows/native.yml"}, {"status": "in_progress"},
            {"conclusion": "failure"}, {"conclusion": "cancelled"}, {"run_attempt": 0},
            {"head_repository": {"id": 126, "full_name": ci.REPO}},
            {"repository": {"id": 125, "full_name": "fork/herdr-cn"}},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.lookup(self.win, self.mac, runs=[previous, {**self.run_info, **change}])

    def test_reject_incomplete_duplicate_malformed_or_foreign_receipts(self):
        with self.assertRaises(ValueError):
            self.lookup(self.win, self.mac, count=3)
        with self.assertRaises(ValueError):
            self.lookup(self.win, self.mac, artifact(self.run_info, WIN, "d" * 64))
        for change in (
            {"expired": "false"}, {"size_in_bytes": 0}, {"name": self.key[:-1]},
            {"name": self.key.replace(WIN, "windows-arm64")},
        ):
            with self.subTest(change=change), self.assertRaises(ValueError):
                self.lookup({**self.win, **change}, self.mac)
        for key, value in (("head_sha", "e" * 40), ("head_branch", "other"), ("id", 52),
                           ("repository_id", 126), ("head_repository_id", 126)):
            with self.subTest(key=key), self.assertRaises(ValueError):
                self.lookup({**self.win, "workflow_run": {**self.win["workflow_run"], key: value}}, self.mac)

    def test_push_context_binds_commit_workflow_and_ref(self):
        self.assertEqual(ci.context("release"), SHA)
        self.origin("ci", "refs/heads/main")
        with patch.object(ci.native_bundle, "transfer", return_value=DIGEST) as transfer:
            ci.publish_receipt(WIN, "ci")
            transfer.assert_called_once_with(WIN, restore=False)
        self.assertEqual((self.root / "output").read_text().splitlines(), ["key=" + self.key])
        for change in (
            {"GITHUB_EVENT_NAME": "pull_request"}, {"GITHUB_SHA": "0" * 40},
            {"GITHUB_REPOSITORY": "fork/herdr-cn"}, {"GITHUB_REF": "refs/heads/fork"},
            {"GITHUB_WORKFLOW_REF": f"{ci.REPO}/.github/workflows/other.yml@refs/heads/main"},
        ):
            with self.subTest(change=change), patch.dict(os.environ, change), self.assertRaises(ValueError):
                ci.context("ci")
        with self.assertRaises(ValueError):
            ci.context("release")

    def test_only_an_explicit_main_dispatch_can_produce_receipts(self):
        os.environ.update(GITHUB_EVENT_NAME="workflow_dispatch", SYNC_SHA=SHA)
        self.origin("ci", "refs/heads/main")
        with patch.object(ci.native_bundle, "transfer", return_value=DIGEST):
            ci.publish_receipt(WIN, "ci")
        self.assertEqual((self.root / "output").read_text().strip(), "key=" + self.key)
        for bad in ({"SYNC_SHA": ""}, {"SYNC_SHA": "b" * 40}, {"GITHUB_SHA": SHA.upper()},
                    {"GITHUB_REPOSITORY": "other/repo"}, {"GITHUB_EVENT_NAME": "workflow_run"}):
            with self.subTest(bad=bad), patch.dict(os.environ, bad), self.assertRaises(ValueError):
                ci.context("ci")
        for workflow, ref, mode in (("ci", "refs/tags/main", "ci"),
                                    ("ci", "refs/heads/other", "ci"),
                                    ("release", "refs/heads/main", "release"),
                                    ("release", "refs/tags/v9.99.9", "release"),
                                    ("cn-benchmark", "refs/heads/" + ci.BENCH, "trial")):
            self.origin(workflow, ref)
            with self.subTest(ref=ref), self.assertRaises(ValueError):
                ci.context(mode)

    def test_dispatch_checks_remote_main_tag_collisions_and_stable_version(self):
        previous, tag, old = "v0.9.9", "v0.9.10", "c" * 40
        refs = {"refs/heads/main": SHA, "refs/tags/" + previous: old,
                "refs/tags/" + tag: "d" * 40, "refs/tags/" + tag + "^{}": SHA}

        def check(changes=None, latest=previous, release=True):
            listing = "".join(f"{v}\t{k}\n" for k, v in {**refs, **(changes or {})}.items() if v)
            with patch.object(package, "VERSION", tag[1:]), \
                    patch.object(ci.subprocess, "check_output", side_effect=[listing, latest]) as cmd:
                ci.check_refs(SHA, release=release)
                self.assertEqual(cmd.call_count, 2 if release else 1)

        check()
        check(release=False)
        for changes in ({"refs/heads/main": old}, {"refs/tags/main": SHA},
                        {"refs/heads/" + tag: SHA}, {"refs/tags/" + tag: None},
                        {"refs/tags/" + tag: SHA, "refs/tags/" + tag + "^{}": None},
                        {"refs/tags/" + tag + "^{}": old}, {"refs/tags/v0.9.11": old},
                        {"refs/tags/v1.0.0": SHA}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                check(changes)
        for latest in (tag, "v0.10.0", "unknown"):
            with self.subTest(latest=latest), self.assertRaises(ValueError):
                check(latest=latest)

    def test_dispatch_requires_current_attempt_jobs_and_both_receipts(self):
        run = dict(self.run_info, event="workflow_dispatch")
        names = ["upstream-rules", "verify / pipeline-tests",
                 "verify / native (macos-arm64, macos-15, aarch64-apple-darwin)",
                 "verify / native (windows-amd64, windows-2022, x86_64-pc-windows-msvc)"]
        jobs = [dict(name=name, run_id=53, run_attempt=2, head_sha=SHA, status="completed",
                     conclusion="success") for name in names]

        def verify(*, runs=(run,), checks=jobs, artifacts=None, count=None):
            def fetch(path):
                url = urlsplit(path)
                if url.path == "workflows/ci.yml/runs":
                    self.assertEqual(parse_qs(url.query), dict(branch=["main"], event=["workflow_dispatch"],
                                                               head_sha=[SHA], per_page=["10"]))
                    return {"workflow_runs": runs}
                if url.path == "runs/53/attempts/2/jobs":
                    return {"total_count": count or len(checks), "jobs": checks}
                self.assertEqual(url.path, "runs/53/artifacts")
                items = [self.mac, self.win] if artifacts is None else artifacts
                return {"total_count": len(items), "artifacts": items}
            return ci.verify_dispatch(SHA, 53, 2, fetch=fetch)

        self.assertEqual(verify(), {MAC: (self.mac["name"], "c" * 64), WIN: (self.key, DIGEST)})
        with self.assertRaises(ValueError):
            verify(runs=[])
        with patch.dict(os.environ, GITHUB_REPOSITORY_ID="126"), self.assertRaises(ValueError):
            verify()
        for change in ({"id": 54}, {"run_attempt": 3}, {"event": "push"}, {"head_branch": "other"},
                       {"path": ".github/workflows/release.yml"}, {"head_sha": "b" * 40},
                       {"status": "in_progress"}, {"conclusion": "failure"},
                       {"repository": {"id": 126, "full_name": ci.REPO}}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify(runs=[dict(run, **change), dict(run, id=52)])
        for index in range(len(jobs)):
            with self.subTest(missing=names[index]), self.assertRaises(ValueError):
                verify(checks=jobs[:index] + jobs[index + 1:])
        for change in ({"run_attempt": 1}, {"run_id": 52}, {"head_sha": "b" * 40},
                       {"status": "queued"}, {"conclusion": "skipped"}, {"name": "upstream-rules"}):
            with self.subTest(change=change), self.assertRaises(ValueError):
                verify(checks=jobs[:-1] + [dict(jobs[-1], **change)])
        with self.assertRaises(ValueError):
            verify(count=5)
        for items in ([self.mac], [self.win], [self.mac, dict(self.win, expired=True)],
                      [self.mac, artifact(dict(run, run_attempt=1), WIN)], [self.mac, self.win, self.win]):
            with self.subTest(receipts=len(items)), self.assertRaises(ValueError):
                verify(artifacts=items)

    def test_release_dispatch_rechecks_identity_and_never_falls_back_on_invalid_proof(self):
        os.environ.update(GITHUB_EVENT_NAME="workflow_dispatch", SYNC_SHA=SHA, CI_RUN_ID="53", CI_ATTEMPT="2")
        with patch.object(ci, "verify_dispatch", return_value={WIN: (self.key, DIGEST)}) as verify, \
                patch.object(ci, "check_refs") as refs, patch.object(ci, "output") as output:
            ci.check_dispatch("release")
            verify.assert_called_once_with(SHA, 53, 2)
            refs.assert_called_once_with(SHA, release=True)
            ci.select(WIN, "release")
            self.assertEqual(verify.call_count, 2)
            output.assert_called_once_with(key=self.key, digest=DIGEST)
            for bad in ({"CI_RUN_ID": ""}, {"CI_ATTEMPT": "0"}, {"CI_ATTEMPT": "1\n"},
                        {"CI_RUN_ID": "53.0"}, {"SYNC_SHA": ""}, {"GITHUB_EVENT_NAME": "push"}):
                with self.subTest(bad=bad), patch.dict(os.environ, bad), self.assertRaises(ValueError):
                    ci.check_dispatch("release")
            self.assertEqual(verify.call_count, 2)
            for error in (ConnectionError, TimeoutError, ValueError):
                verify.side_effect = error
                with self.subTest(error=error), self.assertRaises(error):
                    ci.select(WIN, "release")
            self.assertEqual(output.call_count, 1)
        with self.assertRaisesRegex(ValueError, "Automatic signers"):
            ci.restore(WIN, "release")

    def test_only_miss_or_api_outage_may_fall_back(self):
        with patch.object(ci, "lookup", side_effect=[None, TimeoutError(), ConnectionError(), ValueError()]), \
                patch.object(ci, "output") as output:
            for _ in range(3):
                ci.select(WIN, "release")
            with self.assertRaises(ValueError):
                ci.select(WIN, "release")
            output.assert_not_called()
        with patch.object(ci, "lookup", return_value=(self.key, DIGEST)), patch.object(ci, "output") as output:
            ci.select(WIN, "release")
            output.assert_called_once_with(key=self.key, digest=DIGEST)

    def test_api_rate_limits_and_outages_are_distinct_from_invalid_responses(self):
        with patch.object(ci.http.client, "HTTPSConnection") as connection:
            response = connection.return_value.getresponse.return_value
            for status in (403, 429, 503):
                response.status = status
                with self.subTest(status=status), self.assertRaises(ConnectionError):
                    ci.get("runs/53")
            for status, body in ((404, b"{}"), (200, b"invalid"), (200, b" " * 2_000_001)):
                response.status = status
                response.read.return_value = body
                with self.subTest(status=status), self.assertRaises(ValueError):
                    ci.get("runs/53")

    def test_restore_requires_exact_matching_key_and_verified_bytes(self):
        os.environ.update(EXACT_HIT="true", MATCHED_KEY=self.key, EXPECTED_KEY=self.key, MANIFEST_SHA=DIGEST)
        with patch.object(ci.native_bundle, "transfer") as transfer, patch.object(ci, "output") as output:
            with patch.dict(os.environ, MATCHED_KEY="unrelated"), self.assertRaises(ValueError):
                ci.restore(WIN, "release")
            with patch.dict(os.environ, EXACT_HIT="false"), self.assertRaises(ValueError):
                ci.restore(WIN, "release")
            transfer.assert_not_called()
            transfer.side_effect = ValueError("corrupt binary")
            with self.assertRaises(ValueError):
                ci.restore(WIN, "release")
            output.assert_not_called()
            transfer.side_effect = None
            ci.restore(WIN, "release")
            transfer.assert_called_with(WIN, restore=True, digest=DIGEST)
            output.assert_called_once_with(ready="true")

    def test_clean_cache_miss_rebuilds_but_partial_files_stop_release(self):
        with patch.object(ci, "output") as output:
            ci.restore(WIN, "release")
            (self.root / "target/cn-native").mkdir(parents=True)
            with self.assertRaises(ValueError):
                ci.restore(WIN, "release")
            output.assert_not_called()

    def test_rehearsal_is_scoped_to_current_run_and_cannot_rebuild_on_miss(self):
        self.origin("cn-benchmark", "refs/heads/" + ci.BENCH)
        record = {**run_record(ci.BENCH, "cn-benchmark"), "status": "in_progress", "conclusion": None}
        items = [artifact(record, t) for t in (MAC, WIN)]
        checks = [dict(name=n, run_id=53, run_attempt=2, head_sha=SHA, status="completed", conclusion="success")
                  for n in ("full / pipeline-tests", "upstream",
                            "full / native (windows-amd64, windows-2022, x86_64-pc-windows-msvc)",
                            "full / native (macos-arm64, macos-15, aarch64-apple-darwin)")]

        def replay(run, jobs):
            fetch = Mock(side_effect=[run, {"total_count": len(jobs), "jobs": jobs},
                                      {"total_count": 2, "artifacts": items}])
            return ci.lookup(SHA, WIN, replay=53, fetch=fetch)

        for state in ("queued", "in_progress"):
            current = dict(record, status=state)
            self.assertEqual(replay(current, checks), (self.key, DIGEST))
            for bad in ({"conclusion": "failure"}, {"head_sha": "f" * 40}, {"run_attempt": 1},
                        {"run_id": 1}, {"status": "queued"}, {"name": "upstream"}):
                with self.subTest(state=state, bad=bad), self.assertRaises(ValueError):
                    replay(current, checks[:-1] + [dict(checks[-1], **bad)])
            with self.assertRaises(ValueError):
                replay(current, checks[:-1])
        for change in ({"status": "completed"}, {"run_attempt": 1}, {"conclusion": "cancelled"}):
            with self.assertRaises(ValueError):
                replay(dict(record, **change), checks)
        with self.assertRaises(ValueError):
            ci.lookup(SHA, WIN, replay=54, fetch=Mock(return_value=record))
        with patch.object(ci, "lookup", return_value=None), self.assertRaises(RuntimeError):
            ci.select(WIN, "replay")
        with self.assertRaises(ValueError):
            ci.restore(WIN, "replay")

    def test_pty_requires_the_exact_test_and_uses_verified_helpers(self):
        helpers = self.root / "verify/Herdr CN.app/Contents/MacOS"
        with patch.object(package, "WORK", self.root), patch.object(ci.subprocess, "check_output") as listing, \
                patch.object(ci.subprocess, "run") as run:
            listing.return_value = "0 tests"
            with self.assertRaises(ValueError):
                ci.smoke_pty()
            run.assert_not_called()
            listing.return_value = f"{ci.PTY}: test\n"
            ci.smoke_pty()
            env = run.call_args.kwargs["env"]
            self.assertEqual(Path(env["HERDR_CN_TEST_CORE"]), helpers / "herdr-core")
            self.assertEqual(Path(env["HERDR_CN_TEST_REPORT"]), helpers / "herdr-cn-report")
            self.assertTrue(run.call_args.kwargs["check"])

    def test_stage_pty_selects_one_cargo_test_in_target_deps(self):
        build = self.root / "target" / package.TARGETS[MAC]["rust"] / "release"
        exe = build / "deps/herdr_app-fixture"
        exe.parent.mkdir(parents=True)
        exe.write_bytes(b"test binary")
        record = {"reason": "compiler-artifact", "target": {"name": "herdr-app"},
                  "profile": {"test": True}, "executable": str(exe)}
        with patch.object(ci.subprocess, "check_output") as cargo:
            for records in ([], [record, record], [{**record, "executable": str(self.root / "other")}]):
                cargo.return_value = b"\n".join(json.dumps(r).encode() for r in records)
                with self.assertRaises(ValueError):
                    ci.pty_binary()
            cargo.return_value = json.dumps(record).encode()
            ci.pty_binary()
            self.assertEqual((build / "herdr-pty-tests").read_bytes(), exe.read_bytes())


if __name__ == "__main__":
    unittest.main()
