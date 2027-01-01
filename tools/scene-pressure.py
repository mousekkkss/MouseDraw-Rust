"""CPU planning of a sparse, clipped, dense or occluded display with no GPU."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "6c54bba19f2a816b3e1682d209791c14f75ad2d6"


def run(binary, rev, seq, params, reference):
    with tempfile.TemporaryFile() as fp:
        with subprocess.Popen([binary, "pressure::projection_budget", "--ignored", "--nocapture",
                               "--test-threads=1"], stdout=fp, stderr=subprocess.STDOUT,
                              env=dict(os.environ, MD_SCENE_CASE=params, MALLOC_ARENA_MAX="2")) as job:
            _, status, usage = os.wait4(job.pid, 0)
            job.returncode = os.waitstatus_to_exitcode(status)
        fp.seek(0)
        output = fp.read().decode()
    if job.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(params + " " + output[-1200:])
    row = output.split("scene_pressure ", 1)[1].splitlines()[0]
    digest = row.split()[0]
    assert reference.setdefault(params, digest) == digest
    print("scene_cost", rev, seq, params, row, usage.ru_maxrss, flush=True)


def main():
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        order = ["current"]
        if "--compare" in sys.argv:
            old = folder / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            parent = Path("crates/composite-gpu/src/scene.rs")
            probe = Path("crates/composite-gpu/src/scene/pressure.rs")
            (old / probe).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(probe, old / probe)
            with (old / parent).open("a", encoding="utf-8") as src:
                src.write("\n#[cfg(test)]\nmod pressure;\n")
            prepare(old, folder / "prior", "composite-gpu")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current", "composite-gpu")
        reference = {}
        for seq, rev in enumerate(order):
            cases = ["2048 24 1 0", "4096 48 0 0", "8192 128 0 0", "16384 128 0 0",
                     "4096 48 48 0", "8192 128 24 0", "16384 128 9 0", "4096 128 128 1",
                     "8192 128 48 1", "16384 128 12 1"]
            for params in cases:
                run(folder / rev, rev, seq, params, reference)
            assert len(reference) == len(cases)


if __name__ == "__main__":
    main()
