import json
import subprocess
import tempfile
import unittest
from pathlib import Path

from package import TARGETS, dmg_size, sha
from release import build_manifest


class ReleaseTest(unittest.TestCase):
    def test_dmg_reserves_space_beyond_logical_app_size(self):
        with tempfile.TemporaryDirectory() as tmp:
            source = Path(tmp) / "dmg"
            app = source / "Herdr CN.app" / "Contents" / "MacOS"
            app.mkdir(parents=True)
            with (app / "Herdr").open("wb") as binary:
                binary.truncate(96 * 1024 * 1024)
            (app / "hc").write_bytes(b"x")
            self.assertEqual(dmg_size(source), "161m")

    def test_dual_platform_release_gates_and_verify(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            secret = subprocess.check_output(["openssl", "genpkey", "-algorithm", "ED25519"])
            public = root / "key.pub"
            subprocess.run(["openssl", "pkey", "-pubout", "-out", public], input=secret, check=True)
            wanted = {"version": "1.2.3", "schema": 1, "core": "0.1.23", "mods": "ab", "app_commit": "cd"}
            for arch, target in TARGETS.items():
                base = f"herdr-cn-1.2.3-{arch}"
                archive = root / f"{base}.tar.gz"
                installer = root / f"{base}.{target['installer']}"
                archive.write_bytes(b"archive")
                installer.write_bytes(b"installer")
                rec = {**wanted, "sha256": sha(archive), "installer_sha256": sha(installer),
                       "tree_sha256": "0" * 64, "signature": "test"}
                (root / f"{arch}.json").write_text(json.dumps(rec))
            data = build_manifest(root, wanted, "中文更新", secret, public)
            self.assertEqual(json.loads(data["signed"])["notes"], "中文更新")
            for arch in TARGETS:
                self.assertIn("/download/v1.2.3/", data["targets"][arch]["url"])
            subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                            "-in", root / "SHA256SUMS", "-sigfile", root / "SHA256SUMS.sig"], check=True)
            with self.assertRaises(ValueError):
                build_manifest(root, {**wanted, "schema": 2}, "", secret, public)
            installer.write_bytes(b"tampered")
            with self.assertRaises(ValueError):
                build_manifest(root, wanted, "", secret, public)


if __name__ == "__main__":
    unittest.main()
