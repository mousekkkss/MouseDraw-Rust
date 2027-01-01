"""Bound the cost of sparse directory changes relative to full rows."""
from pathlib import Path
import os
import subprocess
import tempfile
from layered import prepare

BASE = "457ddf5c67abe94f665c7979f546e43e96fbd157"
TEST = "tiles::directory_bench::plane_index_and_snapshot"
COLD = "tiles::band::tests::cold_directory_cost"


def cold_directories(binary):
    # Hold page storage and algorithms fixed inside the candidate binary.
    # Only the directory constructor changes. The forced glibc mapping
    # control is diagnostic and never changes the normal allocator runs.
    checks = {}
    live = {}
    for mode in ("default", "mapped"):
        env = os.environ.copy()
        if mode == "mapped":
            env.update(MALLOC_MMAP_THRESHOLD_="1", MALLOC_ARENA_MAX="1")
        for i, layout in enumerate(("rows", "flat", "flat", "rows", "flat", "rows")):
            for grid in (32, 64, 128):
                output = subprocess.run(
                    [binary, COLD, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
                    env=dict(env, MD_COLD_GRID=str(grid), MD_COLD_LAYOUT=layout))
                if output.returncode or "test result: ok. 1 passed" not in output.stdout:
                    raise RuntimeError(output.stdout[-1800:])
                line, = (s.split("cold_case ", 1)[1] for s in output.stdout.splitlines()
                         if "cold_case " in s)
                metrics = dict(item.split("=") for item in line.split())
                assert metrics["layout"] == layout and int(metrics["grid"]) == grid
                assert checks.setdefault(grid, metrics["check"]) == metrics["check"]
                blocks = int(metrics["blocks"])
                assert live.setdefault((grid, layout), blocks) == blocks
                if layout == "flat":
                    assert blocks == 1024 and blocks < live[grid, "rows"]
                print("cold_directory_pair", mode, i, line, flush=True)


def main():
    with tempfile.TemporaryDirectory() as folder:
        directory = Path(folder)
        old = directory / "old"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        try:
            fixture = Path("crates/canvas/src/tiles/directory_bench.rs")
            assert (old / fixture).read_bytes() == fixture.read_bytes()
            prepare(old, directory / "prior", "canvas")
            prepare(Path.cwd(), directory / "current", "canvas")
            checks = {}
            for i, label in enumerate(("prior", "current", "current", "prior", "current", "prior")):
                for width in (1, 2, 8, 32, 128):
                    output = subprocess.run(
                        [directory / label, TEST, "--exact", "--ignored", "--nocapture",
                         "--test-threads=1"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                        text=True, env=dict(os.environ, MD_DIRECTORY_WIDTH=str(width)))
                    if output.returncode or "test result: ok. 1 passed" not in output.stdout:
                        raise RuntimeError(output.stdout[-1800:])
                    line, = (s.split("directory_case ", 1)[1] for s in output.stdout.splitlines()
                             if "directory_case " in s)
                    metrics = dict(p.split("=") for p in line.split())
                    assert int(metrics["width"]) == width and int(metrics["kib"]) > 0
                    assert checks.setdefault(width, metrics["check"]) == metrics["check"]
                    print("directory_pair", i, label, line, flush=True)
            cold_directories(directory / "current")
        finally:
            subprocess.run(["git", "worktree", "remove", old], check=True)


if __name__ == "__main__":
    main()
