"""Compare cold gradient pages, verifying every pixel before timing."""
from pathlib import Path
import subprocess
import tempfile
import sys

from layered import prepare

BASE = "ac5f42474910536a64cd680b0de7004cb3d6ed1c"
TEST = "tiles::rows::dense::runs::bench::cold_ramp_bytes_and_reads"


def main():
    grids = "--grid" in sys.argv
    test = "tiles::rows::dense::runs::grid_bench::sparse_ramp_grid_and_rows" if grids else TEST
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "base"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        module = old / "crates/canvas/src/tiles/rows/dense/runs.rs"
        source = module.read_bytes()
        grid = Path("crates/canvas/src/tiles/rows/dense/runs/grid_bench.rs")
        created = False
        try:
            if grids:
                with (old / grid).open("xb") as output:
                    created = True
                    output.write(grid.read_bytes())
                module.write_bytes(source + b"\n#[cfg(test)]\nmod grid_bench;\n")
            probe = Path("crates/canvas/src/tiles/rows/dense/runs/bench.rs")
            assert (old / probe).read_bytes() == probe.read_bytes()
            prepare(old, folder / "prior", "canvas")
            prepare(Path.cwd(), folder / "current", "canvas")
            for index, label in enumerate(("prior", "current", "current", "prior", "current", "prior")):
                output = subprocess.run(
                    [folder / label, test, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                if output.returncode or "test result: ok. 1 passed" not in output.stdout:
                    raise RuntimeError(output.stdout[-1500:])
                seen = set()
                for line in output.stdout.splitlines():
                    if grids and "ramp_grid kind=" in line:
                        result = line.split("ramp_grid kind=", 1)[1]
                        kind, n = result.split()[:2]
                        seen.add((kind, int(n.removeprefix("n="))))
                        print("ramp_grid_pair", index, label, result, flush=True)
                    elif not grids and "ramp_reads kind=" in line:
                        result = line.split("ramp_reads kind=", 1)[1]
                        seen.add(result.split()[0])
                        print("ramp_pair", index, label, result, flush=True)
                kinds = {"single", "duet", "uneven", "byte", "quad"}
                if grids:
                    assert seen == {(k, n) for k in kinds for n in (1, 2, 4, 8, 16, 32, 64)}
                else:
                    assert seen == kinds
        finally:
            if created:
                module.write_bytes(source)
                (old / grid).unlink()
            subprocess.run(["git", "worktree", "remove", str(old)], check=True)


if __name__ == "__main__":
    main()
