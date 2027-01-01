"""Alternate byte-identical scale fixtures on both sides of the row sweep."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

BASE = "2cf4c5ad736fcdfd1dec377d6b54436acf0d8ec4"
SOURCE = "crates/output/src/render.rs"
SUITE = "render::scale_checks::synthetic_scale"
SCENES = ("preview4", "preview8", "png4", "up", "nearest", "direct")


def program(dest):
    cmd = ["cargo", "test", "--release", "--locked", "--lib", "-p", "mousedraw-output"]
    subprocess.run(cmd + ["--", "--test-threads=2"], check=True)
    result = subprocess.check_output(cmd + ["--no-run", "--message-format=json-render-diagnostics"])
    binaries = [item["executable"] for line in result.splitlines()
                if (item := json.loads(line)).get("executable") and item["profile"]["test"]]
    assert len(binaries) == 1
    shutil.copy(binaries[0], dest)


def compare(root):
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    source = Path(SOURCE)
    candidate = source.read_bytes()
    try:
        source.write_bytes(subprocess.check_output(["git", "show", f"{BASE}:{SOURCE}"]))
        program(root / "before")
    finally:
        source.write_bytes(candidate)
    program(root / "current")
    truth = {}
    for side in ("before", "current", "current", "before", "current", "before"):
        print("scale_side", side, flush=True)
        for scene in SCENES:
            p = subprocess.run([root / side, SUITE, "--exact", "--ignored", "--nocapture",
                                "--test-threads=1"], env=dict(os.environ, MD_SCALE_CASE=scene),
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            print(p.stdout, flush=True)
            p.check_returncode()
            row, = [json.loads(line.split("scale_profile ", 1)[1])
                    for line in p.stdout.splitlines() if "scale_profile " in line]
            assert row["case"] == scene and row["bytes"] > 0
            old = truth.setdefault(scene, row)
            for key in ("src", "dst", "sampler", "layers", "depth", "words", "bytes"):
                assert old[key] == row[key], (scene, key)
            if side == "current":
                if scene in ("preview4", "preview8", "png4"):
                    assert row["source_rows"] <= old["source_rows"]
                    assert row["source_rows"] <= row["src"][1] or scene == "png4"
                else:
                    assert row["source_rows"] == old["source_rows"]


if __name__ == "__main__":
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as d:
        compare(Path(d))
