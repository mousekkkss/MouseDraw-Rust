"""Exercise real scratch storage with one synthetic input page per process."""
from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import zlib
from layered import prepare

BASE = "641692fa8a21e68e284e3e2cd95514120342ddcb"
TEST = "spool::tests::record_cost::segment_records"


def probe(binary, label, n, forced):
    env = dict(os.environ, MD_RECORD_COUNT=str(n))
    if forced:
        # Investigative only. No allocator overrides on the acceptance arm.
        env.update(MALLOC_ARENA_MAX="1", MALLOC_MMAP_THRESHOLD_="0")
    result = subprocess.run([binary, TEST, "--ignored", "--exact", "--nocapture", "--test-threads=1"],
                            text=True, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if result.returncode or "test result: ok. 1 passed" not in result.stdout:
        raise RuntimeError(result.stdout[-1600:])
    line = result.stdout.split("spool_record_cost ", 1)[1].splitlines()[0]
    fields = {k: int(v) for k, v in (pair.split("=") for pair in line.split())}
    assert fields["n"] == fields["identities"] == n and fields["queries"] == 65536
    assert fields["disk_bytes"] == n * 26 and fields["raw_bytes"] == n * 32768
    assert fields["stored_bytes"] == 16 and fields["entry_bytes"] == 24
    expected = b"".join(i.to_bytes(2, "little") for i in range(1, n + 1))
    assert fields["check"] == zlib.crc32(expected)
    print("record_group", label, int(forced), line, flush=True)


def main():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        old = root / "old"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        tests = Path("crates/workset/src/spool/tests")
        shutil.copyfile(tests / "record_cost.rs", old / tests / "record_cost.rs")
        with (old / tests.with_suffix(".rs")).open("a") as rs:
            rs.write("\nmod record_cost;\n")
        prepare(old, root / "prior", "workset")
        prepare(Path.cwd(), root / "current", "workset")
        for label in ("prior", "current", "current", "prior", "current", "prior"):
            for count in [1, 4, 32, 160, 3060, 12000]:
                probe(root / label, label, count, False)
            probe(root / label, label, 3060, True)


if __name__ == "__main__":
    main()
