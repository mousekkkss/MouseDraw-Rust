"""Apply the same Linux virtual budget with and without kernel memory pressure.

The serial reference is built outside the transient service. Only a synthetic
user process and its disk cache are accounted inside it, never the compiler.
No system-wide settings, swap changes, or pressure on unrelated processes.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

from layered import CASES, prepare, run


def limits(case):
    tier, address, *_ = case
    # Include the Python harness, the reader and file cache under memory.high.
    # Keep hard limits distinct from address limits and the app's free estimate.
    return min(address + 16, tier * 3 // 4), tier


def events(path, field):
    return {line.split()[0]: int(line.split()[1])
            for line in (path / field).read_text().splitlines()}


def pressure(path):
    return {line.split()[0]: int(line.rsplit("total=", 1)[1])
            for line in (path / "memory.pressure").read_text().splitlines()}


def actual(benchmark, case, trial, seed):
    prefix = next(s for s in Path("/proc/self/cgroup").read_text().splitlines()
                  if s.startswith("0::/"))
    scope = Path("/sys/fs/cgroup", prefix[4:])
    high, maximum = limits(case)
    assert int((scope / "memory.max").read_text()) == maximum << 20
    assert int((scope / "memory.high").read_text()) == high << 20
    assert int((scope / "memory.swap.max").read_text()) == 0
    assert (seed / "serial").is_file()
    initial = pressure(scope)
    before = events(scope, "memory.events")
    try:
        digest = exercise(benchmark, "kernel", case, trial, seed)
    finally:
        last = events(scope, "memory.events")
        stalls = pressure(scope)
        stats = events(scope, "memory.stat")
        rec = dict(trial=trial, high_mib=high, max_mib=maximum,
                   peak_kib=int((scope / "memory.peak").read_text()) >> 10,
                   current_kib=int((scope / "memory.current").read_text()) >> 10,
                   stall_us=stalls["some"] - initial["some"],
                   full_us=stalls["full"] - initial["full"],
                   scans=stats["pgscan"], reclaimed=stats["pgsteal"],
                   events={k: last[k] - before[k] for k in ("high", "max", "oom", "oom_kill")})
        print("kernel_budget", json.dumps(rec, separators=(",", ":")), flush=True)
    assert last["oom"] == before["oom"] and last["oom_kill"] == before["oom_kill"]
    assert list(digest) == json.loads((seed / "expected").read_text())


def exercise(benchmark, build, case, trial, seed):
    os.environ.update(MD_TEST_SERIAL_TRUTH="1", MD_TEST_PACED_PAINT="1",
                      MD_TEST_RECOVERY_COUNTS="1", MD_TEST_BURST="1", MD_TEST_FREE=str(case[1]))
    print("kernel_arm", case[0], case[1], case[2], case[3], case[5], build, trial, flush=True)
    result = run(benchmark, build, case, trial, seed, False)
    assert result is not None
    return result


def scenarios(tier):
    key = "shallow" + str(tier)
    cases = CASES[key][:]
    if tier == 512:
        cases.extend([CASES["shallow-budget"][0], CASES["shallow-rgb4"][0]])
    if tier == 1024:
        cases.append((1024, 460, 4096, 48, 16, 4096, 0, 0))
    return cases


def main():
    tier = int(sys.argv[1])
    assert tier in (512, 1024, 2048, 3072, 4096) and os.geteuid() != 0 and __debug__
    cases = scenarios(tier)
    child = len(sys.argv) == 6
    mode = sys.argv[-1] if child else os.environ.get("MD_KERNEL_CAPTURE", "normal")
    assert mode in ("normal", "trace")
    trace = mode == "trace"
    if trace:
        os.environ["MD_TEST_SHALLOW_TRACE"] = "1"
    if child:
        # systemd has dropped privileges before launching this interpreter.
        index, trial = map(int, sys.argv[2:4])
        root = Path(sys.argv[4])
        return actual(root / "bench", cases[index], trial, root / f"seed-{index}")
    assert len(sys.argv) == 2 and os.environ.get("GITHUB_ACTIONS") == "true"
    assert Path("/sys/fs/cgroup/cgroup.controllers").is_file()
    os.environ["CARGO_PROFILE_RELEASE_LTO"] = "thin"
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        features = "mousedraw-workset/diagnostics,heap-trace" if trace else None
        prepare(Path.cwd(), root / "bench", features=features)
        selected = os.environ.get("SCENARIO", "all") or "all"
        if selected != "all":
            assert 1 <= int(selected) <= len(cases)
        order = 3 if selected == "all" else int(os.environ.get("MD_TIGHT_TRIALS", 6))
        assert order in (3, 6, 18, 30)
        for index, case in enumerate(cases):
            if selected != "all" and int(selected) != index + 1:
                continue
            high, maximum = limits(case)
            seed = root / f"seed-{index}"
            for trial in range(order):
                # Alternate order after creating the common serial oracle.
                arms = ["control", "kernel"] if trial % 2 == 0 else ["kernel", "control"]
                for arm in arms:
                    if arm == "control":
                        digest = exercise(root / "bench", arm, case, trial, seed)
                        if trial == 0:
                            (seed / "expected").write_text(json.dumps(digest))
                        assert list(digest) == json.loads((seed / "expected").read_text())
                    else:
                        subprocess.run([
                            "sudo", "-n", "systemd-run", "--quiet", "--wait", "--pipe", "--collect",
                            f"--uid={os.getuid()}", f"--gid={os.getgid()}",
                            "--property=NoNewPrivileges=yes", "--property=RuntimeMaxSec=360",
                            "--property=MemoryAccounting=yes", "--property=MemorySwapMax=0",
                            f"--property=MemoryHigh={high}M", f"--property=MemoryMax={maximum}M",
                            "--working-directory=" + str(Path.cwd()), sys.executable, "-B",
                            str(Path(__file__).resolve()), str(tier), str(index), str(trial), str(root), mode
                        ], check=True, timeout=410)


if __name__ == "__main__":
    main()
