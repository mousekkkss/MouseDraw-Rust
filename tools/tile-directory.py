"""Bound the cost of sparse directory changes relative to full rows."""
from pathlib import Path
import os
import subprocess
import tempfile
from layered import prepare

BASE = "457ddf5c67abe94f665c7979f546e43e96fbd157"
TEST = "tiles::directory_bench::plane_index_and_snapshot"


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
        finally:
            subprocess.run(["git", "worktree", "remove", old], check=True)


if __name__ == "__main__":
    main()
