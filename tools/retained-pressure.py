"""Compare an identical stroke with a retained display in isolated Linux children."""
import json
import os
import re
import subprocess


def build():
    command = ["cargo", "test", "--release", "--locked", "--no-run", "--lib", "-p",
               "mousedraw-canvas", "--message-format=json-render-diagnostics"]
    result = subprocess.run(command, text=True, check=True, stdout=subprocess.PIPE)
    events = [json.loads(line) for line in result.stdout.splitlines()]
    path, = [e["executable"] for e in events if e.get("executable") and e["profile"]["test"]]
    return path


def trial(binary, gap, control):
    env = dict(os.environ, MD_HOLD_RUN="512", MD_HOLD_COW=str(control),
               MD_HOLD_KIB=str(gap), MALLOC_ARENA_MAX="1")
    command = ["prlimit", "--as=536870912", "--core=0", "--", binary,
               "retained_multiply_process", "--ignored", "--test-threads=1", "--nocapture"]
    proc = subprocess.run(command, text=True, env=env, timeout=120, stdout=subprocess.PIPE)
    line = re.search(r"retained gap_kib=.*", proc.stdout)
    if proc.returncode or not line or "1 passed" not in proc.stdout:
        print(proc.stdout, flush=True)
        raise RuntimeError((gap, control, proc.returncode))
    print(line.group(), flush=True)
    return {k: int(v) for k, v in re.findall(r"(\w+)=(\d+)", line.group())}


def main():
    binary = build()
    # Normal headroom, constrained first impression with room for the probe,
    # then two ceilings too tight for a second 8 MiB weight plane.
    hits = 0
    for gap in (0, 4096, 1920, 1536):
        for pair in range(3):
            data = {}
            for cow in ((1, 0) if pair % 2 == 0 else (0, 1)):
                row = trial(binary, gap, cow)
                data[cow] = row["committed"]
                if not cow and row["committed"] and row["moved"]:
                    hits += 1
                if not gap:
                    assert row["committed"]
            assert data[0] >= data[1], (gap, data)
    assert hits, "no pressure benefit observed"


if __name__ == "__main__":
    main()
