"""Alternating in-memory peer sessions with real frames, offline masks and independent UI snapshots."""
import os
from pathlib import Path
import subprocess
import tempfile

from layered import prepare

BASE = "48f181794020e8a31b643b210407727b27a92bc8"
TEST = "tests::directory_cost::peer_directory_cost"


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as root:
        root = Path(root)
        old = root / "old"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        try:
            src = Path("crates/coop/src/tests/directory_cost.rs")
            (old / src).parent.mkdir(exist_ok=True)
            test = src.read_text()
            signature = ".mark_shared(&before, after.clone(), None)"
            assert test.count(signature) == 2
            (old / src).write_text(test.replace(signature, ".mark_from(&before, (*after).clone(), None)"))
            with (old / "crates/coop/src/tests.rs").open("a") as f:
                f.write("\nmod directory_cost;\n")
            prepare(old, root / "prior", "coop")
            prepare(Path.cwd(), root / "current", "coop")
            checks = {}
            for seq, rev in enumerate(("prior", "current", "current", "prior", "current", "prior")):
                for n in ("24", "128", "256"):
                    with tempfile.TemporaryFile() as fp:
                        with subprocess.Popen([root / rev, TEST, "--exact", "--ignored", "--nocapture",
                                               "--test-threads=1"], env=dict(os.environ, MD_PEER_LAYERS=n),
                                              stdout=fp, stderr=subprocess.STDOUT) as child:
                            _, status, usage = os.wait4(child.pid, 0)
                            child.returncode = os.waitstatus_to_exitcode(status)
                        fp.seek(0)
                        output = fp.read().decode()
                    if child.returncode or "test result: ok. 1 passed" not in output:
                        raise RuntimeError(output[-1500:])
                    row = output.split("directory_results ", 1)[1].splitlines()[0].split()
                    assert len(row) == 7 and row[0] == n and len(row[3]) == 64
                    assert checks.setdefault(n, row[1:4]) == row[1:4]
                    print("directory_ab", rev, seq, *row, usage.ru_maxrss, flush=True)
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", old], check=True)


if __name__ == "__main__":
    main()
