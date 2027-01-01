"""Time generated layer edits with an identical fixture in both binaries."""
from pathlib import Path
import subprocess
import tempfile
import shutil

from layered import prepare

BASE = "0c2e87fa56c1d02efa959ae254b2c130d529c6e2"
TEST = "history::layer_edits::layer_index_cost"


def main():
    with tempfile.TemporaryDirectory() as root:
        root = Path(root)
        old = root / "old"
        subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
        try:
            src = Path("crates/canvas/src/history")
            shutil.copyfile(src / "layer_edits.rs", old / src / "layer_edits.rs")
            with (old / src.with_suffix(".rs")).open("a") as f:
                f.write("\n#[cfg(test)]\nmod layer_edits;\n")
            prepare(old, root / "prior", "canvas")
            prepare(Path.cwd(), root / "current", "canvas")
            checks = {}
            for seq, rev in enumerate(("prior", "current", "current", "prior", "current", "prior")):
                p = subprocess.run([root / rev, TEST, "--exact", "--ignored", "--nocapture",
                                    "--test-threads=1"], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
                if p.returncode or "test result: ok. 1 passed" not in p.stdout:
                    raise RuntimeError(p.stdout[-2000:])
                seen = set()
                for line in p.stdout.splitlines():
                    if "layer_index n=" not in line:
                        continue
                    row = line.split("layer_index ", 1)[1]
                    metrics = dict(pair.split("=") for pair in row.split())
                    key = int(metrics["n"]), metrics["mode"]
                    assert key not in seen and int(metrics["rounds"]) == 96
                    seen.add(key)
                    proof = metrics["digest"], metrics["bytes"]
                    assert checks.setdefault(key, proof) == proof
                    print("layer_index_ab", rev, seq, row, flush=True)
                assert seen == {(n, m) for n in (24, 48, 128, 256, 512)
                                for m in ("opacity", "move", "reverse")}
        finally:
            subprocess.run(["git", "worktree", "remove", "--force", old], check=True)


if __name__ == "__main__":
    main()
