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
        enabled, joined = row["enabled"], row["joined"]
        assert type(enabled) is bool and type(joined) is bool
        assert row["arm"] == ("policy" if enabled else "control")
        assert row["n"] == n and enabled not in by_contact and row["exact_pixels"]
        assert joined == (enabled and row["moves"] == 4)
        packets = (2 if joined else 3) * n
        assert row["order"] == "ABBA" and row["worker_batches"] == packets
        assert all(row["batch_histogram_us"][k]["n"] == packets for k in ("queue", "compute", "delivery"))
        assert row["batch_histogram_us"]["seal"]["n"] == n
        assert all(row["point_histogram_us"][k]["n"] == n * (row["moves"] + 1)
                   for k in ("dispatch", "start", "worker", "adoption"))
        assert len(row["first_motion_and_lift_us"]) == n
        assert row["simulated_frame"] and row["held_second_packet"] and row["host_worker"]
        assert not row["physical_pen"] and not row["gpu"]
        stages = row["stages"]
        assert stages["order"] == ["blank", "down", "first_four", "final"]
        assert stages["first_motion_on_prefix"] + stages["first_motion_on_final"] == n
        assert stages["frames"][3] == n and stages["frames"][2] >= stages["first_motion_on_prefix"]
        if joined:
            assert stages["frames"][2] == 0
        hashes = stages["reference_sha256"]
        assert len(hashes) == 4 and hashes[1] != hashes[2] and hashes[1] != hashes[3]
        by_contact[enabled] = hashes
        print("lift_latency_ab", json.dumps(row, separators=(",", ":")), flush=True)
    assert set(arms) == set(grid)
    for arm in arms.values():
        assert set(arm) == {False, True} and arm[False] == arm[True]


if __name__ == "__main__":
    run("grid", CASES, 2)
    run("repeat", [(16, 120, 48)], 100)
