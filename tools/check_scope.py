"""Select changed Rust packages and all workspace consumers for push checks.

Manual dispatch, pull requests and non-linear pushes run the complete suite.
Only repository paths and pinned local manifests are used to choose packages.
"""
from pathlib import Path
import os
import re
import subprocess
import tomllib


def paths():
    before = os.getenv("BEFORE", "")
    if os.getenv("GITHUB_EVENT_NAME") != "push" or not re.fullmatch("[0-9a-f]{40}", before):
        return []
    # Include every commit in a fast-forward batch. If the base has
    # fallen outside this shallow checkout, select the complete suite.
    parent = subprocess.run(["git", "merge-base", "--is-ancestor", before, "HEAD"], capture_output=True)
    if parent.returncode:
        return []
    changed = subprocess.check_output(["git", "diff", "--name-only", "--no-renames", "-z", before, "HEAD"])
    return [p.decode() for p in changed.split(b"\0") if p]


def select(changed):
    scopes = {}
    edges = {}
    for manifest in sorted(Path("crates").glob("*/Cargo.toml")):
        config = tomllib.loads(manifest.read_text())
        name = config["package"]["name"]
        if not re.fullmatch(r"mousedraw-[a-z0-9-]+", name):
            return None
        scopes[manifest.parent.name] = name
        edges[name] = {
            spec.get("package", key)
            for group in ("dependencies", "dev-dependencies", "build-dependencies")
            for key, spec in config.get(group, {}).items()
            if isinstance(spec, dict) and "path" in spec
        }
    if not changed:
        return None
    selected = set()
    for path in changed:
        if path.startswith("crates/canvas/lab/") or path in ("tools/run-kernels.sh", ".github/workflows/kernels.yml", ".github/workflows/performance.yml"):
            continue
        if path in (".github/workflows/desktop-smoke.yml", "tools/test-preview-window.ps1",
                    ".github/workflows/emulator.yml", "tools/emulator-smoke.py"):
            continue
        if path in (".github/workflows/update-checks.yml", ".github/workflows/release.yml",
                    "tools/production.iss", ".github/workflows/native.yml", "tools/preview.iss",
                    "tools/package-windows.ps1") or re.fullmatch(r"tools/[\w-]*(?:update|release)[\w-]*\.(?:ps1|py)", path):
            continue
        elements = path.split("/")
        if elements[0] == "crates" and len(elements) > 2 and elements[1] in scopes:
            selected.add(scopes[elements[1]])
        elif path == "README.md" or (path.startswith("docs/") and path.endswith(".md")):
            continue
        elif path in ("docs/commands.tsv", "docs/key-ids.tsv"):
            selected.add("mousedraw-studio")
        elif path == "docs/filters.tsv":
            selected.add("mousedraw-filters")
        elif path == "tools/check-psd.py":
            selected.add("mousedraw-psd")
        else:
            return None
    while True:
        old = len(selected)
        selected.update(name for name, deps in edges.items() if selected.intersection(deps))
        if old == len(selected):
            return selected


# The manual timing harness runs in release mode on demand. Production
# paint and renderer edits still transitively check their real consumers.
assert select([".github/workflows/performance.yml"]) == set()
assert "mousedraw-studio" in select([".github/workflows/performance.yml","crates/studio/src/tests/acceptance/dense.rs"])
assert "mousedraw-studio" in select(["crates/ink/src/path.rs"])
assert select(["tools/test-update.ps1", "tools/update-mousedraw.ps1", ".github/workflows/update-checks.yml"]) == set()
assert select([".github/workflows/desktop-smoke.yml", "tools/test-preview-window.ps1"]) == set()
assert select([".github/workflows/emulator.yml", "tools/emulator-smoke.py"]) == set()
assert "mousedraw-studio" in select(["tools/emulator-smoke.py", "crates/ink/src/head.rs"])
assert select(["Cargo.lock"]) is None
assert select([]) is None
changes = paths()
scope = select(changes)
all_packages = scope is None
core = {"mousedraw-ink", "mousedraw-canvas"}
flags = {
    "ink": all_packages or bool(scope & core),
    "platform": all_packages or bool(scope - core),
    "visual": all_packages or any(
        not path.startswith(("crates/canvas/lab/", "crates/studio/src/tests/acceptance/", "crates/studio/src/tests/acceptance.rs"))
        and path.startswith(("crates/studio/", "crates/preview/", "crates/ink/", "crates/canvas/",
                         "crates/composite-gpu/", "crates/fusion/", "crates/detail/", "crates/gallery/", "crates/materials/"))
        for path in changes
    ),
    "diagnostics": all_packages or any(
        "diagnostics" in path or path.startswith(("crates/studio/src/paint", "crates/studio/src/timing", "crates/preview/src/"))
        for path in changes
    ),
    "psd": all_packages or "mousedraw-psd" in scope,
}
with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf8") as stream:
    for k, v in flags.items():
        print(f"{k}={str(v).lower()}", file=stream)
    packages = "--workspace --exclude mousedraw-ink --exclude mousedraw-canvas" if all_packages else " ".join(
        f"-p {p}" for p in sorted(scope - core)
    )
    print(f"packages={packages}", file=stream)
print("Checks:", flags, packages)
