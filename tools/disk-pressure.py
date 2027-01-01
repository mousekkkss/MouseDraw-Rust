"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
from layered import prepare

SPARE = "--spare" in sys.argv
DECODE = "--decode" in sys.argv
PREDICT = "--predict" in sys.argv or SPARE or DECODE
BASE = "13704129faeb8639450cedfb3778e0d28f2933db" if PREDICT else "7b0f4a14dc8aa7ce51fdf14c9727bc47ca4af7a2"
if DECODE:
    BASE = "4bbc50d10a94d7e5d0aac6be2c5770176b637dd5"
if SPARE:
    os.environ["MD_TEST_SPARE_DISK"] = "1"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/workset/src/spool/tests/dense_pages.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            if not PREDICT:
                with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                    f.write("\nmod dense_pages;\n")
            prepare(old, folder / "prior.bin", "workset")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "workset")
        reference = {}
        repeat = {}
        for i, rev in enumerate(order):
            run = subprocess.run([folder / (rev + ".bin"), "dense_scratch_pages", "--ignored",
                                  "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            rows = [line.split("disk_sample ")[1] for line in run.stdout.splitlines()
                    if "disk_sample " in line]
            assert len(rows) == 11
            for row in rows:
                mode, size, charge, digest, *_ = row.split()
                # Compact memory pages may cost less than the earlier raw
                # pages. The native probe thaws at this exact charge, checks
                # actual page cost and requires one byte less to fail.
                value = (int(size), int(charge), digest)
                baseline = reference.setdefault(mode, value)
                assert digest == baseline[2] and value[0] <= baseline[0], (row, baseline)
                assert 0 < value[1] <= baseline[1], (row, baseline)
                assert value == repeat.setdefault((rev, mode), value), row
                print("disk_result", i, rev, row, flush=True)
            assert len(reference) == 11


if __name__ == "__main__":
    main("--compare" in sys.argv)
