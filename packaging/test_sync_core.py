"""Offline contract and binary checks for automatic Core sync."""
import copy
import contextlib
import hashlib
import io
import plistlib
import tarfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch

import sync_core as sync


def method(doc):
    return doc["methods"][0]


def document():
    item = {"$ref": "#/components/schemas/Item"}
    return {
        "openrpc": "1.3.2", "info": {"version": "1.2.3"},
        "methods": [{
            "name": "terminal.attach", "paramStructure": "by-name",
            "params": [{"name": "terminal", "schema": {"type": "string"}, "required": True},
                       {"name": "display", "schema": {"type": "boolean"}, "required": False}],
            "result": {"name": "result", "schema": item},
        }],
        "components": {"schemas": {"Item": {
            "type": "object", "required": ["terminal"],
            "properties": {
                "terminal": {"type": "string"}, "title": {"type": "string"},
                "children": {"type": "array", "items": item},
            },
        }}},
    }


class ContractTest(unittest.TestCase):
    def setUp(self):
        self.before, self.after = document(), document()
        self.params = method(self.after)["params"]
        self.reply = self.after["components"]["schemas"]["Item"]

    def reject(self):
        with self.assertRaisesRegex(ValueError, "Core review required"):
            sync.compatible(self.before, self.after)

    def test_additive_changes_and_recursive_references(self):
        self.params.reverse()
        self.params.append({"name": "size_control", "required": False, "schema": {"type": "boolean"}})
        self.reply["properties"]["size_control"] = {"type": "boolean"}
        self.reply["required"].append("size_control")
        self.reply["properties"]["terminal"]["description"] = "updated docs"
        self.after["methods"].append({"name": "stream.open", "params": [],
                                      "result": {"schema": {"type": "string"}}})
        sync.compatible(self.before, self.after)

    def test_lost_and_duplicate_methods(self):
        self.after["methods"].clear()
        self.reject()
        self.after = document()
        self.after["methods"].append(copy.deepcopy(method(self.after)))
        self.reject()

    def test_lost_and_duplicate_parameters(self):
        self.params.pop()
        self.reject()
        self.params.append(copy.deepcopy(self.params[0]))
        self.reject()

    def test_new_required_arguments(self):
        self.params[1]["required"] = True
        self.reject()
        self.params[1]["required"] = False
        self.params.append({"name": "on", "required": True, "schema": {"type": "string"}})
        self.reject()

    def test_positional_arguments_cannot_shift(self):
        for doc in (self.before, self.after):
            method(doc)["paramStructure"] = "by-position"
        self.params.reverse()
        self.reject()

    def test_parameter_mode_and_unknown_types_require_review(self):
        method(self.after)["paramStructure"] = "either"
        self.reject()
        method(self.after)["paramStructure"] = "by-name"
        self.reply["properties"]["children"]["items"] = True
        self.reject()

    def test_wire_default_change_requires_review(self):
        self.params[1]["schema"]["default"] = True
        self.reject()

    def test_changed_parameter_type_or_constraints(self):
        for shape in ({"type": "number"}, {"type": "string", "maxLength": 10},
                      {"type": ["null", "string"]}, {"oneOf": [{"type": "string"}]}):
            with self.subTest(shape=shape):
                self.params[0]["schema"] = shape
                self.reject()

    def test_returns_must_still_guarantee_existing_fields(self):
        self.reply["required"].remove("terminal")
        self.reject()
        self.reply["required"].append("terminal")
        del self.reply["properties"]["title"]  # a real data key, not documentation
        self.reject()

    def test_referenced_nested_types_and_new_request_requirements(self):
        for doc in (self.before, self.after):
            method(doc)["params"][0]["schema"] = {"anyOf": [
                {"$ref": "#/components/schemas/Item"}, {"type": "null"}]}
        self.reply["required"].append("title")
        self.reject()

    def test_changed_return_type_behind_stable_reference(self):
        self.reply["properties"]["terminal"] = {"type": "integer"}
        self.reject()

    def test_bad_references_are_never_fetched(self):
        for ref in ("#/components/schemas/Missing", "https://other.example/schemas/Item"):
            method(self.after)["result"]["schema"] = {"$ref": ref}
            self.reject()

    def test_closed_results_require_review(self):
        for doc in (self.before, self.after):
            doc["components"]["schemas"]["Item"]["additionalProperties"] = False
        self.reply["properties"]["new"] = {"type": "string"}
        self.reject()


def mac(version="1.2.3", cpu="0c000001", marker=b"1.2.3", link=False):
    binary = bytes.fromhex("cffaedfe" + cpu + "0000000002000000") + bytes(16) + marker
    info = plistlib.dumps({"CFBundleExecutable": "herdr-core", "CFBundleShortVersionString": version})
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as archive:
        for name, payload in [("herdr-core", binary), ("Herdr Core.app/Contents/Info.plist", info)]:
            entry = tarfile.TarInfo(name)
            if link and name == "herdr-core":
                entry.type, entry.linkname = tarfile.SYMTYPE, "/external"
                archive.addfile(entry)
            else:
                entry.size = len(payload)
                archive.addfile(entry, io.BytesIO(payload))
    return buf.getvalue()


