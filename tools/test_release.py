"""Offline tests with synthetic packages, a fake SDK and in-memory GitHub replies."""

import base64
import copy
import io
import json
import os
from contextlib import redirect_stdout
from pathlib import Path
import stat
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import publish_release as feed
import release_android as android
from release_common import (APK, APP, MANIFEST, NAMES, PAYLOAD, REPO, SUMS,
                            digest, identity, pin, require, version)

SHA = "a" * 40
PIN = "d" * 64
NUMBER = "1.2.3"
BUILD = 109
TAG = "v" + NUMBER
SPEC = NUMBER, BUILD, SHA
ENV = {
    "GITHUB_ACTIONS": "true", "GITHUB_REPOSITORY": REPO, "GITHUB_REF": "refs/heads/main",
    "GITHUB_WORKFLOW_REF": REPO + "/.github/workflows/release.yml@refs/heads/main",
    "GITHUB_SHA": SHA, "MD_ACCEPTED_COMMIT": SHA, "GITHUB_EVENT_NAME": "workflow_dispatch",
    "MD_TAG": TAG, "MD_COMMIT": SHA, "MD_VERSION": NUMBER, "MD_ANDROID_CODE": str(BUILD),
    "MD_ANDROID_FLOOR": "108", "MD_ANDROID_CERT_SHA256": PIN,
}
LABEL = f"package: name='{APP}' versionCode='{BUILD}' versionName='{NUMBER}' targetSdkVersion='36'"
PROOF = (f"Verified using v2 scheme (APK Signature Scheme v2): true\n"
         f"Verified using v3 scheme (APK Signature Scheme v3): true\n"
         f"Signer #1 certificate SHA-256 digest: {PIN}\n")


