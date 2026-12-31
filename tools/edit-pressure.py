"""Measure the same editing operations; never read external images or scripts."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from layered import prepare

BASE = "75f36c31dcbb58a0c309834a729b87ca0a036fe4"


def main(compare):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        order = ["current"]
        if compare:
            old = folder / "prior"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/studio/src/filters/adjust/analysis/pressure.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                f.write("\n#[cfg(test)]\nmod pressure;\n")
            prepare(old, folder / "prior.bin", "studio")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "studio")
        for kind in ["turn", "crop", "scale", "levels", "overlay", "blur"]:
            ref = None
            for index, rev in enumerate(order):
                env = dict(os.environ, MALLOC_ARENA_MAX="2", MD_EDIT_PASS=kind)
                run = subprocess.run([folder / (rev + ".bin"), "editing_a_compressed_project", "--ignored",
                                      "--nocapture", "--test-threads=1"], env=env, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, text=True, timeout=180)
                if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                    raise RuntimeError(run.stdout[-1200:])
                row, = [line.split("cold_edit ")[1] for line in run.stdout.splitlines()
                        if "cold_edit " in line]
                ref = ref or row.split()[-1]
                assert row.split()[-1] == ref
                if compare and rev == "current":
                    assert row.split()[1] == row.split()[2], row
                print("edit_cost", rev, index, row, flush=True)


if __name__ == "__main__":
    main("--compare" in sys.argv)
