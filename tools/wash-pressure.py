"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "301f7d18f54ed3782160c415a394136b68c54835"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/ink/src/tests/measurement/packets/wet/scales.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                f.write("\nmod scales;\n")
            prepare(old, folder / "prior.bin", "ink")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "ink")
        reference = {}
        for i, rev in enumerate(order):
            run = subprocess.run([folder / (rev + ".bin"), "wash_material_cost", "--ignored",
                                  "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            cases = [s.split("wash_case ")[1] for s in run.stdout.splitlines() if "wash_case " in s]
            assert len(cases) == 20
            for case in cases:
                kind, size, high, marks, ns, key = case.split()
                assert reference.setdefault((kind, size, high), (marks, key)) == (marks, key)
                print("wash_result", i, rev, kind, size, high, marks, ns, flush=True)
            assert len(reference) == 20


if __name__ == "__main__":
    main("--compare" in sys.argv)
