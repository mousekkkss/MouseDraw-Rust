"""Measure cold OpenRaster writes; never read external images or scripts."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from layered import prepare

BASE = "d4b0ce522f5db7cb22c2ec35524c93bf3c71fefb"


def main(compare):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        order = ["current"]
        if compare:
            old = folder / "prior"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/interchange/src/ora/cold.rs")
            (old / test).write_bytes(test.read_bytes())
            with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                f.write("\n#[cfg(test)]\nmod cold;\n")
            prepare(old, folder / "prior.bin", "interchange")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "interchange")
        for kind in ["mono", "rgba", "sparse"]:
            ref = None
            for index, rev in enumerate(order):
                env = dict(os.environ, MALLOC_ARENA_MAX="2", MD_EXPORT_CASE=kind)
                if compare and rev == "current":
                    env["MD_MUST_STAY_COLD"] = "true"
                run = subprocess.run([folder / (rev + ".bin"), "round_trip_cold_layers", "--ignored",
                                      "--nocapture", "--test-threads=1"], env=env, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, text=True, timeout=180)
                if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                    raise RuntimeError(run.stdout[-1200:])
                row, = [line.split("cold_export ")[1] for line in run.stdout.splitlines()
                        if "cold_export " in line]
                ref = ref or row.split()[-1]
                assert row.split()[-1] == ref
                print("export_cost", rev, index, row, flush=True)


if __name__ == "__main__":
    main("--compare" in sys.argv)
