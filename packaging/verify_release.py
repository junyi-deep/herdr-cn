"""Verify both signed documents and all four native downloads against this checkout."""
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile

import package
import release


def require(ok, message):
    if not ok:
        raise ValueError(message)


def check_signature(public, payload, signature):
    subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", public,
                    "-in", payload, "-sigfile", signature], check=True)


def files(version):
    names = {"latest.json", "SHA256SUMS", "SHA256SUMS.sig", "update-ed25519.pub"}
    for arch, target in package.TARGETS.items():
        name = f"herdr-cn-{version}-{arch}"
        names.update({f"{name}.tar.gz", f"{name}.{target['installer']}"})
    return names


def verify(folder, wanted, notes, public):
    version = wanted["version"]
    require((folder / "update-ed25519.pub").read_text() == public.read_text(), "Unexpected public key")
    sums = folder / "SHA256SUMS"
    check_signature(public, sums, folder / "SHA256SUMS.sig")
    signed = files(version) - {"SHA256SUMS", "SHA256SUMS.sig", "update-ed25519.pub"}
    hashes = {name: package.sha(folder / name) for name in signed}
    require(sums.read_bytes() == "".join(f"{hashes[name]}  {name}\n" for name in sorted(hashes)).encode(),
            "Signed checksums differ from the release files")
    doc = json.loads((folder / "latest.json").read_bytes())
    payload = doc.pop("signed").encode("utf-8")
    signature = base64.b64decode(doc.pop("signature"), validate=True)
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "manifest"
        path.write_bytes(payload)
        path.with_suffix(".sig").write_bytes(signature)
        check_signature(public, path, path.with_suffix(".sig"))
    require(payload == json.dumps(doc, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode(),
            "Unsigned fields in the manifest differ from the signed contents")
    require(all(doc[k] == v for k, v in wanted.items()) and doc["notes"] == notes
            and doc["format"] == 1 and set(doc["targets"]) == set(package.TARGETS),
            "Release metadata does not match this checkout")
    for arch, target in package.TARGETS.items():
        item = doc["targets"][arch]
        base = f"herdr-cn-{version}-{arch}"
        archive, setup = f"{base}.tar.gz", f"{base}.{target['installer']}"
        prefix = f"https://github.com/{release.REPO}/releases/download/v{version}/"
        require(item["url"] == prefix + archive and item["installer"] == prefix + setup
                and item["rust"] == target["rust"] and item["sha256"] == hashes[archive]
                and item["installer_sha256"] == hashes[setup] and item["size"] == (folder / archive).stat().st_size,
                f"Wrong archive or installer for {arch}")
        print(arch, item["platform_signature"], hashes[setup])


def download(tag, name, dest):
    # Public, known filenames only. No gh token in a redirect, curlrc or command line.
    curl = Path(os.environ["SystemRoot"]) / "System32/curl.exe" if os.name == "nt" else "/usr/bin/curl"
    subprocess.run([curl, "-q", "--fail", "--silent", "--show-error", "--location",
                    "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "15",
                    "--max-time", "240", "--speed-limit", "1024", "--speed-time", "30",
                    "--retry", "2", "--retry-max-time", "480", "--output", dest / name,
                    f"https://github.com/{release.REPO}/releases/download/{tag}/{name}"],
                   check=True, timeout=730)


def published():
    wanted = package.metadata()
    version = wanted["version"]
    tag = f"v{version}"
    info = json.loads(subprocess.check_output([
        "gh", "release", "view", "--repo", release.REPO, "--json", "tagName,isDraft,isPrerelease,assets,url",
    ], timeout=60))
    require(info["tagName"] == tag and not info["isDraft"] and not info["isPrerelease"],
            "Expected a public latest stable release")
    require({a["name"] for a in info["assets"]} == files(version), "Unexpected release assets")
    public = release.PUBLIC_KEY
    der = subprocess.check_output(["openssl", "pkey", "-pubin", "-in", public, "-outform", "DER"])
    require(hashlib.sha256(der).hexdigest() == "431444d83a6bf5ff43aa2d530ceca8ceaae66feb82fb536fac1009c90a6c2d77",
            "Unexpected signing key fingerprint")
    with tempfile.TemporaryDirectory() as tmp:
        with ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(lambda name: download(tag, name, Path(tmp)), sorted(files(version))))
        verify(Path(tmp), wanted, release.release_notes(version), public)
    print(info["url"])
