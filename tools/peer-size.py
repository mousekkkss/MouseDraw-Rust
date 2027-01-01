"""Count real tablet edits in isolated 512 MiB Linux processes."""
from pathlib import Path
import os
import sys
import resource
import subprocess
import tempfile

from layered import prepare

BASE = "83bc338d1709c88fd7b6681a3f6e1481add80ebd"
TEST = "tests::length::count_live_tiles"


def cap():
    resource.setrlimit(resource.RLIMIT_AS, (512 << 20, 512 << 20))


def measure(exe, pages):
    with tempfile.TemporaryFile() as out:
        with subprocess.Popen([exe, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                              env=dict(os.environ, MD_SIZE_PAGES=str(pages)), preexec_fn=cap,
                              stdout=out, stderr=subprocess.STDOUT) as child:
            _, status, usage = os.wait4(child.pid, 0)
            child.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        output = out.read().decode()
    if child.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(output[-1500:])
    row = output.split("measure_tiles ", 1)[1].splitlines()[0].split()
    assert len(row) == 9 and int(row[0]) == pages and len(row[4]) == 64
    return row, usage.ru_maxrss


def main():
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        if "--baseline" in sys.argv:
            prepare(Path.cwd(), root / "baseline", "coop")
            for n in (8, 64, 192, 384):
                row, peak = measure(root / "baseline", n)
                print("length_sample", *row, peak, flush=True)
            return
        before = root / "prior-tree"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", before, BASE], check=True)
        src = Path("crates/coop/src/tests/length.rs")
        assert not (before / src).exists()
        (before / src).write_bytes(src.read_bytes())
        with (before / "crates/coop/src/tests.rs").open("a") as f:
            f.write("\nmod length;\n")
        prepare(before, root / "prior", "coop")
        prepare(Path.cwd(), root / "current", "coop")
        checks = {}
        for i, name in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            for n in (8, 64, 192, 384):
                row, peak = measure(root / name, n)
                assert checks.setdefault(n, row[:5]) == row[:5]
                print("length_ab", name, i, *row, peak, flush=True)
        print("length_verified", len(checks), "sizes plus strict applies", flush=True)


if __name__ == "__main__":
    main()
