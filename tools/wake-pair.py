"""Measure the first autosave after each real suspend and history round-trip."""
from pathlib import Path
import argparse
import hashlib
import os
import subprocess
import tempfile

from layered import CASES, prepare, run


REVISIONS = {
    "prior": "962b5c508a93f13132085b922d6eeee8f91a6c14",
    "current": "818f3daca45b7b2531bf21258e61f5b161ecd90d",
}


def main(case):
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    os.environ.update(MD_TEST_CYCLES="120", MD_TEST_SAVE_COST="1")
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        source = Path("crates/studio/src/paint/tests/memory/sustain.rs")
        expected = None
        for version, commit in REVISIONS.items():
            folder = root / (version + "-tree")
            subprocess.run(["git", "merge-base", "--is-ancestor", commit, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", folder, commit], check=True)
            driver = hashlib.sha256((folder / source).read_bytes()).hexdigest()
            if expected is None:
                expected = driver
            assert driver == expected
            print("driver_sha256", version, commit, driver, flush=True)
            prepare(folder, root / version, features="save-trace")
        reference = None
        fixture, = CASES[case]
        for seq, version in enumerate(("prior", "current", "current", "prior")):
            print("wake_ab", seq, version, case, flush=True)
            digest = run(root / version, version, fixture, seq, root / "seed", False)
            assert digest
            if reference is None:
                reference = digest
            assert digest == reference
        print("wake_exact", case, "4 processes 480 groups", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("case", choices=[case for case in CASES if case.startswith("cycle")])
    main(**vars(parser.parse_args()))
