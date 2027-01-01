"""Compare all synthetic RGBA readbacks on the same software Vulkan adapter."""
import filecmp
import json
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

BASE = "c60fbe6057b40370cb03f8a0d791f67415b486e1"
TEST = "crates/preview/tests/impressions.rs"
FRAME = 64 * 64 * 4


def prepare(root, binary):
    # A newer baseline checkout can shadow candidate dependencies too.
    # Rebuild each path dependency, while retaining identical registry crates.
    manifest = str(root / "Cargo.toml")
    deps = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--no-deps", "--format-version=1",
        "--manifest-path", manifest], text=True))["packages"]
    subprocess.run(["cargo", "clean", "--manifest-path", manifest,
                    "--target-dir", str(Path("target").resolve()), "--release",
                    *[f'-p{p["name"]}' for p in deps]], check=True)
    command = ["cargo", "test", "--locked", "--manifest-path", str(root / "Cargo.toml"),
               "--release", "-p", "mousedraw-preview", "--test", "impressions", "--no-run",
               "--target-dir", str(Path("target").resolve()), "--message-format=json"]
    build = subprocess.run(command, text=True, stdout=subprocess.PIPE)
    for line in build.stdout.splitlines():
        entry = json.loads(line)
        if entry.get("executable") and entry["target"]["name"] == "impressions":
            shutil.copy2(entry["executable"], binary)
        if entry.get("reason") == "compiler-message" and entry["message"]["level"] == "error":
            print(entry["message"]["rendered"])
    build.check_returncode()
    assert binary.is_file()


def run(path, label, index):
    frame_dump = path / f"{label}-{index}.rgba"
    cache = path / (label + "-mesa")
    cache.mkdir(exist_ok=True)
    start = time.monotonic()
    result = subprocess.run([path / label, "--ignored", "--test-threads=1", "--nocapture"],
                            cwd=path, env=dict(os.environ, MD_TEST_FRAMES=str(frame_dump),
                                               MESA_SHADER_CACHE_DIR=str(cache)),
                            text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    ms = round((time.monotonic() - start) * 1000, 2)
    if result.returncode or "test result: ok. 8 passed" not in result.stdout:
        print(result.stdout[-2300:])
        raise RuntimeError("incomplete impression checks")
    times = [int(line.split("readback_us ")[1]) for line in result.stdout.splitlines()
             if "readback_us " in line]
    assert len(times) > 50 and frame_dump.stat().st_size == FRAME * len(times)
    times.sort()
    print("preview_frames", label, index, len(times), ms, statistics.median(times),
          times[(len(times)*95+99)//100-1], max(times), flush=True)
    return frame_dump


with tempfile.TemporaryDirectory() as folder:
    work = Path(folder).resolve()
    prior = work / "base"
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", prior, BASE], check=True)
    try:
        shutil.copy2(TEST, prior / TEST)
        prepare(prior, work / "prior")
        prepare(Path.cwd(), work / "current")
        assert not filecmp.cmp(work / "prior", work / "current", shallow=False)
        first = None
        for i, kind in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            path = run(work, kind, i)
            if first is None:
                first = path
            if not filecmp.cmp(path, first, shallow=False):
                a, b = first.read_bytes(), path.read_bytes()
                indices = [k for k, (x, y) in enumerate(zip(a, b)) if x != y]
                print("different_bytes", len(indices), "frame_numbers",
                      sorted({k // FRAME for k in indices})[:32])
                raise RuntimeError("a frame changed")
        print("identical_frames", first.stat().st_size // FRAME, "replays", 6)
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", prior], check=True)
