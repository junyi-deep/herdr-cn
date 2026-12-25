"""Extra checks for unattended Core updates. Never run the downloaded code."""
import gzip
import hashlib
import io
import json
import plistlib
import re
import stat
import subprocess
import tarfile
import tempfile
import zipfile
from pathlib import Path


def require(ok, message):
    if not ok:
        raise ValueError("Core review required: " + message)


def contract(commit):
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "invalid commit")
    return json.loads(subprocess.check_output(["git", "show", f"{commit}:schema/hc.openrpc.json"]))


def indexed(rows, label):
    require(isinstance(rows, list), "invalid " + label + " list")
    entries = {}
    for row in rows:
        name = row["name"]
        require(isinstance(name, str) and name and name not in entries, f"invalid or duplicate {label}")
        entries[name] = row
    return entries


def schema(value, refs):
    """Collect local references, including those nested inside arrays and unions."""
    if isinstance(value, bool):
        return value
    require(isinstance(value, dict), "invalid JSON schema")
    result = {}
    for key, item in value.items():
        if key in ("description", "title", "examples", "$comment"):
            continue
        if key == "$ref":
            # rpc.discover uses this fixed external schema in released Core.
            if item != "https://meta.open-rpc.org/":
                name = item.removeprefix("#/components/schemas/")
                require(name != item, "unknown schema reference")
                refs.add(name)
        elif key in ("properties", "patternProperties", "dependentSchemas"):
            item = {k: schema(v, refs) for k, v in item.items()}
        elif key in ("items", "additionalProperties", "contains", "not", "if", "then", "else"):
            item = schema(item, refs)
        elif key in ("anyOf", "allOf", "oneOf", "prefixItems"):
            item = [schema(v, refs) for v in item]
        elif key == "required":
            require(isinstance(item, list) and all(isinstance(k, str) for k in item), "invalid required")
            item = sorted(item)
        elif isinstance(item, (dict, list)):
            require('"$ref"' not in json.dumps(item), "unrecognized nested reference")
        result[key] = item
    return result


def resolved(doc, output):
    # WaitResult is recursive. Visit each named type once per direction.
    definitions = doc.get("components", {}).get("schemas", {})
    refs, result = set(), {}
    for method in doc["methods"]:
        items = [method["result"]] if output else method["params"]
        for item in items:
            schema(item["schema"], refs)
    while refs:
        name = refs.pop()
        if name not in result:
            require(name in definitions, "missing schema " + name)
            result[name] = schema(definitions[name], refs)
    return result


def compatible_schema(before, after, output, path):
    """Only additive, understood object changes can pass without a review."""
    if json.dumps(before, sort_keys=True) == json.dumps(after, sort_keys=True):
        return
    require(isinstance(before, dict) and isinstance(after, dict), path)
    a, b = before.copy(), after.copy()
    if "items" in a or "items" in b:
        require("items" in a and "items" in b, path)
        compatible_schema(a.pop("items"), b.pop("items"), output, path + ".items")
    left, right = a.pop("properties", {}), b.pop("properties", {})
    prev, current = set(a.pop("required", [])), set(b.pop("required", []))
    require(json.dumps(a, sort_keys=True) == json.dumps(b, sort_keys=True), path)
    require(left.keys() <= right.keys(), f"{path} lost a field")
    # Requests must still accept previous inputs. Responses must still
    # guarantee previous fields. Existing clients ignore extra result keys.
    require((prev <= current if output else current <= prev) and current <= right.keys(),
            f"{path} changed required fields")
    if left.keys() != right.keys():
        require(a.get("type") in ("object", ["object", "null"], ["null", "object"]) and
                a.get("additionalProperties", True) is True and
                a.keys() <= {"type", "additionalProperties"}, f"{path} constrained object")
    for key, sub in left.items():
        compatible_schema(sub, right[key], output, path + "." + key)


def compatible(before, after):
    require(before["openrpc"] == after["openrpc"], "OpenRPC version changed")
    old = indexed(before["methods"], "method")
    new = indexed(after["methods"], "method")
    require(old and old.keys() <= new.keys(), f"missing methods {sorted(old.keys() - new.keys())}")
    for output in (False, True):
        left, right = resolved(before, output), resolved(after, output)
        for key, shape in left.items():
            require(key in right, "removed schema " + key)
            compatible_schema(shape, right[key], output, key)
    for name, method in old.items():
        other = new[name]
        mode = method.get("paramStructure", "either")
        require(mode in ("by-name", "by-position", "either") and
                mode == other.get("paramStructure", "either"), name + " changed parameter mode")
        a = indexed(method["params"], name + " parameter")
        b = indexed(other["params"], name + " parameter")
        require(a.keys() <= b.keys(), name + " removed a parameter")
        if mode != "by-name":
            require(list(a) == list(b)[:len(a)], name + " changed parameter order")
        for key, item in b.items():
            path = name + "." + key
            required = item.get("required", False)
            require(isinstance(required, bool) and
                    (not required or a.get(key, {}).get("required") is True), path + " now required")
            current = schema(item["schema"], set())
            if key in a:
                compatible_schema(schema(a[key]["schema"], set()), current, False, path)
        compatible_schema(schema(method["result"]["schema"], set()),
                          schema(other["result"]["schema"], set()), True, name + " result")


