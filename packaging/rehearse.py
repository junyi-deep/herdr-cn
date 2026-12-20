"""Exercise release metadata, both archives and signatures with an ephemeral key."""
import base64
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import package
import release


def rehearse():
    if os.environ.get("UPDATE_SIGNING_KEY") or os.environ.get("GITHUB_REF_TYPE") == "tag":
        raise RuntimeError("Rehearsals never use release credentials or run on tags")
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        private = subprocess.check_output(["openssl", "genpkey", "-algorithm", "ED25519"])
        public = root / "trial.pub"
        subprocess.run(["openssl", "pkey", "-pubout", "-out", public], check=True, input=private)
        # Never overwrite the distributed public key or a real release manifest.
        for target, config in package.TARGETS.items():
            base = f"herdr-cn-{package.VERSION}-{target}"
            for name in (target + ".json", base + ".tar.gz", base + "." + config["installer"]):
                shutil.copyfile(package.DIST / name, root / name)
        result = release.build_manifest(root, package.metadata(), release.release_notes(package.VERSION),
                                        private, public=public)
        (root / "payload").write_bytes(result["signed"].encode())
        (root / "payload.sig").write_bytes(base64.b64decode(result["signature"], validate=True))
        for name in ("payload", "SHA256SUMS"):
            subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                            "-in", root / name, "-sigfile", root / (name + ".sig")], check=True)
        print("Native installer and archive checksums and both trial signatures passed")


if __name__ == "__main__":
    rehearse()
