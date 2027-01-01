"""Paired queued-contact tests with per-frame and final pixel oracles."""
import itertools
import json
import os
import subprocess

CASES = list(itertools.product((8, 16), (60, 120), (4, 48, 255)))


def run(group, grid, n):
    report = subprocess.run(
        ["cargo", "test", "--locked", "--release", "--lib", "-p", "mousedraw-studio",
         "--features", "diagnostics", f"queued_lift_latency_{group}_ab", "--",
         "--ignored", "--nocapture", "--test-threads=1"],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        env=dict(os.environ, CARGO_PROFILE_RELEASE_LTO="false"))
    if report.returncode or "test result: ok. 1 passed" not in report.stdout:
        raise RuntimeError(report.stdout[-4000:])
    arms = {}
    for line in report.stdout.splitlines():
        if "lift_latency_ab " not in line:
            continue
        row = json.loads(line.split("lift_latency_ab ", 1)[1])
        key = row["bits"], row["hz"], row["moves"]
        by_contact = arms.setdefault(key, {})
        assert row["n"] == n and row["joined"] not in by_contact and row["exact_pixels"]
        assert len(row["first_motion_and_lift_us"]) == n
        assert row["simulated_frame"] and row["held_second_packet"] and row["host_worker"]
        assert not row["physical_pen"] and not row["gpu"]
        assert row["stages"]["first_motion_on_prefix"] + row["stages"]["first_motion_on_final"] == n
        by_contact[row["joined"]] = row["stages"]["reference_sha256"]
        print("lift_latency_ab", json.dumps(row, separators=(",", ":")), flush=True)
    assert set(arms) == set(grid)
    for arm in arms.values():
        assert set(arm) == {False, True} and arm[False] == arm[True]


if __name__ == "__main__":
    run("grid", CASES, 2)
    run("repeat", [(16, 120, 48)], 100)
