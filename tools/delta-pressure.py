"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import subprocess
import os
import resource
import sys
import tempfile
from layered import prepare

BASE = "162fb79bd79aba18a9951f298fcde1d2d14472c9"


def main(paired, versions):
    if versions:
        assert os.environ.get("GITHUB_ACTIONS") == "true"
    base = "4efd4bbe5bc62425222655c2648ab0faf0ca75f3" if versions else BASE
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired or versions:
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
            test = Path("crates/delta/src/tests/pressure.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            if not versions:
                with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                    f.write("\nmod pressure;\n")
            try:
                prepare(old, folder / "prior.bin", "delta")
            finally:
                subprocess.run(["git", "worktree", "remove", "--force", old], check=True)
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "delta")
        reference = {}
        for i, rev in enumerate(order):
            for kind in range(4):
                def limit():
                    cap = 512 << 20
                    resource.setrlimit(resource.RLIMIT_AS, (cap, cap))
                run = subprocess.run([folder / (rev + ".bin"), "collaborative_pages_cost", "--ignored",
                                      "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, text=True, preexec_fn=limit,
                                     env=dict(os.environ, MD_DELTA_CASE=str(kind), MALLOC_ARENA_MAX="2"))
                if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                    raise RuntimeError(run.stdout[-1300:])
                row = next(s.split("delta_case ")[1] for s in run.stdout.splitlines() if "delta_case " in s)
                fields = row.split()
                assert len(fields) == 18 and int(fields[0]) == kind
                assert reference.setdefault(kind,fields[:5]) == fields[:5], (row,reference[kind])
                print("delta_result", i, rev, row, flush=True)


if __name__ == "__main__":
    main("--compare" in sys.argv, "--versions" in sys.argv)
