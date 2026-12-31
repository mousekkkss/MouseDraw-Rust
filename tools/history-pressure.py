"""Compare the same scratch I/O fixture under alternating fresh processes."""
from pathlib import Path
import subprocess
import tempfile
from layered import prepare

BASE = "6b359ec9ae5ea6c26ce9c4b210ae78d5039086ad"


def main():
    with tempfile.TemporaryDirectory() as root:
        folder = Path(root)
        old = folder / "prior"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        test = Path("crates/workset/src/spool/tests.rs")
        (old / test).write_bytes(test.read_bytes())
        prepare(old, folder / "prior.bin", "workset")
        prepare(Path.cwd(), folder / "current.bin", "workset")
        anchors = {}
        for step, rev in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            data = subprocess.run([folder / (rev + ".bin"), "timed_archive_roundtrip",
                                   "--ignored", "--nocapture", "--test-threads=1"],
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            if data.returncode or "test result: ok. 1 passed" not in data.stdout:
                raise RuntimeError(data.stdout[-1024:])
            cases = [l.split("scratch_io ")[1] for l in data.stdout.splitlines() if "scratch_io " in l]
            assert len(cases) == 3
            for case in cases:
                profile, size, charge, *_ = case.split()
                assert anchors.setdefault(profile, (size, charge)) == (size, charge)
                print("scratch_pair", step, rev, case, flush=True)


if __name__ == "__main__":
    main()
