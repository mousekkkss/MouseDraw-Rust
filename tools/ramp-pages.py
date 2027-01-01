"""Compare cold gradient pages, verifying every pixel before timing."""
from pathlib import Path
import subprocess
import tempfile

from layered import prepare

BASE = "ac5f42474910536a64cd680b0de7004cb3d6ed1c"
TEST = "tiles::rows::dense::runs::bench::cold_ramp_bytes_and_reads"


def main():
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "base"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        try:
            probe = Path("crates/canvas/src/tiles/rows/dense/runs/bench.rs")
            assert (old / probe).read_bytes() == probe.read_bytes()
            prepare(old, folder / "prior", "canvas")
            prepare(Path.cwd(), folder / "current", "canvas")
            for index, label in enumerate(("prior", "current", "current", "prior", "current", "prior")):
                output = subprocess.run(
                    [folder / label, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                if output.returncode or "test result: ok. 1 passed" not in output.stdout:
                    raise RuntimeError(output.stdout[-1500:])
                seen = set()
                for line in output.stdout.splitlines():
                    if "ramp_reads kind=" in line:
                        result = line.split("ramp_reads kind=", 1)[1]
                        seen.add(result.split()[0])
                        print("ramp_pair", index, label, result, flush=True)
                assert seen == {"single", "duet", "uneven", "byte", "quad"}
        finally:
            subprocess.run(["git", "worktree", "remove", str(old)], check=True)


if __name__ == "__main__":
    main()
