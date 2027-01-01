"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "c3caceb545ee7a0276d4084d51c9a4c5d36aa728"
if "--palette" in sys.argv:
    BASE = "3ea5098a2cc762207a95b1e8068bd524c2f5df05"

if "--channels" in sys.argv:
    BASE = "1f70b03d5ac9333f402892c432fe6b5d95777799"
    os.environ["MD_CHANNEL_PAIR"] = "1"


if "--runs" in sys.argv:
    BASE = "abedf1ef44631a98b1a0af496f3cd7c8c92f61f5"
    os.environ["MD_RUNS"] = "1"


if "--row-plan" in sys.argv:
    assert "--runs" in sys.argv
    BASE = "ee9df4f6569a5f2372a01e2c7645b22dfd386d98"


if "--solids" in sys.argv:
    BASE = "b6a42f4a2467c0ea77156c4e4ccfab5b8b162656"
    os.environ["MD_SOLIDS"] = "1"


if "--components" in sys.argv:
    BASE = "d49adab768864dcc50632cf1e10676894b9a2232"
    os.environ["MD_COMPONENTS"] = "1"


if "--ranges" in sys.argv:
    BASE = "c239dabe3e4319b805f8676fddbd61b797cdbfc6"
    os.environ["MD_RANGES"] = "1"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/canvas/src/tiles/rows/dense/footprint.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            probe = test.read_text(encoding="utf-8")
            if "--ranges" not in sys.argv:
                # The general cold layout probes also target revisions
                # before the transient history entry point was added.
                probe = probe.replace("Tile::compact_transient_samples(t.contiguous_pixels().unwrap())",
                                      "t.compact_for_memory()")
            (old / test).write_text(probe, encoding="utf-8")
            dense = old / test.parent.with_suffix(".rs")
            if "mod footprint;" not in dense.read_text(encoding="utf-8"):
                with dense.open("a", encoding="utf-8") as f:
                    f.write("\nmod footprint;\n")
            prepare(old, folder / "prior.bin", "canvas")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "canvas")
        reference = None
        for i, rev in enumerate(order):
            output = folder / f"words-{i}"
            output.mkdir()
            run = subprocess.run([folder / (rev + ".bin"), "cold_line_footprint", "--ignored",
                                  "--nocapture", "--test-threads=1"], cwd=output, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            cases = [s.split("page_case ")[1] for s in run.stdout.splitlines() if "page_case " in s]
            count = 26 if "--channels" in sys.argv else 18
            indices = range(26, 33) if "--runs" in sys.argv else range(count)
            if "--components" in sys.argv:
                indices = range(33, 43)
            if "--ranges" in sys.argv:
                indices = range(43, 52)
            if "--solids" in sys.argv:
                indices = range(52, 58)
            assert len(cases) == len(indices)
            sizes = {int(k): int(n) for k,n,*_ in (s.split() for s in cases)}
            assert set(sizes) == set(indices)
            if reference is None:
                reference = sizes
            assert all(sizes[i] <= n for i,n in reference.items())
            for case in cases:
                print("page_result", i, rev, case, flush=True)


if __name__ == "__main__":
    main("--compare" in sys.argv)
