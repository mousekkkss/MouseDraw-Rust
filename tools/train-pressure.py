"""One independent double-tip contact per process, including four snapshots."""
from itertools import product
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from layered import prepare

BASE = "1a553d351aeba95972a50b0b4f2546deb8fceea1"


RECOVER = "--recovery" in sys.argv
ROW_FINAL = "--seal" in sys.argv
LIFT = "--lift" in sys.argv
STRIP = "--strip" in sys.argv
if STRIP:
    BASE = "e5834aa5c53108763612ca029376d1173127e82a"


if LIFT:
    BASE = "c48c8ff0573aae4a4ee22af3b72d9b25f3c02af3"


if ROW_FINAL:
    BASE = "e63b660be60014bde5b09390ab8e510391663060"
    os.environ["MD_TRAIN_FINAL"] = "1"


if "--transient" in sys.argv:
    assert ROW_FINAL and not RECOVER
    BASE = "60fba0ca6a7d255e7f258dd91f785edcd66fc49b"


if "--planes" in sys.argv:
    assert ROW_FINAL and not RECOVER
    BASE = "c6e98fae9fb445e8484ec86a1fb1814dc95b1bb4"


if "--bands16" in sys.argv:
    assert ROW_FINAL and not RECOVER
    BASE = "86a50d429c7d63bbd8be23bfce9c6746077734c1"


if RECOVER:
    BASE = "89329104fbc6adb680e5812f3107462d16121b49"
    os.environ["MD_TRAIN_FINAL"] = "1"
    os.environ["MD_TRAIN_RECOVER"] = "1"


LOW_PEAK = "--compact" in sys.argv
if LOW_PEAK:
    assert ROW_FINAL and not RECOVER
    BASE = "49496cbe47f02a211791ba1a0632dfa2edb333a2"
    os.environ["MD_TRAIN_COMPACT"] = "1"


LIVE = "--live-weight" in sys.argv
if LIVE:
    assert LOW_PEAK
    BASE = "ddd95f5827b4baa99a954bd63724a95789b9efb2"

if "--direct-weight" in sys.argv:
    assert LIVE
    BASE = "cd36914650d0f5b524004790f7379dedfe990172"


OPENING = "--rgb-opening" in sys.argv
if OPENING:
    assert LOW_PEAK and not LIVE
    BASE = "0c2e87fa56c1d02efa959ae254b2c130d529c6e2"


if "--peak-sharing" in sys.argv:
    assert OPENING
    BASE = "7325c367784e8b9c774d63c25a48f94e2429087f"


if "--exact-over" in sys.argv:
    assert LOW_PEAK
    BASE = "0691661c3269e7704861c42d847fd03f10f35f8e"


DIRECT = "--color-pages" in sys.argv
EDGE_SEAL = "--edge-seal" in sys.argv
FIRST = "--first-display" in sys.argv or DIRECT or EDGE_SEAL
MOTION = "--motion" in sys.argv or FIRST
if MOTION:
    assert OPENING and "--compare" in sys.argv
    BASE = "7325c367784e8b9c774d63c25a48f94e2429087f"


if FIRST:
    BASE = "782df9582d91d655535db21f7f522e54084ffb09"
    os.environ["MD_OPENING_READ"] = "1"
    if DIRECT or EDGE_SEAL:
        assert not (DIRECT and EDGE_SEAL)
        BASE = "7e368cf7fd5775f8a155257b923ff3a42e281c8d" if DIRECT else "2153ab0457bc7101451dcf550e75a812c4fbc1f7"


if "--large-opening" in sys.argv:
    assert DIRECT and FIRST
    BASE = "74cf3f0fbe51347055f510a381e568f564a9cb67"


ADJACENT = "--adjacent-rgb" in sys.argv
if ADJACENT:
    assert OPENING and not EDGE_SEAL and not DIRECT and "--compare" in sys.argv
    BASE = "8fe96dc96f8107686b47ac9bf327c354e7e984f5"
    if "--group-classic" in sys.argv:
        BASE = "1935f23f6c9b5a84956e870b7de9ba216fbd1107"
    if "--crossing-cells" in sys.argv:
        BASE = "03a7e42d13a4540a63fd696011419d06e8945f23"
    if "--fine-gain" in sys.argv:
        BASE = "78a6c136027e52c2789bd1e83c1857db6675a510"
    if "--anchor-phase" in sys.argv:
        BASE = "6d9c2ddd2d2293ccdb19e5f21fe2bd4c9966e5c9"
    if "--wide-budget" in sys.argv:
        assert FIRST
        BASE = "55e29874d00255e88940ba8190f2d618a8ee5c76"
        os.environ["MD_TEST_WIDE_BUDGET"] = "1"
    if "--row-read" in sys.argv:
        assert "--wide-budget" in sys.argv
        BASE = "b736e8837d43d6b4096520154eea625666d18726"
        os.environ["MD_TEST_ROW_READ"] = "1"
    if "--opening-window" in sys.argv:
        assert "--row-read" in sys.argv
        BASE = "0f4eed60e52dad9a0a6a419952374506f2111c6b"
        os.environ["MD_TEST_OPENING_WINDOW"] = "1"
    if "--fixed-peak" in sys.argv:
        BASE = "febddf0f525f7266b9263d6400a1fe582cd37c8e"
    if "--quad-paint" in sys.argv:
        BASE = "04f15dee3332b32c46ce5130d7fd2de3c091bdd5"


