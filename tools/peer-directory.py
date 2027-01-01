"""Alternating in-memory peer sessions with real frames, offline masks and independent UI snapshots."""
import os
from pathlib import Path
import subprocess
import tempfile
import sys

from layered import prepare

BASE = "48f181794020e8a31b643b210407727b27a92bc8"
TEST = "tests::directory_cost::peer_directory_cost"


# In production each initial MDS snapshot carries its real creation time
# inside the compressed manifest. Inject the same synthetic wall clock in
# both disposable builds. The unmodified encode, decode and frame validation
# still run, and every pair must agree on all byte counts and final content.
def prepare_at_clock(tree, exe):
    path = tree / "crates/mds/src/write.rs"
    source = path.read_text()
    end = ".as_millis() as u64;\n    Version {"
    assert source.count(end) == 1
    path.write_text(source.replace(end, """.as_millis() as u64;
    let unix_ms = std::env::var("MD_FIXTURE_MS").map_or(unix_ms, |s| s.parse::<u64>().unwrap());
    Version {"""))
    prepare(tree, exe, "coop")


def exchange(binary, n, clock):
    with tempfile.TemporaryFile() as fp:
        with subprocess.Popen([binary, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                              env=dict(os.environ, MD_PEER_LAYERS=n, MD_FIXTURE_MS=str(clock)),
                              stdout=fp, stderr=subprocess.STDOUT) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        fp.seek(0)
        output = fp.read().decode()
    if child.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(output[-1500:])
    row = output.split("directory_results ", 1)[1].splitlines()[0].split()
    assert len(row) == 7 and row[0] == n and len(row[3]) == 64
    return row, usage.ru_maxrss


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    versions = "--versions" in sys.argv
    base = "4efd4bbe5bc62425222655c2648ab0faf0ca75f3" if versions else BASE
    with tempfile.TemporaryDirectory() as root:
        root = Path(root)
        subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
        for rev, commit in (("prior", base), ("current", "HEAD")):
            work = root / "tree"
            subprocess.run(["git", "worktree", "add", "--detach", work, commit], check=True)
            try:
                if rev == "prior" and not versions:
                    src = Path("crates/coop/src/tests/directory_cost.rs")
                    (work / src).parent.mkdir(exist_ok=True)
                    test = src.read_text()
                    signature = ".mark_shared(&before, after.clone(), None)"
                    assert test.count(signature) == 2
                    (work / src).write_text(test.replace(signature, ".mark_from(&before, (*after).clone(), None)"))
                    with (work / "crates/coop/src/tests.rs").open("a") as f:
                        f.write("\nmod directory_cost;\n")
                prepare_at_clock(work, root / rev)
            finally:
                subprocess.run(["git", "worktree", "remove", "--force", work], check=True)

        checks = {}
        clock = 1798765432100
        for seq, rev in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            for n in ("24", "128", "256"):
                row, peak = exchange(root / rev, n, clock)
                print("directory_ab", rev, seq, *row, peak, flush=True)
                assert checks.setdefault(n, row[1:4]) == row[1:4], (n, rev, seq, checks[n], row[1:4])
        # Vary only the wall clock. Verify both versions at every timestamp.
        # Compare the incremental transfer and final digest across *all* clocks.
        sizes = set()
        for stamp in (1700000000000, 1717171717171, 1798765432100, 1798765432101,
                      1798765432111, 1799876543210, 1800000000000, 1818181818181,
                      1798765414141, 1798765000000, 1798765432543, 1798765405050):
            a, _ = exchange(root / "prior", "24", stamp)
            b, _ = exchange(root / "current", "24", stamp)
            print("snapshot_clock", stamp, a[1:3], b[1:3], flush=True)
            assert a[1:4] == b[1:4], (stamp, a[1:4], b[1:4])
            assert a[2:4] == checks["24"][1:], (stamp, a[2:4], checks["24"])
            sizes.add(int(a[1]))
        print("snapshot_clock_sizes", sorted(sizes), flush=True)


if __name__ == "__main__":
    main()
