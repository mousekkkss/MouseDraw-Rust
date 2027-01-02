"""Alternate the same complete project on one hosted CPU and memory cap."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from code_footprint import measure
from layered import CASES, STREAKS, prepare, run


def main(experiment):
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    # Production link profile on both sides, including the whole application.
    os.environ["CARGO_PROFILE_RELEASE_LTO"] = "thin"
    compare = None
    series = ()
    if experiment in ("streak", "streak-cross"):
        base = "85a745a678689ecf132c161d531a108af6965f85"
        series = (("shallow-mul4", "shallow-color4", "shallow-cross4")
                  if experiment == "streak" else ("shallow-cross8", "shallow-cross16"))
        cases = [CASES[name][0] for name in series]
    elif experiment in ("trim", "trim-trace"):
        # Pin both sides: change only the real queue load passed during a
        # recent trim. Same binaries, input order and OS signal on every
        # later rerun, irrespective of subsequent brush changes.
        base = "0f4eed60e52dad9a0a6a419952374506f2111c6b"
        compare = "c543c40583cc88aa75dafa9e441f541a2360fca7"
        series = (None, "shallow-cross8", "shallow-color4")
        cases = [CASES["shallow-huge"][0], CASES["shallow-cross8"][0], CASES["shallow-color4"][0]]
    elif experiment == "large-plane":
        base = "b3a697d76a622fca424acdb77c61bfc1ff63a459"
        series = ("shallow-cross16", None, "shallow-cross16")
        cases = [CASES["shallow-cross16"][0], CASES["shallow-giant"][0],
                 (1024, 640, 16384, 256, 16, 4096, 0, 0)]
    elif experiment == "implicit":
        base = "1de92b3e4a5b50b6efdb10701a18a1fdb8e273fd"
        cases = [CASES["shallow512"][2], CASES["shallow-budget"][0], CASES["shallow-dense"][0],
                 (4096, 1536, 4096, 48, 16, 2048, 0, 0)]
    elif experiment in ("held-small", "held-small-trace", "held-room", "held-room-trace"):
        base = "cfccd8e74865376ffab172f55432d00c6fe5cf05"
        compare = "69bcacd5587fd17e352d72fb82a60cdb0d3af472"
        if experiment.startswith("held-room"):
            base = "5fbabf0cf008ead884aa213930d78708152f0cca"
            compare = "d68cb69cc874a028bd78bfc37593e9bd4e266ce4"
        cases = [CASES["shallow512"][0], CASES["shallow512"][1], CASES["shallow-budget"][0],
                 (512, 224, 4096, 48, 16, 1280, 0, 0),
                 (4096, 1536, 8192, 128, 16, 1024, 0, 0)]
    elif experiment in ("held-standard",):
        base = "9c8c13ea6f65131e7118d7235bdf88d30cc27327"
        compare = "fa405120bc922f1610855c78421f7c4a8d919a97"
        cases = [CASES["shallow1024"][1],
                 (512, 352, 4096, 48, 8, 4096, 0, 0),
                 (4096, 1536, 8192, 128, 8, 4096, 0, 0)]
    elif experiment in ("held-prime", "held-prime-trace",):
        base = "0899b9b77dfc234cdb91723d5119effebdeccefb"
        compare = "8d525ac7fc0e8914ebf6174419066e6b95662f1f"
        cases = [CASES["shallow512"][1],
                 CASES["shallow512"][0],
                 CASES["shallow-budget"][0]]
    elif experiment in ("held-mono-bank", "held-mono-bank-trace",):
        base = "0393ae64cf4c5a8be9f7abe0902bca2ccb5cfb40"
        compare = "c19adbd83901eb3fb200118e4d4ae55f3654131f"
        cases = [CASES["shallow512"][0],
                 CASES["shallow512"][1],
                 (512, 224, 4096, 48, 16, 1280, 0, 0),
                 (4096, 1536, 4096, 48, 16, 1024, 0, 0)]
    elif experiment in ("held-std-first",):
        base = "f35a87640d9b6009b4a68217b4859084a5535556"
        compare = "29038536804ea041e23e95c5d20dc2fabc342372"
        cases = [CASES["shallow1024"][1],
                 (512, 352, 4096, 48, 8, 4096, 0, 0),
                 (4096, 1536, 8192, 128, 8, 4096, 0, 0)]
    elif experiment in ("held-mono-exact", "held-mono-exact-trace",):
        base = "7b51ac325d3078fe7ed819fc94d90323a0fb6d39"
        # Same budgets, motion and sample order as the pre-fix pressure run.
        compare = "12f7f1d3057209e20f0dbdc7cc749907090e85ff"
        cases = [CASES["shallow512"][1],
                 CASES["shallow512"][0],
                 (512, 224, 4096, 48, 16, 1280, 0, 0),
                 (4096, 1536, 4096, 48, 16, 1024, 0, 0)]
    elif experiment in ("held-first-slot", "held-first-slot-trace",):
        base = "a02cd4004b1be6b70d58b6c7984f3025d7dac429"
        compare = "d9948a50499632c7d6855a42b1b4398e3890ccfa"
        cases = [CASES["shallow512"][1],
                 CASES["shallow512"][0],
                 CASES["shallow-budget"][0],
                 (4096, 1536, 8192, 128, 16, 1024, 0, 0)]
    elif experiment in ("held-growth", "held-growth-trace"):
        base = "04592e4f2efc3cc07f5256ed39e0026ecafcbd8f"
        compare = "a1358f6a5fec9198d645c0c75481b57b3845968f"
        cases = [CASES["shallow512"][0], CASES["shallow512"][1],
                 (512, 224, 4096, 48, 16, 1280, 0, 0),
                 (4096, 1536, 8192, 128, 16, 1024, 0, 0)]
    elif experiment in ("held-middle", "held-middle-trace"):
        base = "cf058e23b9f5ae58d1e9472dd7660182a2a6a5a9"
        compare = "477a57da35bcf14b8abfbb4e00e154ac32b78e77"
        cases = [CASES["shallow-budget"][0], CASES["shallow512"][2],
                 CASES["shallow-dense"][0], (4096, 1536, 8192, 128, 16, 2048, 0, 0),
                 (512, 352, 4096, 48, 16, 3072, 0, 0)]
    elif experiment == "medium":
        base = "7350b48c73864ba9a172502340b390fa80ac6cde"
        cases = [CASES["shallow512"][2], CASES["shallow-budget"][0], CASES["shallow-dense"][0],
                 CASES["shallow512"][0], CASES["shallow512"][1],
                 (4096, 1536, 4096, 48, 16, 2048, 0, 0)]
    elif experiment == "series":
        base = "d2be22497fa182caf82f8357fa1544c8b09bad22"
        series = ("shallow-color4", "shallow-cross4", "shallow-cross8", "shallow-color4")
        cases = [CASES[name][0] for name in series[:-1]]
        cases.append((4096, 1536, 4096, 48, 16, 4096, 0, 0))
    elif experiment in ("ownership", "consecutive"):
        base = ("d6fa0e46a289d60eda4b4a9106b41d72f88655ae" if experiment == "ownership"
                else "51b54ab46f7be214b930bc3a5c7b59f7cbd59657")
        # Same alternating color/Multiply sequence on a larger plane.
        # The last case keeps the ordinary two owners as a control.
        series = ("shallow-mul4", "shallow-cross4", "shallow-cross4", "shallow-cross4")
        cases = [CASES["shallow-mul4"][0], CASES["shallow-cross4"][0],
                 CASES["shallow-cross8"][0], (4096, 1536, 4096, 48, 16, 4096, 0, 0)]
    elif experiment == "retain":
        base = "76fb85e6fa68743c3c34027a7394a93783efd7b3"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0],
                 (4096, 1536, 8192, 128, 16, 4096, 0, 0)]
    elif experiment == "segments":
        base = "ab5d2dcb31346e45b9e9ef42835603e13dc60116"
        cases = [CASES["shallow-huge"][0], CASES["shallow-rgb4"][0], CASES["shallow512"][1]]
    elif experiment == "late":
        base = "2b6eaf8e36ff1c6fe5f76861907518808a0dfdb8"
        cases = [CASES["shallow512"][1], CASES["shallow512"][0], CASES["stack1024"][0]]
    elif experiment == "headers":
        base = "954ade58d3115f4bb1255dfa00c7617e3fc3d3b0"
        cases = [CASES["shallow512"][2], CASES["shallow512"][1], CASES["shallow-rgb4"][0]]
    elif experiment == "handoff":
        base = "c847084c2da228be41af106176d9301315cbf915"
        cases = [CASES["shallow512"][1], CASES["shallow512"][2], CASES["shallow-huge"][0]]
    elif experiment == "prefix":
        base = "65221636a7ff4ca9262023b8fc9eb30f0add9c4b"
        cases = [CASES["shallow512"][2], CASES["shallow-budget"][0], CASES["shallow-dense"][0]]
    elif experiment == "interior":
        base = "d413b52c9f9d913957e93001efa2b2a513850d8a"
        cases = [CASES["shallow512"][2], CASES["shallow-budget"][0], CASES["shallow-dense"][0]]
    elif experiment == "adaptive":
        base = "204895618d9335c1fdef4bcaa9dd3871c10cc03c"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0], CASES["shallow-dense"][0]]
    elif experiment == "tint":
        base = "41739b5f39dec68870c04236a03a2c3e485b1e73"
        cases = [*CASES["shallow512"], CASES["shallow-budget"][0]]
    elif experiment == "weight":
        base = "23062cb86cce0066821b6575b386d987dbf6fd18"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0], CASES["shallow-giant"][0]]
    elif experiment == "directory":
        base = "3e91d6eab736991cef14abcdcc091540c5020225"
        cases = [*CASES["shallow512"][:2], CASES["shallow-rgb4"][0],
                 CASES["shallow-huge"][0]]
    elif experiment == "return":
        base = "695f153d76d9103f62ed26a85e626b3ff391c7bb"
        compare = "de8436336a9c2cad9ddc29d69f07533c0522668e"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0], CASES["shallow512"][2]]
    elif experiment == "first":
        base = "976703f91a0f615ae23f0e9b5746981dc0ce7a23"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0],
                 (4096, 1536, 8192, 128, 16, 4096, 0, 0)]
    elif experiment == "lease":
        base = "263f1f029523a73f9d00897257ef2e7066a3ad9a"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0],
                 CASES["shallow-giant"][0]]
    elif experiment == "motion":
        base = "0c68917643875ddde4255d6c81a8a2e96fa250c7"
        cases = [CASES["shallow512"][2], CASES["shallow-budget"][0],
                 (4096, 1536, 8192, 128, 16, 2048, 0, 0)]
    elif experiment == "restore":
        base = "ff68514375d3860b6e96b0e79b476ddfa6677345"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-huge"][0],
                 CASES["shallow-giant"][0]]
    elif experiment == "index":
        base = "b0af16bc72986956c724529b33c3229a9aff8ae7"
        cases = [CASES["shallow-rgb4"][0], CASES["shallow-smaller"][0],
                 CASES["shallow512"][1]]
    else:
        raise ValueError("unknown comparison")
    failures = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        prior = root / "baseline"
        subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
        subprocess.run(["git", "worktree", "add", "--detach", prior, base], check=True)
        current = Path.cwd()
        if compare:
            current = root / "comparison"
            subprocess.run(["git", "merge-base", "--is-ancestor", compare, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", current, compare], check=True)
        tracing = experiment in ("trim-trace", "held-middle-trace", "held-small-trace", "held-room-trace", "held-growth-trace", "held-prime-trace", "held-mono-bank-trace", "held-mono-exact-trace", "held-first-slot-trace")
        if tracing:
            os.environ["MD_TEST_SHALLOW_TRACE"] = "1"
        for name, source in (("prior", prior), ("current", current)):
            prepare(source, root / name, features="mousedraw-workset/diagnostics,heap-trace" if tracing else None)
            measure(root / name)
        os.environ.update(MD_TEST_SERIAL_TRUTH="1", MD_TEST_RECOVERY_COUNTS="1",
                          MD_TEST_BURST="1", MD_TEST_PACED_PAINT="1")
        for i, case in enumerate(cases):
            seed = root / f"seed-{i}"
            if series:
                if series[i] is None:
                    os.environ.pop("MD_TEST_BRUSHES", None)
                else:
                    os.environ["MD_TEST_BRUSHES"] = STREAKS[series[i]][1]
            os.environ["MD_TEST_FREE"] = str(case[1])
            first = None
            order = ("prior", "current", "current", "prior", "current", "prior", "prior", "current")
            if experiment.startswith(("held-middle", "held-small", "held-room", "held-growth")) and i == 0:
                order = order * 4 + order[:4]
            elif experiment.startswith("held-first-slot") and i == 0:
                order = order * 2
            elif experiment.startswith("held-mono-exact") and i == 0:
                order = order * 2
            elif experiment.startswith("held-std-first") and i == 0:
                order = order * 2
            elif experiment.startswith("held-mono-bank") and i == 0:
                order = order * 2
            elif experiment.startswith("held-prime") and i == 0:
                order = order * 2
            elif experiment.startswith("held-standard") and i == 0:
                order = order * 2
            for seq, name in enumerate(order):
                print("case_pair", experiment, i, name, seq, flush=True)
                digest = run(root / name, name, case, seq, seed, False)
                if not digest:
                    failures.append((i, name, seq))
                elif first is None:
                    first = digest
                else:
                    assert first == digest, (case, name, seq)
        assert not failures, failures


if __name__ == "__main__":
    main(sys.argv[1])
