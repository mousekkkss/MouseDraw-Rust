"""Compare sparse selection operators with all logical and disk budgets intact."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tempfile

from layered import prepare

TEST = "tests::sparse::cost::combine_to_cold_history"
FIXTURE = "crates/selection/src/tests/sparse"
MODES = ("repeat", "four", "unique", "split", "limited", "reverse", "overlap")


def main(base, inverse):
    test, mark, label, modes, fields, files = (
        ("tests::inverse::inverse_memory", "a16_inverse ", "inverse_pair",
         ("one", "four", "cycle", "separate", "single_owner", "palette",
          "limited", "palette4", "palette_unique"), "edge mode budget_mib pages charge source",
         ("crates/selection/src/tests/inverse.rs",))
        if inverse else
        (TEST, "a16_combine ", "combine_pair", MODES,
         "edge mode budget_mib pages drawn charge source digest disk",
         (FIXTURE + ".rs", FIXTURE + "/cost.rs"))
    )
    assert __debug__ and os.environ["GITHUB_ACTIONS"] == "true"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        if base:
            assert re.fullmatch("[a-f0-9]{40}", base)
            old = root / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
            for name in files:
                assert (old / name).read_bytes() == Path(name).read_bytes()
            prepare(old, root / "prior", package="selection")
        prepare(Path.cwd(), root / "current", package="selection")
        subprocess.run([root / "current", "--test-threads=1"], check=True)
        order = ("prior", "current", "current", "prior", "prior", "current") if base else ("current",)
        for edge in (4096, 8192):
            for mode in modes:
                reference = None
                for seq, name in enumerate(order):
                    result = subprocess.run(
                        [root / name, test, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                        env=dict(os.environ, MD_A16_MODE=mode, MD_A16_EDGE=str(edge)),
                        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=90)
                    if result.returncode or "test result: ok. 1 passed" not in result.stdout:
                        print(result.stdout[-2400:])
                        raise RuntimeError((name, edge, mode))
                    row, = [line.split(mark, 1)[1] for line in result.stdout.splitlines()
                            if mark in line]
                    print(label, f"rev={name}", f"seq={seq}", row, flush=True)
                    data = dict(re.findall(r"(\w+)=(\w+)", row))
                    assert data["mode"] == mode and int(data["edge"]) == edge
                    essential = tuple(data[k] for k in fields.split())
                    if reference is None:
                        reference = essential
                    assert reference == essential, (name, edge, mode, reference, essential)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--base")
    parser.add_argument("--inverse", action="store_true")
    args = parser.parse_args()
    main(args.base, args.inverse)
