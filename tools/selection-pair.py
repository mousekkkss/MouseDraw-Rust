"""Use exactly the baseline selection fixtures on the same hosted machine."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

from layered import prepare

BASE = "ea01ba66836cc8adf3bea95d8111de47b27f6517"
TESTS = {
    "mds": ("crates/mds/src/tests/selection_history.rs",
            "tests::selection_history::cold_selection_round_trip", "a16_history",
            "layers loaded steps first_disk peak_disk"),
    "workset": ("crates/workset/src/spool/tests/selection/cost.rs",
                "spool::tests::selection::cost::a16_spool_counts", "a16_spool",
                "decoded disk writes written"),
}


def main(package, live):
    assert os.environ["GITHUB_ACTIONS"] == "true" and __debug__
    source, test, mark, extra = TESTS[package]
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        base = folder / "old"
        parent = "f4eafb19ea1dd5314d9014ae68b49aba7d7f22a3" if live else BASE
        subprocess.run(["git", "merge-base", "--is-ancestor", parent, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", base, parent], check=True)
        assert (base / source).read_bytes() == Path(source).read_bytes()
        for name, checkout in (("prior", base), ("current", Path.cwd())):
            prepare(checkout, folder / name, package=package)
        if package == "workset":
            subprocess.run([folder / "current", "spool::tests::selection::", "--test-threads=1"],
                           check=True)
        for edge in ("4096", "8192", "16384"):
            modes = ["repeat", "four", "pixel"]
            if edge != "16384":
                modes.extend(("split", "invert", "unique"))
            for mode in modes:
                oracle = None
                for seq, rev in enumerate(("prior", "current", "current", "prior", "prior", "current")):
                    proc = subprocess.run(
                        [folder / rev, test, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                        env=dict(os.environ, MD_A16_EDGE=edge, MD_A16_MODE=mode),
                        text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=100)
                    if proc.returncode or "test result: ok. 1 passed" not in proc.stdout:
                        print(proc.stdout[-1800:])
                        raise RuntimeError((package, edge, mode, rev, seq))
                    line, = [part.split(mark + " ", 1)[1] for part in proc.stdout.splitlines()
                             if mark + " " in part]
                    print("selection_pair", "rev=" + rev, f"seq={seq}", line, flush=True)
                    row = dict(re.findall(r"(\w+)=(\w+)", line))
                    assert (row["edge"], row["mode"]) == (edge, mode)
                    values = tuple(row[key] for key in ("pages source charge crc " + extra).split())
                    if oracle is None:
                        oracle = values
                    assert oracle == values, (edge, mode, rev, seq, oracle, values)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("package", choices=TESTS)
    parser.add_argument("--live", action="store_true")
    args = parser.parse_args()
    main(args.package, args.live)