def run(binary, rev, seq, params, reference):
    with tempfile.TemporaryFile() as fp:
        with subprocess.Popen([binary, "frames::live_footprint" if MOTION else "trains::independent_footprint", "--ignored", "--nocapture",
                               "--test-threads=1"], stdout=fp, stderr=subprocess.STDOUT,
                              env=dict(os.environ, MD_TWO_TIPS=params, MALLOC_ARENA_MAX="2")) as job:
            _, status, usage = os.wait4(job.pid, 0)
            job.returncode = os.waitstatus_to_exitcode(status)
        fp.seek(0)
        output = fp.read().decode()
    if job.returncode or "test result: ok. 1 passed" not in output:
        raise RuntimeError(params + " " + output[-1200:])
    row = output.split("double_train ", 1)[1].splitlines()[0]
    digest = row.split()[0]
    assert reference.setdefault(params, digest) == digest
    print("train_pressure", rev, seq, params, row, usage.ru_maxrss, flush=True)
    if MOTION:
        reads = [line.split("projection ", 1)[1] for line in output.splitlines() if "projection " in line]
        assert len(reads) == (0 if params.endswith(" tap") else 4)
        if FIRST:
            timings = [line.split("opening_read ", 1)[1] for line in output.splitlines() if "opening_read " in line]
            motion = "--row-read" in sys.argv and not params.endswith(" tap")
            assert len(timings) == (6 if motion else 2)
            for line in timings:
                print("delayed_read", rev, seq, params, line)
        for line in reads:
            print("projection_pressure", rev, seq, params, line)


def main():
    with tempfile.TemporaryDirectory() as temp:
        folder = Path(temp)
        order = ["current"]
        if "--compare" in sys.argv:
            old = folder / "old"
            subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
            parent = Path("crates/canvas/src/history/partition/tests/prefixes.rs")
            for path in [parent, parent.with_suffix("") / "trains.rs"]:
                (old / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(path, old / path)
            # Older raster workers have no optional recovery hint. Keep
            # the exact same sample stream, image checks and pen-up times.
            probe = old / parent.with_suffix("") / "trains.rs"
            marker = '    if std::env::var_os("MD_TRAIN_RECOVER").is_some() { ed.recover_on_release(); }'
            data = probe.read_text()
            if MOTION:
                test = parent.with_suffix("") / "trains" / "frames.rs"
                (old / test).parent.mkdir(parents=True, exist_ok=True)
                driver = test.read_text()
                window = "    if window { ed.enable_opening_window(); }"
                if window in driver and "enable_opening_window" not in (old / "crates/canvas/src/history/partition.rs").read_text():
                    driver = driver.replace(window, "    let _ = window;")
                flag = "    if opening { ed.enable_opening_replay(); }"
                assert driver.count(flag) == 1
                (old / test).write_text(driver if DIRECT or EDGE_SEAL or ADJACENT else driver.replace(flag, ""))
                # Keep rounding separate from the A16 ownership experiment.
                for rel in ("color.rs", "color/measure.rs"):
                    ink = Path("crates/ink/src") / rel
                    shutil.copyfile(ink, old / ink)
            else:
                data = data.replace("mod frames;", "")
            assert data.count(marker) == 1
            compact = '    if std::env::var_os("MD_TRAIN_COMPACT").is_some() { ed.pack_large_on_release(); }'
            assert data.count(compact) == 1
            if not LOW_PEAK:
                data = data.replace(compact, "")
            probe.write_text(data.replace(marker, ""))
            prepare(old, folder / "prior", "canvas")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        candidate = Path.cwd()
        if EDGE_SEAL:
            # Do not mix the later allocation policy with this storage
            # comparison. Both revisions already contain this driver.
            candidate = folder / "sealed"
            revision = "b3b2c3e1f9ad849cb1c47c4b55004d25b939d53b"
            subprocess.run(["git", "merge-base", "--is-ancestor", revision, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", candidate, revision], check=True)
        prepare(candidate, folder / "current", "canvas")
        reference = {}
        types = (["strip", "strip_dual", "strip_wet", "strip_axes"] if STRIP else
                 ["round", "grain", "paper", "rgb"])
        sizes = [256, 512, 1024, 2048, 4096]
        if LIFT:
            sizes = [256, 1024, 4096]
            types = [f"{kind}_lift{n}" for kind in (*types, "blend") for n in range(4)]
        if ROW_FINAL:
            sizes = [1024, 2048, 4096]
            types = [f"{kind}_lift{n}" for kind in (*types, "blend") for n in (0, 2)]
        if RECOVER:
            sizes = [512, 1024, 2048, 4096]
            types = [f"{kind}_lift{n}" for kind in ("blend", "rgb", "paper") for n in (0, 2)]
        if LIVE:
            types = [f"blend_lift{n}" for n in (0, 1, 2, 3)]
        if OPENING:
            types = [f"rgb_lift{n}" for n in (0, 1, 2, 3)]
        if MOTION:
            types = ["plain", "fixed", "rise", "return"]
        if FIRST:
            sizes = [1024, 2048, 4096] if DIRECT or EDGE_SEAL or ADJACENT else [2048, 4096]
            types = ["tap", "gap", "plain", "fixed", "rise", "return"]
        depths = [8, 16]
        if "--wide-budget" in sys.argv:
            depths, sizes, types = [16], [4096], ["tap", "fixed", "return"]
        for seq, rev in enumerate(order):
            for bits, size, kind in product(depths, sizes, types):
                run(folder / rev, rev, seq, f"{bits} {size} {kind}", reference)
            assert len(reference) == len(types) * len(sizes) * len(depths)


if __name__ == "__main__":
    main()
