"""Paired real strokes. No footprint instrumentation in either build."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

from layered import prepare, run

MODES = {
    "mixed": "grain,paper,mono,color,multiply",
    "multiply": ",".join(["multiply"] * 5),
    "color": ",".join(["color"] * 5),
}

# (device tier, RLIMIT_AS, edge, layers, depth, tip, preset set, pressure)
SETS = {
    "small": [(4096, 1536, 4096, 48, bits, size, "multiply", 0)
              for bits in (8, 16) for size in (256, 512, 1024)],
    "large": [(4096, 1536, 4096, 48, bits, size, "multiply", 0)
              for bits in (8, 16) for size in (2048, 4096)],
    "base": [(512, 192, 4096, 48, 16, 1024, "mixed", 1),
             (512, 352, 4096, 48, 16, 4096, "multiply", 1),
             (1024, 460, 4096, 48, 16, 4096, "multiply", 0),
             (4096, 864, 16384, 256, 16, 4096, "mixed", 1),
             (8192, 1536, 4096, 48, 16, 2048, "color", 0)],
    "color": [(4096, 1536, 4096, 48, bits, size, "color", 0)
              for bits in (8, 16) for size in (2048, 4096)],
}


def main(parent, suite, label):
    assert __debug__ and os.environ["GITHUB_ACTIONS"] == "true"
    assert re.fullmatch("[a-f0-9]{40}", parent)
    assert re.fullmatch("[a-z0-9-]+", label)
    os.environ.update(CARGO_PROFILE_RELEASE_LTO="thin",
                      MD_TEST_SERIAL_TRUTH="1", MD_TEST_PACED_PAINT="1",
                      MD_TEST_RECOVERY_COUNTS="1", MD_TEST_BURST="1")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        previous = root / "old"
        subprocess.run(["git", "merge-base", "--is-ancestor", parent, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", previous, parent], check=True)
        for name, checkout in (("prior", previous), ("current", Path.cwd())):
            prepare(checkout, root / name)
        for index, (tier, cap, edge, layers, bits, size, brushes, pressure) in enumerate(SETS[suite]):
            os.environ.update(MD_TEST_BRUSHES=MODES[brushes], MD_TEST_SYNTHETIC_TRIM=str(pressure))
            if pressure:
                os.environ["MD_TEST_FREE"] = str(cap)
            else:
                os.environ.pop("MD_TEST_FREE", None)
            case = (tier, cap, edge, layers, bits, size, 0, 0)
            oracle = None
            order = ("prior", "current", "current", "prior", "current", "prior", "prior", "current")
            for seq, rev in enumerate(order):
                print("case_pair", label, index, rev, seq, flush=True)
                result = run(root / rev, rev, case, seq, root / f"seed-{index}", False)
                assert result, (case, seq, rev)
                if oracle is None:
                    oracle = result
                assert result == oracle, (case, seq, rev)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("parent")
    parser.add_argument("suite", choices=SETS)
    parser.add_argument("label")
    args = parser.parse_args()
    main(args.parent, args.suite, args.label)
