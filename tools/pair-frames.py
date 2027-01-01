"""Compare synthetic public history snapshots, including the stored byte count."""
import argparse
from pathlib import Path
from statistics import median
import subprocess
import tempfile

from layered import prepare

BASE = "11e4fb07cbd9757316957b537c5dd0b2dca26f1a"
PROBE = Path("crates/workset/src/spool/tests/pair_frames.rs")
CASES = {"alpha", "fixed", "glaze", "hidden", "smooth", "rows", "tint", "rgba8", "rgb16", "noise"}
POLICIES = {"compact", "spare"}


def prior_binary(folder):
    old = folder / "prior"
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", old, BASE], check=True)
    try:
        (old / PROBE).write_bytes(PROBE.read_bytes())
        with (old / PROBE.parent.with_suffix(".rs")).open("a", encoding="utf-8") as out:
            out.write("\nmod pair_frames;\n")
        prepare(old, folder / "prior.bin", "workset")
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", old], check=True)


def samples(binary):
    run = subprocess.run([binary, "spool::tests::pair_frames::pair_frame_roundtrip", "--exact",
                          "--ignored", "--nocapture", "--test-threads=1"],
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if run.returncode or "test result: ok. 1 passed" not in run.stdout:
        raise RuntimeError(run.stdout[-1600:])
    seen = set()
    for line in run.stdout.splitlines():
        if "pair_frame " not in line:
            continue
        policy, case, size, charge, digest, *times = line.split("pair_frame ", 1)[1].split()
        key = policy, case
        assert key not in seen and len(times) == 4 and len(digest) == 64
        seen.add(key)
        yield key, (int(size), int(charge), digest), tuple(map(int, times))
    assert seen == {(p, c) for p in POLICIES for c in CASES}


def main(compare):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        order = ["current"]
        if compare:
            prior_binary(folder)
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), folder / "current.bin", "workset")
        values, timings = {}, {}
        for step, rev in enumerate(order):
            for key, data, times in samples(folder / (rev + ".bin")):
                assert values.setdefault((rev, key), data) == data, (rev, key, data)
                assert data[0] > 0 and data[1] > 0
                if compare:
                    base = values["prior", key]
                    assert data[0] <= base[0] and data[1:] == base[1:], (key, data, base)
                timings.setdefault((rev, key), []).append(times)
                print("pair_result", step, rev, *key, *data, *times, flush=True)
        print("pair_summary_fields policy case version disk_bytes restore_bytes write_us reuse_us live_us cold_us")
        for rev, key in sorted(timings):
            medians = [median(values) for values in zip(*timings[rev, key])]
            print("pair_summary", *key, rev, *values[rev, key][:2], *medians, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--compare", action="store_true")
    main(parser.parse_args().compare)