class Identity(unittest.TestCase):
    def test_allowed(self):
        self.assertEqual(identity(ENV, NUMBER), SPEC)
        self.assertEqual(identity(dict(ENV, MD_ANDROID_FLOOR="62"), NUMBER), SPEC)
        self.assertEqual(version("65535.0.65535"), (65535, 0, 65535))

    def test_approval_is_bound_to_revision_channel_and_tag(self):
        for key in ENV:
            if key in ("MD_VERSION", "MD_ANDROID_CERT_SHA256"):
                continue
            with self.subTest(key=key):
                bad = ENV.copy()
                bad.pop(key)
                with self.assertRaises(ValueError):
                    identity(bad, NUMBER)
        for key, value in [("MD_COMMIT", "0"*40), ("MD_ACCEPTED_COMMIT", "1"*40),
                           ("GITHUB_REF", "refs/tags/" + TAG), ("GITHUB_EVENT_NAME", "push"),
                           ("GITHUB_REPOSITORY", "other/MouseDraw-Rust"), ("MD_TAG", TAG + "\n"),
                           ("MD_VERSION", "1.2.4"), ("MD_ANDROID_FLOOR", str(BUILD))]:
            with self.subTest(key=key), self.assertRaises(ValueError):
                identity({**ENV, key: value}, NUMBER)
        for value in ("", "0", "-1", "62", "0109", "107", "108", "2100000001", "99\n"):
            with self.subTest(code=value), self.assertRaises(ValueError):
                identity(dict(ENV, MD_ANDROID_CODE=value), NUMBER)
        for value in ("1.0", "1.0.0-alpha.1", "65536.2.3", "1.2.03", "1.2.3+candidate", "1.2.3\n"):
            with self.subTest(version=value), self.assertRaises(ValueError):
                version(value)
        for value in (PIN.upper(), "", "0"*63, "1"*65, PIN + "\n"):
            with self.assertRaises(ValueError):
                pin(value)

    def test_isolated_preview(self):
        self.assertEqual(android.preview_package(""), APP + ".rust.preview")
        side = android.preview_package("123456789")
        self.assertEqual(side, APP + ".rust.preview.r123456789")
        android.manifest(LABEL.replace(APP, side), side, NUMBER, BUILD)
        for value in ("00001", "12", "1234.dev", "1234\n", "-5678", "1" * 21):
            with self.subTest(value=value), self.assertRaises(ValueError):
                android.preview_package(value)
        with self.assertRaises(ValueError):
            android.manifest(LABEL, side, NUMBER, BUILD)
        for target, preview in [(side, False), (APP, True)]:
            with self.assertRaisesRegex(ValueError, "channel"):
                android.check(None, target, NUMBER, BUILD, preview=preview)

    def test_apk_identity_and_signing_schemes(self):
        android.manifest(LABEL, APP, NUMBER, BUILD)
        for bad in (LABEL + "\n" + LABEL, LABEL + "\napplication-debuggable", LABEL.replace(APP, APP+".preview"),
                    LABEL.replace(NUMBER, "1.0.0-alpha.1"), LABEL.replace(str(BUILD), "5"), ""):
            with self.assertRaises(ValueError):
                android.manifest(bad, APP, NUMBER, BUILD)
        self.assertEqual(android.certificate(PROOF), PIN)
        self.assertEqual(android.certificate(PROOF.replace("v3", "v4"), preview=True), PIN)
        for value in (PROOF + PROOF, PROOF.replace("Signer #1", "Signer #2"), "",
                      PROOF.replace("v3", "v4"), PROOF.replace("v2", "v1"), PROOF.replace("true", "false")):
            with self.assertRaises(ValueError):
                android.certificate(value)

    def test_abi_and_unsigned_gate(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "synthetic.apk"
            with ZipFile(path, "w") as package:
                package.writestr("AndroidManifest.xml", "not a real manifest")
                package.writestr(android.LIBRARY, b"native")
            android.contents(path, True)
            with ZipFile(path, "a") as package:
                package.writestr("META-INF/DEMO.SF", b"x")
            with self.assertRaises(ValueError):
                android.contents(path, True)
            android.contents(path, False)
            with ZipFile(path, "a") as package:
                package.writestr("lib/x86/extra.so", b"other")
            with self.assertRaises(ValueError):
                android.contents(path, False)

    def test_no_password_arguments_and_no_unverified_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            config = {"MD_ANDROID_KEYSTORE_BASE64": base64.b64encode(b"synthetic-data").decode(),
                      "MD_ANDROID_ALIAS": "fixture", "MD_ANDROID_STORE_PASS": "store-demo",
                      "MD_ANDROID_KEY_PASS": "key-demo"}
            source = folder / "input.apk"
            source.write_bytes(b"test input")
            output = folder / "signed"

            def fake(tool, *args, passwords=None, **_):
                self.assertEqual((tool, args[0]), ("apksigner", "sign"))
                key = args[args.index("--ks") + 1]
                if os.name != "nt":
                    self.assertEqual(stat.S_IMODE(key.stat().st_mode), 0o600)
                self.assertEqual(key.read_bytes(), b"synthetic-data")
                self.assertEqual(len(passwords), 2)
                for name, value in passwords.items():
                    self.assertNotIn(value, args)
                    self.assertIn("env:" + name, args)
                args[args.index("--out") + 1].write_bytes(b"sealed test data")

            def simulate(values):
                return android.sign(source, output, NUMBER, BUILD, PIN, folder, values)

            with patch.object(android, "sdk", side_effect=fake):
                with self.assertRaises(ValueError):
                    simulate({})
                with patch.object(android, "check", return_value="0"*64), self.assertRaises(ValueError):
                    simulate(config)
                self.assertEqual(list(folder.iterdir()), [source])
                with patch.object(android, "check", return_value=PIN):
                    self.assertEqual(simulate(config), digest(output / APK))
                self.assertEqual(set(folder.iterdir()), {source, output})


class Draft:
    def __init__(self, fault=""):
        self.fault = fault
        self.history = []
        self.tags = []
        self.draft = None
        self.published = False
        self.count = 0

    def __call__(self, method, url, payload=None):
        if url.startswith("git/ref/"):
            return {"object": {"sha": ("b"*40 if self.draft and self.fault == "head" else SHA)}}
        if url.startswith("git/matching-refs/tags/"):
            return self.tags
        if url.startswith("releases?"):
            return self.history
        if method == "POST" and url == "releases":
            require(payload["draft"] and payload["generate_release_notes"], "Wrong release mode")
            self.draft = {**payload, "id": 42, "assets": []}
            self.history.append(self.draft)
            return self.draft.copy()
        if method == "POST" and url == "releases/42/assets?name=" + payload.name:
            self.count += 1
            item = {"name": payload.name, "size": payload.stat().st_size,
                    "digest": "sha256:" + digest(payload), "state": "uploaded"}
            if self.count == 4 and self.fault in item:
                item[self.fault] = "bad"
            if self.count == 3 and self.fault == "network":
                raise OSError("test transfer interrupted")
            self.draft["assets"].append(item)
            return item
        if method == "GET" and url == "releases/42":
            remote = copy.deepcopy(self.draft)
            if self.fault == "missing":
                remote["assets"].pop()
            if self.fault == "extra":
                remote["assets"].append(remote["assets"][0])
            if self.fault == "swap":
                remote["assets"][1]["digest"] = "sha256:" + PIN
            if self.fault == "moved":
                remote["target_commitish"] = "main"
            return remote
        if method == "PATCH" and url == "releases/42":
            require(self.count == 7 and payload["draft"] is False and payload["make_latest"] == "true",
                    "Invalid publication")
            self.published = True
            return {**self.draft, **payload}
        raise AssertionError("Unexpected request")


class Publishing(unittest.TestCase):
    def setUp(self):
        data = tempfile.TemporaryDirectory()
        self.addCleanup(data.cleanup)
        self.root = Path(data.name)
        for name in NAMES:
            (self.root / name).write_bytes(("synthetic payload " + name).encode("ascii"))
        rows = [{"name": n, "size": (self.root/n).stat().st_size, "sha256": digest(self.root/n)}
                for n in PAYLOAD]
        manifest = dict(schema=1, version=NUMBER, androidCode=BUILD, commit=SHA,
                        androidPackage=APP, androidCert=PIN, files=rows)
        (self.root / MANIFEST).write_bytes(json.dumps(manifest).encode("ascii"))
        sums = "".join(f"{digest(self.root/n)}  {n}\n" for n in NAMES if n != SUMS)
        (self.root / SUMS).write_bytes(sums.encode("ascii"))
        self.env = dict(ENV, MD_SUMS_SHA256=digest(self.root / SUMS),
                        MD_ANDROID_APK_SHA256=digest(self.root / APK))
        self.records = feed.files(self.root, self.env, SPEC)

    def test_modified_source_is_not_publishable(self):
        for key in ("MD_SUMS_SHA256", "MD_ANDROID_APK_SHA256", "MD_ANDROID_CERT_SHA256"):
            with self.assertRaises(ValueError):
                feed.files(self.root, {**self.env, key:"f"*64}, SPEC)
        for name in NAMES:
            source = self.root / name
            saved = source.read_bytes()
            source.write_bytes(saved + b"x")
            with self.subTest(changed=name), self.assertRaises(ValueError):
                feed.files(self.root, self.env, SPEC)
            source.write_bytes(saved)
        (self.root / "extra").touch()
        with self.assertRaises(ValueError):
            feed.files(self.root, self.env, SPEC)

    def test_rollback_or_duplicate_is_rejected(self):
        for tag in (TAG, "v1.2.4", "v2.0.0", "v1.12.0"):
            draft = Draft()
            draft.history.append({"id": 9, "tag_name": tag, "draft": False, "prerelease": False})
            with self.subTest(tag=tag), self.assertRaises(ValueError):
                feed.available(draft, NUMBER, SHA)
        draft = Draft()
        draft.tags = [{"ref": "refs/tags/" + TAG}]
        with self.assertRaises(ValueError):
            feed.available(draft, NUMBER, SHA)

    def test_no_live_feed_on_failure(self):
        for fault in ("network", "name", "size", "state", "digest", "missing", "extra", "swap", "moved", "head"):
            draft = Draft(fault)
            with self.subTest(fault=fault), self.assertRaises((ValueError, OSError)), redirect_stdout(io.StringIO()):
                feed.publish(draft, SPEC, self.root, self.records)
            self.assertFalse(draft.published)

    def test_success_requires_seven_remote_receipts(self):
        draft = Draft()
        with redirect_stdout(io.StringIO()):
            feed.publish(draft, SPEC, self.root, self.records)
        self.assertTrue(draft.published)
        self.assertEqual(draft.count, 7)


if __name__ == "__main__":
    unittest.main(verbosity=2)
