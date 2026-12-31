"""Bound the virtual memory of one synthetic child, never of the compiler."""
import hashlib
import os
from pathlib import Path
import resource
import shutil
import signal
import subprocess
import sys
import tempfile
from layered import prepare


WRITES = ("save", "checkpoint", "journal")


def checksum(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").digest()


def run(target, fixture, mode, extra, base, trace=False):
    env = dict(os.environ, MD_PRESSURE_FILE=str(fixture), MD_PRESSURE_MODE=mode,
               # Avoid a second pre-reserved 64 MiB arena hiding the limit.
               MALLOC_ARENA_MAX="1", MALLOC_MMAP_THRESHOLD_="32768")
    cmd = [target, "tests::io_pressure::shortage::allocation_recovery", "--ignored",
           "--exact", "--nocapture", "--test-threads=1"]
    if mode == "seed":
        out = subprocess.check_output(cmd, env=env, text=True)
        assert "1 passed" in out and fixture.is_file(), out[-400:]
        return
    before = checksum(fixture)
    if trace:
        cmd = ["gdb", "-quiet", "-batch", "-nx", "-iex", "set auto-load off",
               "-iex", "set debuginfod enabled off", "-ex", "set disable-randomization off",
               "-ex", "run", "-ex", "bt 24", "--args", *cmd]
    with subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                          stdin=subprocess.PIPE, text=True) as child:
        lines = []
        original = resource.prlimit(child.pid, resource.RLIMIT_AS)
        resource.prlimit(child.pid, resource.RLIMIT_CORE, (0, 0))
        limited = False
        for line in child.stdout:
            lines.append(line)
            if "memory_barrier" not in line:
                continue
            pid = child.pid
            if trace:
                # Restrict the generated inferior only, never GDB or another process.
                pid = int(line.split()[-1])
                assert Path(f"/proc/{pid}/exe").samefile(target)
                assert Path(f"/proc/{pid}/stat").read_text().split()[3] == str(child.pid)
            if "memory_barrier start" in line:
                fields = Path(f"/proc/{pid}/statm").read_text().split()
                limit = int(fields[0])*os.sysconf("SC_PAGE_SIZE") + int(extra * (1 << 20))
                resource.prlimit(pid, resource.RLIMIT_AS, (limit, original[1]))
                limited = True
            else:
                resource.prlimit(pid, resource.RLIMIT_AS, original)
            child.stdin.write("resume\n")
            child.stdin.flush()
        code = child.wait(timeout=120)
    assert limited and checksum(fixture) == before
    output = "".join(lines)
    if trace:
        for item in lines:
            if item.startswith("#") or "memory allocation of" in item:
                print("pressure_trace", mode, extra, item.strip()[:240])
        if not any(item.startswith("#") for item in lines):
            print("pressure_trace", mode, extra, "no_frames", output[-480:])
        return
    if base and code == -signal.SIGABRT and "memory allocation of " in output:
        reason = next(s.strip() for s in lines if "memory allocation of " in s)
        print("pressure_baseline", mode, extra, reason, "file_verified")
        if shutil.which("gdb") and mode in WRITES:
            run(target, fixture, mode, extra, base, trace=True)
        return
    if "bounded_cover " in output:
        print("pressure_bounded_preview", mode, extra)
    status = "declined"
    if mode in WRITES and f"memory_recovery {mode} completed 2" in output:
        status = "completed"
    if code != 0 or f"memory_recovery {mode} {status} 2" not in output or "1 passed" not in output:
        raise RuntimeError(f"{mode} {extra} code={code} {output[-750:]}")
    print("pressure_recovered", mode, extra, status, "same_process", "file_verified")


def main():
    with tempfile.TemporaryDirectory() as tmp:
        target = Path(tmp) / "low-memory"
        fixture = Path(tmp) / "synthetic.mds"
        prepare(Path.cwd(), target, "mds")
        run(target, fixture, "seed", 0, False)
        failures = []
        targets = ["raw", "compact"]
        if "--restore" in sys.argv:
            targets = ["undo","redo"]
        if "--save" in sys.argv:
            targets = WRITES
        for mode in targets:
            steps = [0.5, 0.75, 1, 1.25, 1.5, 1.75, 2, 3, 6] if mode in WRITES else [3,6,11,17]
            for extra in steps:
                try:
                    run(target, fixture, mode, extra, "--baseline" in sys.argv)
                except RuntimeError as exc:
                    print(exc)
                    failures.append((mode, extra))
        assert not failures, failures


if __name__ == "__main__":
    main()
