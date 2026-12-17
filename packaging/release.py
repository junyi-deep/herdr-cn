"""Cross-check both native artifacts before signing with an offline Ed25519 key."""
from __future__ import annotations

import base64
import json
import os
import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from package import DIST, ROOT, TARGETS, VERSION, metadata, sha

REPO = "junyi-deep/herdr-cn"
PUBLIC_KEY = ROOT / "packaging/update-ed25519.pub"


def sign(data: bytes, private: bytes, public: Path) -> bytes:
    # OpenSSL Ed25519 is one-shot: both verify and sign need seekable input.
    with tempfile.TemporaryDirectory() as work:
        path = Path(work)
        key, payload, signature = path / "key", path / "payload", path / "sig"
        key.write_bytes(private)
        key.chmod(0o600)
        payload.write_bytes(data)
        subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key,
                        "-in", payload, "-out", signature], check=True)
        subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                        "-in", payload, "-sigfile", signature], check=True)
        return signature.read_bytes()


def release_notes(version: str):
    entries = Path("CHANGELOG.md").read_text(encoding="utf-8")
    match = re.search(rf"(?ms)^## \[{re.escape(version)}\].*?(?=^## \[|\Z)", entries)
    if not match or not match[0].strip().count("\n- "):
        raise ValueError(f"Write CHANGELOG.md for {version} before tagging")
    return match[0].strip() + "\n"


def build_manifest(folder: Path, wanted: dict, notes: str, key: bytes, public=PUBLIC_KEY):
    version = wanted["version"]
    prefix = f"https://github.com/{REPO}/releases/download/v{version}/"
    assets = []
    manifest = {**wanted, "format": 1, "notes": notes, "targets": {}}
    for arch, target in TARGETS.items():
        item = json.loads((folder / f"{arch}.json").read_text(encoding="utf-8"))
        if any(item.get(k) != v for k, v in wanted.items()):
            raise ValueError(f"{arch}: package version, commit, schema or mods differ")
        base = f"herdr-cn-{version}-{arch}"
        archive = folder / f"{base}.tar.gz"
        installer = folder / f"{base}.{target['installer']}"
        if sha(archive) != item["sha256"] or sha(installer) != item["installer_sha256"]:
            raise ValueError(f"{arch}: artifact checksum mismatch")
        manifest["targets"][arch] = {
            "url": prefix + archive.name,
            "size": archive.stat().st_size,
            "sha256": sha(archive),
            "tree_sha256": item["tree_sha256"],
            "installer": prefix + installer.name,
            "installer_sha256": sha(installer),
            "platform_signature": item["signature"],
            "rust": target["rust"],
        }
        assets.extend([archive, installer])
    payload = json.dumps(manifest, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    signature = sign(payload.encode(), key, public)
    manifest.update(signed=payload, signature=base64.b64encode(signature).decode())
    latest = folder / "latest.json"
    data = json.dumps(manifest, indent=2, ensure_ascii=False).encode()
    if len(data) > 2 * 1024 * 1024:
        raise ValueError("Manifest too large for the client")
    latest.write_bytes(data)
    assets.append(latest)
    checksums = folder / "SHA256SUMS"
    checksums.write_bytes("".join(f"{sha(a)}  {a.name}\n" for a in sorted(assets)).encode())
    (folder / "SHA256SUMS.sig").write_bytes(sign(checksums.read_bytes(), key, public))
    shutil.copyfile(public, folder / "update-ed25519.pub")
    return manifest


def main():
    os.chdir(ROOT)
    secret = os.environ.pop("UPDATE_SIGNING_KEY", None)
    if not secret:
        raise RuntimeError("Configure the UPDATE_SIGNING_KEY repository secret before tagging")
    if os.environ.get("GITHUB_REPOSITORY", REPO) != REPO:
        raise RuntimeError("Set the repository in both the publishing script and the client")
    notes = release_notes(VERSION)
    manifest = build_manifest(DIST, metadata(), notes, secret.encode())
    status = "\n".join(f"- {t} · {v['platform_signature']}" for t, v in manifest["targets"].items())
    body = (notes + "\n### 安装与签名\n\n" + status +
            "\n\n首次安装下载 .dmg 或 .exe。更新归档、签名和校验方法见"
            f" [发布文档](https://github.com/{REPO}/blob/v{VERSION}/docs/cn-release.md)。"
            "Claude Code、Codex CLI 和 Git 由用户安装。\n")
    (DIST / "release.md").write_text(body, encoding="utf-8")


if __name__ == "__main__":
    main()
