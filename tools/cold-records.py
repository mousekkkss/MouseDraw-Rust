"""Size, cost and checks for verified small ramp/solid descriptors."""
import os
from pathlib import Path
import subprocess
import tempfile

from layered import prepare

TEST = "tiles::rows::bank_cost::small_plane_records"


def main():
    with tempfile.TemporaryDirectory() as temp:
        binary = Path(temp) / "pages"
        prepare(Path.cwd(), binary, package="canvas")
        signature = None
        sizes = None
        for mode in ("ordinary", "mapped"):
            env = os.environ.copy()
            if mode == "mapped":
                # Cost probe only, never used to pass a pressure sweep.
                env.update(MALLOC_MMAP_THRESHOLD_="1", MALLOC_ARENA_MAX="1")
            for i, group in enumerate((False, True, True, False, True, False)):
                env.pop("MD_RECORD_GROUP", None)
                if group:
                    env["MD_RECORD_GROUP"] = "1"
                run = subprocess.run([binary, TEST, "--ignored", "--exact", "--nocapture", "--test-threads=1"],
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, env=env)
                if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                    raise RuntimeError(run.stdout[-1600:])
                record = run.stdout.split("record_sizes ")[1].splitlines()[0].strip()
                if sizes is None:
                    sizes = record
                    print("record_sizes", record, flush=True)
                assert record == sizes
                row = run.stdout.split("record_cost ")[1].splitlines()[0].strip()
                fields = dict(kv.split("=") for kv in row.split())
                assert fields["grouped"] == str(group).lower()
                if signature is None:
                    signature = fields["check"]
                assert signature == fields["check"]
                print("record_pair", mode, i, row, flush=True)


if __name__ == "__main__":
    main()
