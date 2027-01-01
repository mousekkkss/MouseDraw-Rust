"""Paired whole-program link tests. Keep every production memory and ink check."""
import os
from pathlib import Path
import tempfile
import time

from code_footprint import measure
from layered import CASES, prepare, run


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    failures = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for mode in ("thin", "fat"):
            os.environ["CARGO_PROFILE_RELEASE_LTO"] = mode
            start = time.monotonic()
            prepare(Path.cwd(), root / mode)
            print("profile_link", mode, round(time.monotonic() - start, 2), flush=True)
            measure(root / mode)
        os.environ.update(MD_TEST_SERIAL_TRUTH="1", MD_TEST_RECOVERY_COUNTS="1",
                          MD_TEST_BURST="1")
        cases = [CASES["shallow512"][1], CASES["shallow512"][2],
                 (4096, 1536, 4096, 48, 8, 512, 0, 0),
                 (4096, 1536, 8192, 128, 16, 2048, 0, 0)]
        for i, case in enumerate(cases):
            os.environ["MD_TEST_FREE"] = str(case[1])
            if i:
                os.environ["MD_TEST_PACED_PAINT"] = "1"
            seed = root / f"layered-{i}"
            first = None
            for seq, mode in enumerate(("thin", "fat", "fat", "thin", "fat", "thin")):
                digest = run(root / mode, mode, case, seq, seed, False)
                if not digest:
                    failures.append((case, mode, seq))
                elif first is None:
                    first = digest
                else:
                    assert first == digest, (mode, case, seq)
        assert not failures, failures


if __name__ == "__main__":
    main()
