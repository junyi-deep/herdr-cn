"""No network or persistent keys. Simulate the release coordinator's write boundary."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import package
import publish
import release
import verify_release

COMMIT = "1" * 40
TREE = "2" * 40
BASE = "3" * 40


class CoordinatorTests(unittest.TestCase):
    def setUp(self):
        self.trace = []

        def local(*args):
            self.trace.append(args)
            if args == ("symbolic-ref", "HEAD"):
                return publish.MAIN
            if args == ("rev-parse", COMMIT + "^{tree}"):
                return TREE
            if args == ("rev-parse", publish.TAG_REF):
                return "4" * 40
            if args == ("rev-parse", publish.TAG_REF + "^{commit}"):
                return COMMIT
            if args[0] not in ("tag", "push"):
                raise AssertionError(args)
        self.enterContext(patch.object(publish, "git", side_effect=local))
        self.head = self.enterContext(patch.object(publish, "snapshot", return_value=(COMMIT, TREE)))
        self.remote = self.enterContext(patch.object(publish, "remote", side_effect=[BASE, COMMIT, COMMIT]))
        self.status = self.enterContext(patch.object(publish, "wait",
                                        side_effect=lambda *args: self.trace.append(args)))
        self.verify = self.enterContext(patch.object(publish, "published"))

    def test_order_and_pinned_pushes(self):
        publish.advance(COMMIT, TREE, BASE)
        self.assertEqual([a for a in self.trace if a[0] in {"push", "ci", "release"}], [
            ("push", "--no-follow-tags", "origin", f"{COMMIT}:{publish.MAIN}"),
            ("ci", "main", COMMIT),
            ("push", "--no-follow-tags", "origin", f"{'4'*40}:{publish.TAG_REF}"),
            ("release", publish.TAG, COMMIT),
        ])
        self.verify.assert_called_once()

    def test_no_tag_after_failed_ci(self):
        self.status.side_effect = ValueError("failed")
        with self.assertRaisesRegex(ValueError, "failed"):
            publish.advance(COMMIT, TREE, BASE)
        self.assertNotIn("tag", [v[0] for v in self.trace])
        self.verify.assert_not_called()

    def test_no_push_on_changed_index(self):
        self.head.return_value = (COMMIT, "changed")
        with self.assertRaisesRegex(ValueError, "changed"):
            publish.advance(COMMIT, TREE, BASE)
        self.assertNotIn("push", [v[0] for v in self.trace])

    def test_no_tag_on_concurrent_publication(self):
        self.remote.side_effect = [BASE, COMMIT, "newer"]
        with self.assertRaisesRegex(ValueError, "changed"):
            publish.advance(COMMIT, TREE, BASE)
        self.assertNotIn("tag", [v[0] for v in self.trace])

    def test_only_matching_workflow_can_pass(self):
        repo = {"full_name": release.REPO, "id": 81}
        run = dict(id=3, run_attempt=1, path=".github/workflows/ci.yml", head_branch="main",
                   head_sha=COMMIT, event="push", repository=repo, head_repository=repo,
                   html_url="test", status="completed", conclusion="success")
        for change in ({"event": "pull_request"}, {"head_branch": "wrong"}, {"head_sha": BASE},
                       {"path": ".github/workflows/release.yml"}, {"head_repository": {"full_name": "wrong"}}):
            with self.subTest(change=change), patch.object(subprocess, "check_output",
                    return_value=json.dumps({"workflow_runs": [run, dict(run, id=4, **change)]})):
                with self.assertRaisesRegex(ValueError, "source"):
                    publish.latest_run("ci", "main", COMMIT)


class PublicReleaseTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.private = subprocess.check_output(["openssl", "genpkey", "-algorithm", "ED25519"])
        self.public = self.root / "public.pem"
        subprocess.run(["openssl", "pkey", "-pubout", "-out", self.public], input=self.private, check=True)
        self.wanted = {"version": "1.0.0", "app_commit": COMMIT, "schema": 1, "mods": TREE, "core": "0.1.23"}
        for target, config in package.TARGETS.items():
            base = f"herdr-cn-1.0.0-{target}"
            archive = self.root / f"{base}.tar.gz"
            setup = self.root / f"{base}.{config['installer']}"
            archive.write_bytes(b"test")
            setup.write_bytes(b"setup")
            record = dict(self.wanted, sha256=package.sha(archive), installer_sha256=package.sha(setup),
                          tree_sha256="0" * 64, signature="test")
            (self.root / f"{target}.json").write_text(json.dumps(record))
        self.doc = release.build_manifest(self.root, self.wanted, "更新", self.private, self.public)
        self.setup_file = setup

    def verify(self):
        verify_release.verify(self.root, self.wanted, "更新", self.public)

    def test_both_documents_and_all_assets(self):
        self.verify()
        self.setup_file.write_bytes(b"damaged")
        with self.assertRaisesRegex(ValueError, "checksums"):
            self.verify()

    def test_wrong_commit(self):
        self.wanted["app_commit"] = BASE
        with self.assertRaisesRegex(ValueError, "metadata"):
            self.verify()

    def test_reject_forged_checksum_signature(self):
        (self.root / "SHA256SUMS.sig").write_bytes(bytes(64))
        with self.assertRaises(subprocess.CalledProcessError):
            self.verify()

    def test_reject_unsigned_manifest_changes_even_with_resigned_checksums(self):
        self.doc["notes"] = "other"
        (self.root / "latest.json").write_text(json.dumps(self.doc))
        sums = self.root / "SHA256SUMS"
        names = [line.split("  ")[1] for line in sums.read_text().splitlines()]
        sums.write_bytes("".join(f"{package.sha(self.root / name)}  {name}\n" for name in names).encode())
        (self.root / "SHA256SUMS.sig").write_bytes(release.sign(sums.read_bytes(), self.private, self.public))
        with self.assertRaisesRegex(ValueError, "Unsigned"):
            self.verify()


if __name__ == "__main__":
    unittest.main()
