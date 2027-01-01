"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "c5cb8d734cee4a2def3ecd4778c24157bd60c1bf"


def main(paired):
    hibernate = "--hibernate" in sys.argv
    case = "hibernation_cost" if hibernate else "adjacent_history_cost"
    # The paired revision contains the identical 13-version test with
    # a serial freeze_history loop. Both sides restore all pixels.
    base = "8f73e8e3526d834780dd485bf6b0f99717eb6b61" if hibernate else BASE
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
            if not hibernate:
                test = Path("crates/workset/src/spool/tests/adjacent.rs")
                (old / test).parent.mkdir(parents=True, exist_ok=True)
                (old / test).write_bytes(test.read_bytes())
                with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                    f.write("\nmod adjacent;\n")
            prepare(old, folder / "prior.bin", "workset")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "workset")
        reference = {}
        charges = {}
        for i, rev in enumerate(order):
            run = subprocess.run([folder / (rev + ".bin"), case, "--ignored",
                                  "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            rows = [line.split("adjacent_case ")[1] for line in run.stdout.splitlines()
                    if "adjacent_case " in line]
            assert len(rows) == 4
            for row in rows:
                mode, size, charge, digest, *_ = row.split()
                print("adjacent_result", i, rev, row, flush=True)
                assert reference.setdefault(mode, (size, digest)) == (size, digest)
                # Identical archives can now decode to smaller exact row
                # representations. The Rust probe also checks the actual
                # restored storage against each reservation, version by version.
                charge = int(charge)
                assert charge > 0 and charges.setdefault((mode, rev), charge) == charge
                if rev == "current" and paired:
                    prior = charges[mode, "prior"]
                    if int(mode) < 2:
                        assert charge <= prior, (mode, prior, charge)
                    else:
                        assert charge == prior, (mode, prior, charge)
            assert len(reference) == 4


if __name__ == "__main__":
    main("--compare" in sys.argv)
