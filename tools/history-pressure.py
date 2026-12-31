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
        # Only the timed fixture is shared. Regression tests exercising new
        # APIs must continue to run exclusively against their own revision.
        timing = test.with_suffix("") / "measurement.rs"
        (old / timing).parent.mkdir(parents=True, exist_ok=True)
        (old / timing).write_bytes(timing.read_bytes())
        with (old / test).open("a", encoding="utf-8") as f:
            f.write("\nmod measurement;\n")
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
                digest = case.split()[-1]
                anchor = anchors.setdefault(profile, (int(size), charge, digest))
                assert int(size) <= anchor[0] and (charge, digest) == anchor[1:], (anchor, case)
                print("scratch_pair", step, rev, case, flush=True)


if __name__ == "__main__":
    main()
