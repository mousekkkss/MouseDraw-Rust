"""Time the same confirmed prefixes on the compact and ordinary write paths."""
from pathlib import Path
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "81d1d7b8766e36c881786adb2a7323ca69730ed9"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        base = "f76186b9997469a709cfceb5be6113f24213c593" if "--intermediate" in sys.argv else BASE
        folder = Path(tmp)
        order = ["current"]
        if paired:
            old = folder / "prior"
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
            path = Path("crates/canvas/src/history/partition/tests/prefixes.rs")
            (old / path).write_bytes(path.read_bytes().replace(b"mod trains;\n", b""))
            module = old / "crates/canvas/src/history/partition.rs"
            text = module.read_text(encoding="utf-8")
            assert text.count("    mod materials;") == 1
            if "    mod prefixes;" not in text:
                module.write_text(text.replace("    mod materials;", "    mod materials;\n    mod prefixes;"),
                                  encoding="utf-8")
            prepare(old, folder / "prior.bin", "canvas")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "canvas")
        reference = {}
        for i, rev in enumerate(order):
            run = subprocess.run([folder / (rev + ".bin"), "live_prefix_cost", "--ignored",
                                  "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1200:])
            rows = [line.split("prefix_case ")[1] for line in run.stdout.splitlines()
                    if "prefix_case " in line]
            seen = set()
            for row in rows:
                bits, size, kind, digest, *_ = row.split()
                key = (bits, size, kind)
                assert key not in seen and reference.setdefault(key, digest) == digest
                seen.add(key)
                print("prefix_result", i, rev, row, flush=True)
            assert len(rows) == len(seen) == len(reference) == 40


if __name__ == "__main__":
    main("--compare" in sys.argv)
