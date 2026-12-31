"""Measure paired lossless OpenRaster write, decode and integrity verification."""
import json
from pathlib import Path
import subprocess
import tempfile

from layered import prepare

BASE = "d4b0ce522f5db7cb22c2ec35524c93bf3c71fefb"


def main():
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        prior = folder / "prior"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", prior, BASE], check=True)
        example = Path("crates/interchange/examples/bench_ora.rs")
        assert (prior / example).read_bytes() == example.read_bytes()
        for source, rev in [(prior, "prior"), (Path.cwd(), "current")]:
            prepare(source, folder / (rev + ".bin"), "interchange", "bench_ora")
        for step, rev in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            with tempfile.TemporaryDirectory(dir=folder) as home:
                subprocess.run([folder / (rev + ".bin")], check=True, cwd=home,
                               stdout=subprocess.DEVNULL, timeout=240)
                data = json.loads(Path(home, "ora-report.json").read_text())
                assert data["full_equality"] and data["crc_rejected"]
                assert data["verified_channels"] == 8192 * 4352 * 4
                assert data["transparent_rgb"] > 0
                print("ora_paired", json.dumps(dict(data, seq=step, rev=rev)), flush=True)


if __name__ == "__main__":
    main()