# Bound both the network request and expanded data. Read only named members
# into memory, never extract paths, follow links or invoke archive programs.
MAX_SIZE = 128 * 1024 * 1024
ARCHIVES = {
    "macos-arm64": ("macos-aarch64", "herdr-core-macos-aarch64.tar.gz"),
    "windows-amd64": ("windows-x86_64", "herdr-core-windows-x86_64.zip"),
}


def download(url, dest):
    subprocess.run(["curl", "-q", "--fail", "--silent", "--show-error", "--location",
                    "--proto", "=https", "--proto-redir", "=https", "--retry", "2",
                    "--max-time", "120", "--max-filesize", str(MAX_SIZE),
                    "--output", str(dest), url], check=True, timeout=390)


def mac_binary(path, version):
    with gzip.open(path, "rb") as stream:
        data = stream.read(MAX_SIZE + 1)
    require(len(data) <= MAX_SIZE, "oversize Mac archive")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as archive:
        def member(name):
            rows = [m for m in archive if m.name == name]
            require(len(rows) == 1 and rows[0].isfile() and 0 < rows[0].size <= MAX_SIZE,
                    "missing or ambiguous " + name)
            return archive.extractfile(rows[0]).read()

        info = plistlib.loads(member("Herdr Core.app/Contents/Info.plist"))
        require(info["CFBundleShortVersionString"] == version and
                info["CFBundleExecutable"] == "herdr-core", "wrong Mac bundle version")
        binary = member("herdr-core")
        require(len(binary) >= 32 and binary[:8] == bytes.fromhex("cffaedfe0c000001")
                and binary[12:16] == b"\x02\0\0\0", "expected Mach-O arm64 executable")
        return binary


def windows_binary(path):
    with zipfile.ZipFile(path) as archive:
        require(sum(m.file_size for m in archive.infolist()) <= MAX_SIZE, "oversize Windows archive")
        require(archive.testzip() is None, "damaged Windows archive")

        def member(name):
            rows = [m for m in archive.infolist() if m.filename == name]
            require(len(rows) == 1 and stat.S_IFMT(rows[0].external_attr >> 16) in (0, stat.S_IFREG),
                    "missing or ambiguous " + name)
            data = archive.read(rows[0])
            start = int.from_bytes(data[60:64], "little")
            require(data.startswith(b"MZ") and 64 <= start <= len(data) - 26
                    and data[start:start + 6] == b"PE\0\0\x64\x86"
                    and data[start + 24:start + 26] == b"\x0b\x02", "expected PE32+ x64 " + name)
            return data

        member("conpty/conpty.dll")
        member("conpty/x64/OpenConsole.exe")
        return member("herdr-core.exe")


def check(old_release, release, old_tip, tip, manifest, targets):
    version = manifest["version"]
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version), "invalid release")
    docs = {sha: contract(sha) for sha in dict.fromkeys((old_release, release, old_tip, tip))}
    require(docs[release]["info"]["version"] == version, "wrong release schema version")
    for previous, current in dict.fromkeys(((old_release, release), (old_tip, tip), (release, tip))):
        if previous != current:
            compatible(docs[previous], docs[current])

    with tempfile.TemporaryDirectory() as tmp:
        for target, (platform, filename) in ARCHIVES.items():
            asset, pin = manifest["targets"][platform], targets[target]
            url = f"https://releases.herdr.dev/core/{version}/{filename}"
            require(pin["core_archive"] == filename and asset["url"] == url, "wrong URL for " + target)
            path = Path(tmp) / filename
            download(url, path)
            size = path.stat().st_size
            require(0 < size <= MAX_SIZE and asset.get("size", size) == size, "wrong size for " + target)
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            require(digest == pin["sha256"] == asset["sha256"], "wrong SHA-256 for " + target)
            binary = mac_binary(path, version) if target == "macos-arm64" else windows_binary(path)
            # Core has no Windows version resource. Look for its version literal
            # in both native executables. Native CI also exercises --version.
            require(re.search(rb"(?<![0-9.])" + re.escape(version.encode()) + rb"(?![0-9.])", binary),
                    "version marker missing in " + target)
            print(f"Core {version} {target} {size} bytes SHA-256 {digest}")
