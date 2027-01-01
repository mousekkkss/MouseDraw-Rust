"""Exercise OS budget signals independently of a tight virtual address cap."""
from contextlib import redirect_stdout
from hashlib import sha256
from io import StringIO
import argparse
import json
from pathlib import Path
import os
import subprocess
import tempfile

from layered import STREAKS, prepare, run


MEASUREMENT = Path("crates/studio/src/paint/tests/memory/complex.rs")


def prepare_signal(root, binary, prior=False):
    # Only this synthetic measurement is overlaid on the detached baseline.
    # Its existing paced driver and fixture must already match byte for byte.
    if prior:
        target = root / MEASUREMENT
        assert target.is_file() and target.resolve() == root.resolve() / MEASUREMENT
        target.write_bytes(MEASUREMENT.read_bytes())
    harness = sha256()
    for name in (MEASUREMENT, MEASUREMENT.with_suffix("") / "paced.rs",
                 MEASUREMENT.parent.with_suffix(".rs")):
        body = (root / name).read_bytes()
        assert body == name.read_bytes(), f"different measurement harness: {name}"
        harness.update(sha256(body).digest())
    print("signal_harness", binary.name, harness.hexdigest(),
          "overlay", str(MEASUREMENT) if prior else "none", flush=True)
    trace = os.environ.get("MD_TEST_SHALLOW_TRACE") == "1"
    prepare(root, binary, features="mousedraw-workset/diagnostics,heap-trace" if trace else None)
    return harness.digest()


def measure(binary, build, case, seq, seed, free, low):
    # Keep layered.run's full serial, history, frame and reopen checks.
    # Its return tuple contains only image digests, so also check the report.
    output = StringIO()
    try:
        with redirect_stdout(output):
            result = run(binary, build, case, seq, seed, False)
    finally:
        print(output.getvalue(), end="", flush=True)
    if not result:
        return None
    row, = [json.loads(line.removeprefix("a2_layer ")) for line in output.getvalue().splitlines()
            if line.startswith("a2_layer ")]
    assert row["history_verified"] and (row["total_mib"], row["limit_mib"]) == case[:2]
    assert len(row["samples"]) == 5 and len(row["switch_us"]) == 10
    report = row["history_signal"]
    assert (report["free_mib"], report["low"]) == (free, bool(low))
    delayed = (free, low) == (0, 1)
    assert report["delayed"] is delayed and report["direct_steps"] == 10 - int(delayed)
    retry = report["retry"]
    if delayed:
        assert 1 <= retry["undo"] <= 5 and retry["target"] == 5 - retry["undo"]
        assert retry["recovered_free_mib"] == min(2048, case[0] * 2 // 3)
        assert row["switch_us"][retry["undo"] - 1] == [True, retry["switch_us"], retry["drain_us"]]
    else:
        assert retry is None
    print("signal_history", build, seq, "delayed_retry" if delayed else "direct",
          json.dumps(report, separators=(",", ":")), flush=True)
    return result


def main(base=None, tier=None, trace=False, pattern="color4"):
    if pattern != "color4":
        assert tier is not None and base is None
    if trace:
        assert tier is not None and base is None
        os.environ["MD_TEST_SHALLOW_TRACE"] = "1"
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    os.environ.update(CARGO_PROFILE_RELEASE_LTO="thin", MD_TEST_SERIAL_TRUTH="1",
                      MD_TEST_PACED_PAINT="1", MD_TEST_RECOVERY_COUNTS="1",
                      MD_TEST_BURST="1", MD_TEST_SYNTHETIC_TRIM="0", MD_TEST_PRESSURE_SIGNALS="1",
                      MD_TEST_BRUSHES=STREAKS["shallow-" + pattern][1])
    # Substantial address headroom on every run. No anonymous reservation
    # should be refused. Change only the platform's reported budget.
    case = (8192, 8192, 4096, 48, 16, 4096, 0, 0)
    signals = [(191, 0), (192, 0), (0, 1), (256, 1), (2048, 0)]
    if tier is not None:
        # Stack the same reports on actual address limits. Use the same
        # five 4096 px contacts, save and full cold-history checks.
        print("signal_pattern", pattern, flush=True)
        case = (tier, CAPS[tier], *case[2:])
        signals[-1] = (min(2048, tier * 2 // 3), 0)
    order = ["current"] * 2
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        if base is not None:
            assert len(base) == 40 and all(c in "0123456789abcdef" for c in base)
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", root / "before", base], check=True)
            prior = prepare_signal(root / "before", root / "prior", prior=True)
            order = ["prior", "current", "current", "prior", "current", "prior"]
        current = prepare_signal(Path.cwd(), root / "current")
        if base is not None:
            assert prior == current
        seed = root / "seed"
        truth = None
        failures = []
        for seq, build in enumerate(order):
            for i, (free, low) in enumerate(signals):
                os.environ.update(MD_TEST_FREE=str(free), MD_TEST_OS_LOW=str(low))
                print("case_pair", "signal", i, build, seq, "free", free, "low", low, flush=True)
                result = measure(root / build, build, case, seq, seed, free, low)
                if not result:
                    failures.append([i, build, seq])
                    continue
                if truth is None:
                    truth = result
                assert truth == result, (i, build, seq)
        assert not failures, failures


CAPS = {512: 352, 1024: 460, 2048: 768, 3072: 1024, 4096: 1408}


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("base", nargs="?")
    parser.add_argument("--tier", type=int, choices=CAPS.keys())
    parser.add_argument("--pattern", choices=["color4", "cross4", "mul4"], default="color4")
    parser.add_argument("--trace", action="store_true")
    main(**vars(parser.parse_args()))
