"""Dispatch-only release. A failed validation must leave the public feed alone."""

import http.client
import json
import os
from pathlib import Path
import re
import sys

from release_common import (APK, APP, MANIFEST, NAMES, PAYLOAD, PROOF, REPO, SUMS,
                            digest, emit, identity, pin, require, version, workspace)


def api(method, endpoint, payload=None):
    # Use only GitHub's two fixed hosts. Never follow a redirect with a token.
    upload = isinstance(payload, Path)
    host = "uploads.github.com" if upload else "api.github.com"
    headers = {
        "Accept": "application/vnd.github+json",
        "Authorization": "Bearer " + os.environ["GITHUB_TOKEN"],
        "User-Agent": "MouseDraw-Release",
        "X-GitHub-Api-Version": "2026-03-10",
    }
    url = f"/repos/{REPO}/{endpoint}"
    conn = http.client.HTTPSConnection(host, timeout=180)
    try:
        if upload:
            headers["Content-Type"] = "application/octet-stream"
            headers["Content-Length"] = str(payload.stat().st_size)
            with payload.open("rb") as stream:
                conn.request(method, url, stream, headers)
        else:
            headers["Content-Type"] = "application/json"
            data = None if payload is None else json.dumps(payload).encode("utf8")
            conn.request(method, url, data, headers)
        response = conn.getresponse()
        require(response.status == (201 if method == "POST" else 200),
                f"Release API returned {response.status}")
        return json.loads(response.read(8 * 1024 * 1024))
    finally:
        conn.close()


def available(call, number, sha, own_id=None):
    tag = "v" + number
    require(call("GET", "git/ref/heads/main")["object"]["sha"] == sha,
            "The accepted commit is no longer the main branch tip")
    refs = call("GET", "git/matching-refs/tags/" + tag)
    require(isinstance(refs, list) and all(ref["ref"] != "refs/tags/" + tag for ref in refs),
            "Release tag already exists")
    for page in range(1, 101):
        releases = call("GET", "releases?per_page=100&page=" + str(page))
        require(isinstance(releases, list), "Could not inspect release history")
        for item in releases:
            if own_id is not None and item["id"] == own_id:
                continue
            other = item["tag_name"]
            require(tag != other, "Duplicate release or pre-existing draft")
            if not item["draft"] and not item["prerelease"] and re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+", other):
                require(version(other[1:]) < version(number), "The stable version must increase")
        if len(releases) < 100:
            return
    raise ValueError("Could not verify all previous releases")


def files(folder, env, spec):
    number, build, sha = spec
    require(folder.is_dir() and not folder.is_symlink()
            and {path.name for path in folder.iterdir()} == set(NAMES),
            "The seven release files must be present without extra entries")
    records = {name: (digest(folder / name), (folder / name).stat().st_size) for name in NAMES}
    require(records[SUMS][0] == pin(env["MD_SUMS_SHA256"]), "Changed checksum list")
    require(records[SUMS][1] < 4096 and records[MANIFEST][1] <= 65536 and records[PROOF][1] <= 262144,
            "Unexpected manifest, signature or checksum size")
    expected = "".join(f"{records[name][0]}  {name}\n" for name in NAMES if name != SUMS)
    require((folder / SUMS).read_bytes() == expected.encode("ascii"), "Artifact bytes changed after signing")
    require(records[APK][0] == pin(env["MD_ANDROID_APK_SHA256"]), "Unexpected signed APK")
    actual = json.loads((folder / MANIFEST).read_bytes())
    expected_manifest = {
        "schema": 1, "version": number, "androidCode": build, "commit": sha,
        "androidPackage": APP, "androidCert": pin(env["MD_ANDROID_CERT_SHA256"]),
        "files": [{"name": n, "sha256": records[n][0], "size": records[n][1]} for n in PAYLOAD],
    }
    require(actual == expected_manifest, "Manifest differs from the approved release")
    return records


def confirm_asset(asset, name, records):
    hash_value, length = records[name]
    require(asset["state"] == "uploaded" and asset["name"] == name and asset["size"] == length
            and asset["digest"] == "sha256:" + hash_value, "Server asset verification failed")


def publish(call, spec, folder, records):
    number, _, sha = spec
    tag = "v" + number
    available(call, number, sha)
    draft = call("POST", "releases", {
        "tag_name": tag, "target_commitish": sha, "name": "MouseDraw " + tag,
        "generate_release_notes": True, "draft": True, "prerelease": False,
    })
    rid = draft["id"]
    require(type(rid) is int and rid > 0 and draft["draft"] is True
            and draft["tag_name"] == tag and draft["target_commitish"] == sha,
            "GitHub did not create the expected draft")
    path = "releases/" + str(rid)
    print(f"Release draft {rid} created. Validating every upload before publication.")
    for name in NAMES:
        item = call("POST", f"{path}/assets?name={name}", folder / name)
        confirm_asset(item, name, records)
    # Check the full remote draft again. Even a correctly hashed upload
    # must not be published if another asset or the target changed.
    available(call, number, sha, rid)
    current = call("GET", path)
    require(current["id"] == rid and current["draft"] is True and current["prerelease"] is False
            and current["tag_name"] == tag and current["target_commitish"] == sha
            and len(current["assets"]) == len(NAMES)
            and {item["name"] for item in current["assets"]} == set(NAMES),
            "Draft metadata changed or received unexpected assets")
    for item in current["assets"]:
        confirm_asset(item, item["name"], records)
    final = call("PATCH", path, {"draft": False, "prerelease": False, "make_latest": "true"})
    require(final["id"] == rid and final["tag_name"] == tag and final["draft"] is False,
            "Cannot confirm publication. Inspect GitHub before retrying")
    print(f"Published https://github.com/{REPO}/releases/tag/{tag}")


def main(stage):
    spec = identity(os.environ, workspace())
    number, _, sha = spec
    pin(os.environ["MD_ANDROID_CERT_SHA256"])
    pin(os.environ["MD_WINDOWS_CERT_SHA256"])
    if stage == "preflight":
        available(api, number, sha)
        emit("version", number)
        return
    require(stage == "publish" and os.environ.get("MD_PUBLISH_COMMIT") == sha,
            "Protected publish environment has not approved this commit")
    folder = Path("dist")
    publish(api, spec, folder, files(folder, os.environ, spec))


if __name__ == "__main__":
    try:
        main(sys.argv[1])
    except ValueError as failure:
        sys.exit(f"Release stopped. {failure}")
