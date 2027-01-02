"""APK verification for both channels. The signing entry point is manual only."""

import base64
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from release_common import APK, APP, code, digest, emit, identity, pin, require, version, workspace

UNSIGNED = "app-production-release-unsigned.apk"
LIBRARY = "lib/arm64-v8a/libmousedraw_android.so"
OUTPUTS = Path("android/app/build/outputs/apk")


def manifest(text, package, number, build):
    lines = [line for line in text.splitlines() if line.startswith("package: ")]
    require(len(lines) == 1, "Missing or ambiguous package name")
    fields = re.findall(r"\b(name|versionName|versionCode)='([^']*)'", lines[0])
    require(len(fields) == 3 and dict(fields) == {"name": package, "versionName": number,
            "versionCode": str(build)}, "Unexpected Android application identity")
    require(not re.search(r"(?m)^application-(?:debuggable|testOnly)", text),
            "An installable release cannot be debuggable or test only")


def certificate(text, preview=False):
    signers = re.findall(r"(?im)^Signer #(\d+) certificate SHA-256 digest: ([a-f0-9]+)\s*$", text)
    require(len(signers) == 1 and signers[0][0] == "1", "Expected exactly one APK signer")
    for scheme in (("v2",) if preview else ("v2", "v3")):
        require(re.search(r"(?m)^Verified using " + scheme + r" scheme [^:\n]*: true\s*$", text),
                "Required APK signing scheme not verified")
    return pin(signers[0][1].lower())


def contents(path, unsigned):
    require(not path.is_symlink() and path.is_file(), "Missing APK")
    with ZipFile(path) as package:
        names = package.namelist()
        require(len(names) == len(set(names)) and "AndroidManifest.xml" in names,
                "Duplicate APK entry or no manifest")
        require([p for p in names if p.startswith("lib/") and p.endswith(".so")] == [LIBRARY]
                and package.getinfo(LIBRARY).file_size > 0, "Unexpected native payload")
        if unsigned:
            require(not any(re.fullmatch(r"META-INF/[^/]+\.(SF|RSA|DSA|EC)", p, re.I) for p in names),
                    "Unexpected JAR signature")
            with path.open("rb") as stream:
                stream.seek(max(0, package.start_dir - 16))
                require(stream.read(16) != b"APK Sig Block 42", "APK already contains a signing block")


def sdk(tool, *args, passwords=None, negative=False):
    directory = Path(os.environ["ANDROID_HOME"]) / "build-tools" / "36.0.0"
    require(directory.is_absolute() and (directory / tool).is_file(), "Missing approved Android tools")
    env = {key: os.environ[key] for key in ("JAVA_HOME", "PATH", "HOME", "TMPDIR") if key in os.environ}
    env["LC_ALL"] = "C.UTF-8"
    if passwords:
        env.update(passwords)
    result = subprocess.run([directory / tool, *args], env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=180)
    # No command line, alias, tool output or signing data is logged on failure.
    require(result.returncode == (1 if negative else 0), "Android tool failed its expected check")
    return result.stdout.decode("utf-8", errors="strict")


def preview_package(instance):
    require(not instance or re.fullmatch(r"[1-9][0-9]{3,19}", instance),
            "Invalid standalone preview identifier")
    return APP + ".rust.preview" + (".r" + instance if instance else "")


def check(path, package, number, build, unsigned=False, *, preview=False):
    if preview:
        instance = os.environ.get("ORG_GRADLE_PROJECT_previewInstance", "")
        require(not unsigned and package == preview_package(instance), "Unexpected preview channel")
    else:
        require(package == APP, "Unexpected Android signing channel")
    contents(path, unsigned)
    sdk("zipalign", "-c", "-P", "16", "4", path)
    badging = sdk("aapt", "dump", "badging", path)
    manifest(badging, package, number, build)
    if preview and instance:
        require(f"application-label:'MouseDraw R{instance[-5:]}'" in badging
                and "launchable-activity: name='studio.mousedraw.rust.StudioActivity'" in badging,
                "Unexpected standalone preview launcher")
    result = sdk("apksigner", "verify", "--verbose", "--print-certs", path, negative=unsigned)
    return None if unsigned else certificate(result, preview=preview)


def sign(source, destination, number, build, expected, temp, config):
    # Secrets are supplied by exactly one protected step. There is no
    # fallback that creates, changes or exports a production signing key.
    needed = ("MD_ANDROID_KEYSTORE_BASE64", "MD_ANDROID_ALIAS", "MD_ANDROID_STORE_PASS", "MD_ANDROID_KEY_PASS")
    require(all(config.get(k) and len(config[k]) < 65536 for k in needed), "Missing Android signing settings")
    pin(expected)
    password = {k: config[k] for k in needed[2:]}
    with TemporaryDirectory(prefix="android-sign-", dir=temp) as scratch:
        key = Path(scratch) / "signer"
        with os.fdopen(os.open(key, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as output:
            output.write(base64.b64decode(config[needed[0]], validate=True))
        staged = Path(scratch) / "signed.apk"
        sdk("apksigner", "sign", "--ks", key, "--ks-key-alias", config[needed[1]],
            "--ks-pass", "env:MD_ANDROID_STORE_PASS", "--key-pass", "env:MD_ANDROID_KEY_PASS",
            "--v2-signing-enabled", "true", "--v3-signing-enabled", "true",
            "--v4-signing-enabled", "false", "--out", staged, source, passwords=password)
        key.unlink()
        require(check(staged, APP, number, build) == expected, "Unexpected release signing identity")
        destination.mkdir(exist_ok=False)
        with staged.open("rb") as src, (destination / APK).open("xb") as dst:
            while block := src.read(1024 * 1024):
                dst.write(block)
        result = digest(destination / APK)
        require(result == digest(staged), "Signed Android copy differs from verified output")
        return result


def main(mode):
    number = workspace()
    if mode == "preview":
        path = OUTPUTS / "preview/release/app-preview-release.apk"
        package = preview_package(os.environ.get("ORG_GRADLE_PROJECT_previewInstance", ""))
        check(path, package, number, 102, preview=True)
        print(f"Verified preview package {package}.")
        print("Verified temporary preview signature, identity, ARM64 payload and 16 KiB alignment.")
        return
    version(number)
    require(os.environ["MD_TAG"] == "v" + number, "Version mismatch")
    build = code(os.environ["MD_ANDROID_CODE"])
    if mode == "unsigned":
        path = OUTPUTS / "production/release" / UNSIGNED
        check(path, APP, number, build, unsigned=True)
        emit("digest", digest(path))
        return
    require(mode == "sign" and os.environ["RUNNER_OS"] == "Linux", "Unexpected stage")
    identity(os.environ, number)
    source = Path("unsigned") / UNSIGNED
    require(digest(source) == pin(os.environ["MD_UNSIGNED_APK_SHA256"]), "Android build changed")
    check(source, APP, number, build, unsigned=True)
    result = sign(source, Path("signed"), number, build, pin(os.environ["MD_ANDROID_CERT_SHA256"]),
                  os.environ["RUNNER_TEMP"], os.environ)
    emit("digest", result)


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except Exception:
        sys.exit("Android packaging stopped. Check channel, version, alignment, payload and signing identity.")
