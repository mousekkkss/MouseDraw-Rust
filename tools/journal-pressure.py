"""Run the full overlapping revision and resume test under isolated limits."""
import os
from pathlib import Path
import subprocess
import tempfile

from layered import prepare

TEST = "project::save::admission::overlap::layered_journal_overlap"


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    failures = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        binary = root / "journal"
        prepare(Path.cwd(), binary)
        for size, tight in [(4096, 352), (8192, 384), (16384, 460)]:
            for limit in (1024, 512, tight):
                with tempfile.TemporaryDirectory(dir=root) as scratch:
                    env = dict(os.environ, MALLOC_ARENA_MAX="2", MD_JOURNAL_EDGE=str(size),
                               MD_JOURNAL_TRACE="1", TMPDIR=scratch)
                    result = subprocess.run(
                        ["prlimit", "--core=0:0", "--as=" + str(limit << 20), "--",
                         binary, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                        env=env, cwd=scratch, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                        text=True)
                    passed = (result.returncode == 0
                              and "test result: ok. 1 passed" in result.stdout
                              and f"journal_overlap edge={size} " in result.stdout)
                    print("journal_case", size, limit, result.returncode, passed, flush=True)
                    print(result.stdout[-3600:], flush=True)
                    if not passed:
                        failures.append((size, limit, result.returncode))
    assert not failures, failures


if __name__ == "__main__":
    main()
