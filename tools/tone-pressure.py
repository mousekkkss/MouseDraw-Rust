"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "0164c7ee1171736d8a5790232405a058ee9c2eff"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/canvas/src/composite/pressure/tone.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            with (old / test.parent.with_suffix(".rs")).open("a", encoding="utf-8") as f:
                f.write("\nmod tone;\n")
            prepare(old, folder / "prior.bin", "canvas")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "canvas")
        reference = None
        for i, rev in enumerate(order):
            output = folder / f"words-{i}"
            output.mkdir()
            run = subprocess.run([folder / (rev + ".bin"), "live_adjustment_cost", "--ignored",
                                  "--nocapture", "--test-threads=1"], cwd=output, stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            cases = [s.split("tone_case ")[1] for s in run.stdout.splitlines() if "tone_case " in s]
            assert len(cases) == 7
            pixels = (output / "words").read_bytes()
            assert len(pixels) == 7 * 65536 * 8
            if reference is None:
                reference = pixels
            assert pixels == reference, (i, rev)
            for case in cases:
                print("tone_result", i, rev, case, flush=True)


if __name__ == "__main__":
    main("--compare" in sys.argv)
