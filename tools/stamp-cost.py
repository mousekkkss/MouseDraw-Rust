"""Time identical sparse stamps and MDS records in fresh processes."""
from pathlib import Path
import subprocess
import sys
import tempfile

from layered import prepare

BASE = "8daa69a584ffb0fa9c60a514b3bfdc0fdd871ee0"


def main():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp)
        order = ["current"] * 3
        if "--compare" in sys.argv:
            old = path / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            try:
                tests = Path("crates/mds/src/tests.rs")
                with (old / tests).open("a") as f:
                    f.write("\nmod stamp_cost;\n")
                driver = tests.with_suffix("") / "stamp_cost.rs"
                source = driver.read_text(encoding="utf-8")
                setup = "let mut cursor = stamp.ordered(records.len());"
                assert source.count(setup) == 1 and source.count("cursor(key)") == 1
                (old / driver).write_text(source.replace(setup, "").replace(
                    "cursor(key)", "stamp.get(key)"), encoding="utf-8")
                prepare(old, path / "previous", "mds")
            finally:
                subprocess.run(["git", "worktree", "remove", "--force", old], check=True)
            order = ["previous", "current", "current", "previous", "current", "previous"]
        prepare(Path.cwd(), path / "current", "mds")
        for seq, rev in enumerate(order):
            cmd = ["/usr/bin/time", "-f", "stamp_rss %M", path / rev,
                   "tests::stamp_cost::ordered_stamp_work", "--exact", "--ignored",
                   "--nocapture", "--test-threads=1"]
            out = subprocess.run(cmd, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            if out.returncode or "test result: ok. 1 passed" not in out.stdout:
                raise RuntimeError(out.stdout[-1800:])
            for row in ("stamp_time", "stamp_file", "stamp_rss"):
                lines = [s.split(row + " ", 1)[1] for s in out.stdout.splitlines() if row + " " in s]
                assert len(lines) == (7 if row == "stamp_time" else 1)
                for note in lines:
                    print(row, rev, seq, note, flush=True)


if __name__ == "__main__":
    main()
