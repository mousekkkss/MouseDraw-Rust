"""Limit only a synthetic child while one pending history step is written or read."""
import os
from pathlib import Path
import resource
import signal
import subprocess
import sys
import tempfile

from layered import prepare


def attempt(target, mode, kib):
    env = dict(os.environ, MD_SPOOL_PROBE=mode, MALLOC_ARENA_MAX="1", MALLOC_MMAP_THRESHOLD_="32768")
    case = "limited_succession" if "--history" in sys.argv else "limited_archive"
    cmd = [target, f"spool::tests::pressure::{case}", "--exact", "--ignored",
           "--test-threads=1", "--nocapture"]
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        with subprocess.Popen(cmd, cwd=tmp, env=dict(env, TMPDIR=tmp), stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True) as child:
            prior = resource.prlimit(child.pid, resource.RLIMIT_AS)
            resource.prlimit(child.pid, resource.RLIMIT_CORE, (0, 0))
            started = released = False
            stream = []
            cold = None
            for line in child.stdout:
                stream.append(line)
                if "spool_gate " not in line:
                    continue
                if "spool_gate cold" in line:
                    cold = int(Path(f"/proc/{child.pid}/statm").read_text().split()[0])
                elif "spool_gate start" in line:
                    pages = int(Path(f"/proc/{child.pid}/statm").read_text().split()[0])
                    if cold is not None:
                        print("archive_warm_kib", mode, kib, (pages-cold)*os.sysconf("SC_PAGE_SIZE")//1024)
                    # Equal allowance from the point before preparing the
                    # first archive. Retaining a workspace earns no extra room.
                    limit = (cold or pages) * os.sysconf("SC_PAGE_SIZE") + kib * 1024
                    resource.prlimit(child.pid, resource.RLIMIT_AS, (limit, prior[1]))
                    started = True
                else:
                    resource.prlimit(child.pid, resource.RLIMIT_AS, prior)
                    released = True
                child.stdin.write("go\n")
                child.stdin.flush()
            exit_code = child.wait(timeout=30)
    out = "".join(stream)
    enough = kib >= 2048
    if started and not released and exit_code == -signal.SIGABRT and "memory allocation of" in out:
        size = int(out.split("memory allocation of ")[1].split()[0])
        print("archive_aborted", mode, kib, size, flush=True)
        return "--baseline" in sys.argv and not enough
    ok = f"spool_safe {mode} true" in out
    if not started or not released or exit_code or "1 passed" not in out or (
            not ok and (enough or f"spool_safe {mode} false" not in out)):
        print("archive_error", mode, kib, exit_code, out[-480:], flush=True)
        return False
    print("archive_proven", mode, kib, "immediate" if ok else "recovered", flush=True)
    return True


def main():
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "workset"
        prepare(Path.cwd(), target, "workset")
        modes = ["repeat", "amend", "switch"] if "--history" in sys.argv else ["write", "read"]
        failures = [(mode, kib) for mode in modes
                    for kib in [0, 64, 144, 192, 256, 280, 320, 384, 416, 512, 768, 2048]
                    if not attempt(target, mode, kib)]
        assert not failures, failures


if __name__ == "__main__":
    main()
