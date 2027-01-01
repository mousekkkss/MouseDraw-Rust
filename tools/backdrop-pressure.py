"""Measure compressed sources, two clipped layers and a full-precision mask."""
from pathlib import Path
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "1b271879e33feb6cbbf807233cab0040c9f38b2f"
if "--retained" in sys.argv:
    BASE = "fe3e976344aed1f4929e95d45bdcd1a88efb9f70"

with tempfile.TemporaryDirectory() as tmp:
    path = Path(tmp)
    order = ["current"]
    if "--compare" in sys.argv:
        old = path / "base"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        try:
            test = Path("crates/preview/src/dabs/surface/backdrop/tests/compact.rs")
            (old / test).parent.mkdir(exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            module = old / test.parent.with_suffix(".rs")
            if "mod compact;" not in module.read_text(encoding="utf-8"):
                with module.open("a", encoding="utf-8") as f:
                    f.write("\nmod compact;\n")
            prepare(old, path / "prior", "preview")
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", old], check=True)
        order = ["prior", "current", "current", "prior", "current", "prior"]
    prepare(Path.cwd(), path / "current", "preview")
    reference = {}
    for i, rev in enumerate(order):
        run = subprocess.run([path / rev, "read_cold_preview_pages", "--ignored",
                              "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                             stderr=subprocess.STDOUT, text=True)
        if run.returncode or "test result: ok. 1 passed" not in run.stdout:
            raise RuntimeError(run.stdout[-1200:])
        rows = [line.split("crop_report ")[1] for line in run.stdout.splitlines()
                if "crop_report " in line]
        assert len(rows) == 6
        for row in rows:
            step, n, before, after, first_ns, warm_ns, digest = row.split()
            assert reference.setdefault(step, (n, before, digest)) == (n, before, digest)
            print("crop_result", i, rev, row, flush=True)
        assert len(reference) == 6
