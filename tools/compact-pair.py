"""Paired release probes. The prior tree gets only the matching test driver."""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
from layered import prepare

BASE = "31a9b9ffee63ecde2ccb7e9167d53bfbae0b83c6"


def benchmark(binary, label, probe, test, count):
    args = [binary, test, "--exact", "--nocapture", "--test-threads=1"]
    if probe != "files":
        args.append("--ignored")
    out = subprocess.run(args, env=dict(os.environ, MD_STREAM_PROBE="1"), text=True,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if out.returncode or "test result: ok. 1 passed" not in out.stdout:
        raise RuntimeError(out.stdout[-1700:])
    marker = {"files": "stream_decode ", "rows": "row_cost "}[probe]
    rows = [line[line.index(marker):] for line in out.stdout.splitlines() if marker in line]
    assert len(rows) == count, (len(rows), rows[:1])
    for row in rows:
        print("paired", label, row, flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("probe", choices=["files", "rows"])
    parser.add_argument("--formats", action="store_true")
    parser.add_argument("--lto", action="store_true")
    args = parser.parse_args()
    if args.lto:
        assert args.probe == "files" and not args.formats and os.environ.get("GITHUB_ACTIONS") == "true"
        os.environ["CARGO_PROFILE_RELEASE_LTO"] = "thin"
    probe = args.probe
    if args.formats:
        assert probe == "files" and os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        old = root / "old"
        revision = "HEAD" if args.formats or args.lto else BASE
        subprocess.run(["git", "merge-base", "--is-ancestor", revision, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, revision], check=True)
        if probe == "files":
            module = Path("crates/gallery/tests/stream_decode.rs")
            test = "streamed_files_preserve_orientation_alpha_colour_and_limits"
            build = dict(package="gallery", integration="stream_decode")
            count = 6
        else:
            module = Path("crates/canvas/src/tiles/rows/plan/bench.rs")
            with (old / module.parent.with_suffix(".rs")).open("a") as rs:
                rs.write("\n#[cfg(test)]\nmod bench;\n")
            test = "tiles::rows::plan::bench::collision_row_cost"
            build = dict(package="canvas")
            count = 7
        (old / module.parent).mkdir(parents=True, exist_ok=True)
        shutil.copyfile(module, old / module)
        prepare(old, root / "prior", **build)
        if args.formats:
            # Both arms use one source revision. Only the codec profile
            # changes, and the temporary configuration is CI-only.
            from release_probe import configure
            configure("formats")
        if args.lto:
            os.environ["CARGO_PROFILE_RELEASE_LTO"] = "fat"
        prepare(Path.cwd(), root / "current", **build)
        for label in ("prior", "current", "current", "prior", "current", "prior"):
            benchmark(root / label, label, probe, test, count)


if __name__ == "__main__":
    main()
