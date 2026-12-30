"""Select changed Rust packages and all workspace consumers for push checks.

Manual dispatch, pull requests and non-linear pushes run the complete suite.
Only repository paths and pinned local manifests are used to choose packages.
"""
from pathlib import Path
import json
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


def manifests():
    scopes = {}
    edges = {}
    for manifest in sorted(Path("crates").glob("*/Cargo.toml")):
        config = tomllib.loads(manifest.read_text())
        name = config["package"]["name"]
        if not re.fullmatch(r"mousedraw-[a-z0-9-]+", name):
            raise ValueError("Invalid workspace package name")
        scopes[manifest.parent.name] = name
        edges[name] = {
            spec.get("package", key)
            for block in (config, *config.get("target", {}).values())
            for group in ("dependencies", "dev-dependencies", "build-dependencies")
            for key, spec in block.get(group, {}).items()
            if isinstance(spec, dict) and "path" in spec
        }
    if len(scopes) != len(edges) or not scopes:
        raise ValueError("Duplicate or missing workspace packages")
    return scopes, edges


scopes, edges = manifests()


def select(changed):
    if not changed:
        return None
    selected = set()
    for path in changed:
        if path.startswith("crates/canvas/lab/") or path in ("tools/run-kernels.sh", ".github/workflows/kernels.yml", ".github/workflows/focus.yml", "tools/benchmark-summary.py", ".github/workflows/performance.yml"):
            continue
        if path in (".github/workflows/desktop-smoke.yml", "tools/test-preview-window.ps1",
                    ".github/workflows/emulator.yml", "tools/emulator-smoke.py", "tools/offline_trial.py",
                    ".github/workflows/catalogue.yml"):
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
assert select([".github/workflows/performance.yml", "tools/benchmark-summary.py", "tools/offline_trial.py"]) == set()
assert "mousedraw-studio" in select([".github/workflows/performance.yml","crates/studio/src/tests/acceptance/dense.rs"])
assert "mousedraw-studio" in select(["crates/ink/src/path.rs"])
assert select(["tools/test-update.ps1", "tools/update-mousedraw.ps1", ".github/workflows/update-checks.yml"]) == set()
assert select([".github/workflows/desktop-smoke.yml", "tools/test-preview-window.ps1"]) == set()
assert select([".github/workflows/emulator.yml", "tools/emulator-smoke.py"]) == set()
assert "mousedraw-studio" in select(["tools/emulator-smoke.py", "crates/ink/src/head.rs"])
assert select(["Cargo.lock"]) is None
assert select([]) is None
# Each package belongs to exactly one job for normal tests. Feature-gated,
# software-GPU and external decoder checks are disjoint from those tests.
GROUPS = {
    "studio": "studio windows android",
    "ink": "ink brushio materials",
    "layers": "canvas composite-gpu preview",
    "storage": "workset mds legacy delta vault",
    "images": "psd interchange smart output gallery",
    "effects": "filters tone style fill ramp",
    "drafting": "assist guides measure repeat rulers selection paths typography",
    "editing": "actions edits rat",
    "collaboration": "coop exchange wire",
    "refinement": "detail fusion generation refine refine-output",
}


def split(packages):
    seen = set()
    for label, group in GROUPS.items():
        members = {f"mousedraw-{item}" for item in group.split()}
        assert not members & seen, label
        assert members <= edges.keys(), members - edges.keys()
        seen.update(members)
        if members & packages:
            yield label, members & packages
    if packages - seen:
        yield "other", packages - seen


def selectors(names):
    return " ".join(f"-p {name}" for name in sorted(names))


def plan(changed, collect_frames=False):
    scope = select(changed)
    full = scope is None
    selected = set(edges) if full else scope
    jobs = []

    def add(task, label=None, packages="", shard=0, total=1):
        jobs.append(dict(task=task, label=label or task, packages=packages, shard=shard, total=total))

    # Start slower jobs first. Each screen has exactly one owner. Manual
    # image export keeps a single archive with stable names for reviewers.
    visual = full or any(
        not path.startswith(("crates/canvas/lab/", "crates/studio/src/tests/acceptance/",
                             "crates/studio/src/tests/acceptance.rs", "crates/studio/src/trial",
                             "crates/studio/src/tests/coverage.rs"))
        and path.startswith(("crates/studio/", "crates/preview/", "crates/ink/", "crates/canvas/",
                             "crates/composite-gpu/", "crates/fusion/", "crates/detail/", "crates/gallery/", "crates/materials/"))
        for path in changed
    )
    if visual:
        count = 1 if collect_frames else 3
        for shard in range(count):
            add("frames", f"frames-{shard + 1}", shard=shard, total=count)
        add("handover")
    if full or any(
        "diagnostics" in path or path.startswith(("crates/studio/src/paint", "crates/studio/src/timing", "crates/preview/src/"))
        for path in changed
    ):
        add("diagnostics")
    if full or any(path.startswith(("crates/studio/src/trial", "crates/android/", "tools/offline_trial.py"))
                   for path in changed):
        add("trial")
    if selected:
        add("clippy", packages="--workspace" if full else selectors(selected))
    groups = list(split(selected))
    covered = [name for _, names in groups for name in names]
    assert sorted(covered) == sorted(selected)
    for label, names in groups:
        add("test", label=label, packages=selectors(names))
    if "mousedraw-psd" in selected:
        add("psd-interop")
    if visual:
        add("brush-gpu")
        add("layers-gpu")
        add("refinement-gpu")
    add("metadata")
    assert len({job["label"] for job in jobs}) == len(jobs)
    return jobs


complete = plan([])
assert sum(j["task"] == "frames" for j in complete) == 3
assert sum(j["task"] == "frames" for j in plan([], True)) == 1
assert [j["task"] for j in plan(["docs/progress.md"])] == ["metadata"]
assert all(j["packages"] for j in complete if j["task"] == "test")
assert any(j["label"] == "studio" for j in plan(["crates/ink/src/path.rs"]))
assert any(j["task"] == "trial" for j in plan(["crates/studio/src/trial.rs"]))
assert "mousedraw-studio" in select(["crates/mds/src/lib.rs"])
assert not any(j["task"] == "frames" for j in plan(["crates/studio/src/trial/interface.rs", ".github/workflows/catalogue.yml"]))
assert any(j["task"] == "frames" for j in plan(["crates/studio/src/trial.rs", "crates/studio/src/ui/adjust.rs"]))
jobs = plan(paths(), os.getenv("KEEP_REPORTS") == "true")
matrix = json.dumps({"include": jobs}, separators=(",", ":"))
with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf8") as stream:
    print(f"matrix={matrix}", file=stream)
    print(f"count={len(jobs)}", file=stream)
with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf8") as summary:
    print(f"### {len(jobs)} independent jobs", file=summary)
    for job in jobs:
        print(f"- {job['label']} {job['packages']}", file=summary)
print(matrix)
