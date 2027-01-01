"""A temporary, held limit only for one synthetic contact in a fresh process."""
import os
from pathlib import Path
import re
import resource
import signal
import subprocess
import sys
import tempfile

from layered import prepare


def trial(target, mode, extra, baseline):
    env = dict(os.environ, MALLOC_ARENA_MAX="1", MALLOC_MMAP_THRESHOLD_="32768",
               MD_DAB_CASE=mode)
    key = "history::partition::tests::pressure::bounded_stroke"
    cmd = [target, key, "--ignored", "--exact", "--nocapture", "--test-threads=1"]
    with subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          stdin=subprocess.PIPE, text=True) as child:
        output = []
        resource.prlimit(child.pid, resource.RLIMIT_CORE, (0, 0))
        original = resource.prlimit(child.pid, resource.RLIMIT_AS)
        limited = released = False
        for line in child.stdout:
            output.append(line)
            if "pressure_gate " not in line:
                continue
            if "pressure_gate start " in line:
                current = int(Path(f"/proc/{child.pid}/statm").read_text().split()[0])
                cap = current * os.sysconf("SC_PAGE_SIZE") + (extra << 20)
                resource.prlimit(child.pid, resource.RLIMIT_AS, (cap, original[1]))
                limited = True
            else:
                resource.prlimit(child.pid, resource.RLIMIT_AS, original)
                released = True
            child.stdin.write("resume\n")
            child.stdin.flush()
        code = child.wait(timeout=10)
    text = "".join(output)
    failure = re.search(r"memory allocation of (\d+) bytes failed", text)
    if limited and code == -signal.SIGABRT and failure and not released:
        print("shortage_abort", mode, extra, failure.group(1))
        return baseline and extra < 96
    if not limited or not released or code or "1 passed" not in text:
        print("shortage_incomplete", mode, extra, code, text[-580:])
        return False
    committed = f"pressure_stroke {mode} true" in text
    if not committed and (extra >= 96 or f"pressure_stroke {mode} false" not in text):
        print("shortage_invalid", mode, extra, text[-250:])
        return False
    print("shortage_safe", mode, extra, "complete" if committed else "refused", "undo_redo_retry")
    return True


def main():
    with tempfile.TemporaryDirectory() as work:
        target = Path(work) / "pressure"
        prepare(Path.cwd(), target, "canvas")
        failed = []
        for mode in ["bitmap16", "pigment16", "over16", "wet16", "smudge16", "over8", "seal8"]:
            for extra in (1, 3, 8, 17, 96):
                if not trial(target, mode, extra, "--baseline" in sys.argv):
                    failed.append((mode, extra))
        assert not failed, failed


if __name__ == "__main__":
    main()