def windows(machine=b"\x64\x86", marker=b"1.2.3", helper=True):
    pe = b"MZ" + bytes(58) + (128).to_bytes(4, "little") + bytes(64) + b"PE\0\0"
    binary = pe + machine + bytes(18) + b"\x0b\x02"
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("herdr-core.exe", binary + marker)
        archive.writestr("conpty/conpty.dll", binary)
        if helper:
            archive.writestr("conpty/x64/OpenConsole.exe", binary)
    return buf.getvalue()


class DownloadTest(unittest.TestCase):
    def test_download_restricts_protocol_and_size(self):
        with patch.object(sync.subprocess, "run") as run:
            sync.download("https://releases.herdr.dev/example", Path("example"))
        args = run.call_args.args[0]
        for flag in ("--proto", "--proto-redir"):
            self.assertEqual(args[args.index(flag) + 1], "=https")
        self.assertEqual(int(args[args.index("--max-filesize") + 1]), sync.MAX_SIZE)
        self.assertTrue(run.call_args.kwargs["check"])
        self.assertNotIn("--insecure", args)


class ArchiveTest(unittest.TestCase):
    def setUp(self):
        self.manifest = {"version": "1.2.3", "targets": {}}
        self.pins, self.archives = {}, {}
        self.add("macos-arm64", mac())
        self.add("windows-amd64", windows())
        self.docs = {k: document() for k in "abcd"}
        self.enterContext(patch.object(sync, "contract", side_effect=self.docs.__getitem__))
        self.download = self.enterContext(patch.object(
            sync, "download", side_effect=lambda url, dest: dest.write_bytes(self.archives[dest.name])))

    def add(self, product, data):
        platform, name = sync.ARCHIVES[product]
        self.archives[name] = data
        digest = hashlib.sha256(data).hexdigest()
        self.pins[product] = {"core_archive": name, "sha256": digest}
        self.manifest["targets"][platform] = {
            "url": "https://releases.herdr.dev/core/1.2.3/" + name,
            "sha256": digest, "size": len(data),
        }

    def verify(self):
        with contextlib.redirect_stdout(io.StringIO()):
            sync.check("a", "b", "c", "d", self.manifest, self.pins)

    def test_two_downloads_no_execution_or_persistent_files(self):
        with patch.object(sync.subprocess, "run") as run:
            self.verify()
            run.assert_not_called()
        self.assertEqual(self.download.call_count, 2)
        for call in self.download.call_args_list:
            self.assertFalse(Path(call.args[1]).exists())

    def test_each_transition_must_be_safe_before_downloading(self):
        for old in ("a", "c"):
            self.docs[old]["methods"].append({"name": "lost", "params": [], "result": {"schema": True}})
            with self.assertRaisesRegex(ValueError, "missing methods"):
                self.verify()
            self.docs[old] = document()
        for old in ("a", "b"):
            method(self.docs[old])["params"][0]["schema"] = {"type": "number"}
        with self.assertRaisesRegex(ValueError, "terminal.attach"):
            self.verify()
        self.download.assert_not_called()

    def test_version_and_origin_must_match(self):
        self.docs["b"]["info"]["version"] = "1.2.4"
        with self.assertRaisesRegex(ValueError, "version"):
            self.verify()
        self.docs["b"] = document()
        self.manifest["targets"]["macos-aarch64"]["url"] = "https://other.example/evil"
        with self.assertRaisesRegex(ValueError, "URL"):
            self.verify()
        self.download.assert_not_called()

    def test_digest_checks_both_trusted_pin_and_download(self):
        self.pins["windows-amd64"]["sha256"] = "0" * 64
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.verify()
        self.add("windows-amd64", windows())
        name = self.pins["macos-arm64"]["core_archive"]
        self.archives[name] = bytes(len(self.archives[name]))
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.verify()

    def test_empty_or_size_mismatch(self):
        self.manifest["targets"]["macos-aarch64"]["size"] = 5
        with self.assertRaisesRegex(ValueError, "size"):
            self.verify()
        self.add("macos-arm64", b"")
        with self.assertRaisesRegex(ValueError, "size"):
            self.verify()

    def test_expanded_size_guard(self):
        with patch.object(sync, "MAX_SIZE", 4096):
            with self.assertRaisesRegex(ValueError, "oversize Mac archive"):
                self.verify()

    def test_mac_arch_link_and_versions(self):
        for data in (mac(cpu="07000001"), mac(link=True), mac(version="9.9.9"), mac(marker=b"1.2.30")):
            self.add("macos-arm64", data)
            with self.assertRaises(ValueError):
                self.verify()

    def test_windows_arch_missing_console_and_version(self):
        for data in (windows(machine=b"\x4c\x01"), windows(helper=False), windows(marker=b"11.2.3")):
            self.add("windows-amd64", data)
            with self.assertRaises(ValueError):
                self.verify()


if __name__ == "__main__":
    unittest.main()
