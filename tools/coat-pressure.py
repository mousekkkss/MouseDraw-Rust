"""Build isolated baseline and current binaries, alternate the exact same workload."""
from pathlib import Path
import os
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "0f17af484838735f60e4922e20f33cb939e25f8c"
if "--interior" in sys.argv:
    BASE = "a685ae2a482e6fc041b95aaa027aa8aa1c875c88"
if "--singles" in sys.argv:
    BASE = "ba6e527a56894d32b204c2ea71f3987e40f4eb65"
    os.environ["MD_MEASURE_SINGLES"] = "1"
else:
    os.environ.pop("MD_MEASURE_SINGLES", None)


if "--rounds" in sys.argv:
    BASE = "061ed6520ca05e0fac20479516715801be2fc8f0"
    os.environ["MD_MEASURE_DRY_ROUNDS"] = "1"


if "--repeat" in sys.argv:
    BASE = "839f5ec132a2066bf78317eaf6ef80e9ad7e0ede"


if "--cells" in sys.argv:
    BASE = "1323819cf29eed4abc2887d1f14a7b5a8e0e0bb3"


if "--alpha-group" in sys.argv:
    BASE = "8876ab6daad7a942c25aea84383a131678bae64c"


def main(paired):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        old = folder / "prior"
        order = ["current"]
        if paired:
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            test = Path("crates/ink/src/tests/coverage/throughput.rs")
            (old / test).parent.mkdir(parents=True, exist_ok=True)
            (old / test).write_bytes(test.read_bytes())
            parent = old / test.parent.with_suffix(".rs")
            if "mod throughput;" not in parent.read_text(encoding="utf-8"):
                with parent.open("a", encoding="utf-8") as f:
                    f.write("\nmod throughput;\n")
            counter = Path("crates/ink/src/tests/measurement.rs")
            if "static COATED:" not in (old / counter).read_text(encoding="utf-8"):
                marker = "// Packet counters, also injected"
                fragment = counter.read_text(encoding="utf-8").split(marker)[1].split("\n}", 1)[0]
                with (old / counter).open("a", encoding="utf-8") as f:
                    f.write("\n" + marker + fragment + "\n}\n")
                packet = old / "crates/ink/src/raster/coated.rs"
                text = packet.read_text(encoding="utf-8")
                before = "line.apply(&runs, x, n,"
                assert text.count(before) == 1
                text = text.replace(before, "#[cfg(test)] crate::tests::measurement::COATED.with(|v| v.set(v.get() + n));\n                    " + before)
                packet.write_text(text, encoding="utf-8")
            prepare(old, folder / "prior.bin", "ink")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "ink")
        reference = {}
        for i, rev in enumerate(order):
            run = subprocess.run([folder / (rev + ".bin"), "bitmap_material_cost", "--ignored",
                                  "--nocapture", "--test-threads=1"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, text=True)
            if run.returncode or "test result: ok. 1 passed" not in run.stdout:
                raise RuntimeError(run.stdout[-1000:])
            cases = [s.split("coat_case ")[1] for s in run.stdout.splitlines() if "coat_case " in s]
            visits = [s.split("coat_visits ")[1] for s in run.stdout.splitlines() if "coat_visits " in s]
            assert len(visits) == len(cases) == 40
            for line in visits:
                print("coat_sampled", i, rev, line, flush=True)
            for case in cases:
                kind, size, high, marks, ns, key = case.split()
                assert reference.setdefault((kind, size, high), (marks, key)) == (marks, key)
                print("coat_result", i, rev, kind, size, high, marks, ns, flush=True)
            assert len(reference) == 40


if __name__ == "__main__":
    main("--compare" in sys.argv)
