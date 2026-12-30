"""Identity shared by public preflight, isolated signers and publication."""

import hashlib
import os
from pathlib import Path
import re
import tomllib

REPO = "mousekkkss/MouseDraw-Rust"
APP = "studio.mousedraw"
EXE = "MouseDraw-Rust.exe"
APK = "MouseDraw-Rust-Android-arm64.apk"
PAYLOAD = (EXE, APK, "MouseDraw-Rust-Windows-x64-portable.zip",
           "MouseDraw-Rust-Windows-x64-setup.exe")
MANIFEST = "mousedraw-update.json"
PROOF = "mousedraw-update.p7s"
SUMS = "SHA256SUMS.txt"
NAMES = (*PAYLOAD, MANIFEST, PROOF, SUMS)


def require(value, reason):
    if not value:
        raise ValueError(reason)


def version(text):
    require(re.fullmatch(r"(?:0|[1-9][0-9]{0,4})(?:\.(?:0|[1-9][0-9]{0,4})){2}", text),
            "An exact stable version is required")
    parts = tuple(map(int, text.split(".")))
    require(max(parts) <= 65535, "Windows file version out of bounds")
    return parts


def code(text):
    require(re.fullmatch("[1-9][0-9]{0,9}", text) and 62 < int(text) <= 2100000000,
            "Invalid Android upgrade code")
    return int(text)


def pin(text):
    require(re.fullmatch("[0-9a-f]{64}", text), "Missing or malformed SHA-256")
    return text


def workspace():
    with open("Cargo.toml", "rb") as stream:
        return tomllib.load(stream)["workspace"]["package"]["version"]


def digest(path):
    require(path.is_file() and not path.is_symlink() and 0 < path.stat().st_size < 2**31,
            "Expected a single regular release file")
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def identity(env, number):
    require(env.get("GITHUB_ACTIONS") == "true" and env.get("GITHUB_REPOSITORY") == REPO
            and env.get("GITHUB_REF") == "refs/heads/main"
            and env.get("GITHUB_EVENT_NAME") == "workflow_dispatch"
            and env.get("GITHUB_WORKFLOW_REF") == REPO + "/.github/workflows/release.yml@refs/heads/main",
            "A manual main-branch release job is required")
    sha = env.get("GITHUB_SHA", "")
    require(re.fullmatch("[0-9a-f]{40}", sha) and sha == env.get("MD_ACCEPTED_COMMIT")
            and sha == env.get("MD_COMMIT"), "Hardware acceptance is missing for this commit")
    version(number)
    require(env.get("MD_TAG") == "v" + number and env.get("MD_VERSION", number) == number,
            "Tag and package version differ")
    build = code(env.get("MD_ANDROID_CODE", ""))
    floor = env.get("MD_ANDROID_FLOOR", "")
    require(floor == "62" or code(floor) >= 63, "Missing last installed Android version code")
    require(build > int(floor), "Version code must increase")
    return number, build, sha


def emit(key, value):
    require(re.fullmatch("[a-z_][a-z_0-9]*", key) and re.fullmatch(r"[a-z0-9.]+", str(value)),
            "Unexpected build output")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="ascii") as stream:
        print(f"{key}={value}", file=stream)
