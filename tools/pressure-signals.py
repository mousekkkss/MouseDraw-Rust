"""Exercise OS budget signals independently of a tight virtual address cap."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

from layered import STREAKS, prepare, run


def main(base=None):
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    os.environ.update(CARGO_PROFILE_RELEASE_LTO="thin", MD_TEST_SERIAL_TRUTH="1",
                      MD_TEST_PACED_PAINT="1", MD_TEST_RECOVERY_COUNTS="1",
                      MD_TEST_BURST="1", MD_TEST_SYNTHETIC_TRIM="0",
                      MD_TEST_BRUSHES=STREAKS["shallow-color4"][1])
    # Substantial address headroom on every run. No anonymous reservation
    # should be refused. Change only the platform's reported budget.
    case = (8192, 8192, 4096, 48, 16, 4096, 0, 0)
    signals = [(191, 0), (192, 0), (0, 1), (256, 1), (2048, 0)]
    order = ["current"] * 2
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        if base is not None:
            assert len(base) == 40 and all(c in "0123456789abcdef" for c in base)
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", root / "before", base], check=True)
            prepare(root / "before", root / "prior")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), root / "current")
        seed = root / "seed"
        truth = None
        failures = []
        for seq, build in enumerate(order):
            for i, (free, low) in enumerate(signals):
                os.environ.update(MD_TEST_FREE=str(free), MD_TEST_OS_LOW=str(low))
                print("case_pair", "signal", i, build, seq, "free", free, "low", low, flush=True)
                result = run(root / build, build, case, seq, seed, False)
                if not result:
                    failures.append([i, build, seq])
                    continue
                if truth is None:
                    truth = result
                assert truth == result, (i, build, seq)
        assert not failures, failures


if __name__ == "__main__":
    main(*sys.argv[1:])
