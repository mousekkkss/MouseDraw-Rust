"""One independent double-tip contact per process, including four snapshots."""
from itertools import product
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "1a553d351aeba95972a50b0b4f2546deb8fceea1"


STRIP = "--strip" in sys.argv
if STRIP:
    BASE = "e5834aa5c53108763612ca029376d1173127e82a"


def run(binary, rev, seq, params, reference):
    with tempfile.TemporaryFile() as fp:
        with subprocess.Popen([binary, "trains::independent_footprint", "--ignored", "--nocapture",
                               "--test-threads=1"], stdout=fp, stderr=subprocess.STDOUT,
                              env=dict(os.environ, MD_TWO_TIPS=params, MALLOC_ARENA_MAX="2")) as job:
            _, status, usage = os.wait4(job.pid, 0)
            job.returncode = os.waitstatus_to_exitcode(status)
        fp.seek(0)
        output = fp.read().decode()
    if job.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(params + " " + output[-1200:])
    row = output.split("double_train ", 1)[1].splitlines()[0]
    digest = row.split()[0]
    assert reference.setdefault(params, digest) == digest
    print("train_pressure", rev, seq, params, row, usage.ru_maxrss, flush=True)


def main():
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        order = ["current"]
        if "--compare" in sys.argv:
            old = folder / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            parent = Path("crates/canvas/src/history/partition/tests/prefixes.rs")
            for path in [parent, parent.with_suffix("") / "trains.rs"]:
                (old / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, old / path)
            prepare(old, folder / "prior", "canvas")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current", "canvas")
        reference = {}
        types = (["strip", "strip_dual", "strip_wet", "strip_axes"] if STRIP else
                 ["round", "grain", "paper", "rgb"])
        for seq, rev in enumerate(order):
            for bits, size, kind in product([8, 16], [256, 512, 1024, 2048, 4096], types):
                run(folder / rev, rev, seq, f"{bits} {size} {kind}", reference)
            assert len(reference) == 40


if __name__ == "__main__":
    main()
