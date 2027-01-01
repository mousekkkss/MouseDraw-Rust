"""Interrupt the writer and cold-start a real recovery in a fresh process.

Only a GitHub-hosted Linux run can launch this pair. No fixture path,
arbitrary test filter, environment overrides or command options are accepted.
"""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from layered import prepare


PREFIX = "project::save::admission::overlap::crash::"
WRITER = PREFIX + "interrupt_after_journal"
READER = PREFIX + "recover_newer_journal"
REPO = "mousekkkss/MouseDraw-Rust"
MATRIX = ((4096, 352), (8192, 384), (16384, 460))


def run(binary, scratch, edge, limit, receipt=None):
    writer = receipt is None
    stage = "writer" if writer else "reader"
    # In particular, do not inherit test selectors, seed paths or settings
    # from the invoking environment. The child sees only generated inputs.
    env = dict(GITHUB_ACTIONS="true", GITHUB_REPOSITORY=REPO, RUNNER_OS="Linux",
               RUNNER_ENVIRONMENT="github-hosted",
               MALLOC_ARENA_MAX="2", TMPDIR=str(scratch), MD_JOURNAL_EDGE=str(edge),
               MD_JOURNAL_TRACE="1", MD_JOURNAL_STAGE=stage)
    if not writer:
        env["MD_JOURNAL_RECEIPT"] = receipt
    started = time.monotonic()
    result = subprocess.run(
        ["/usr/bin/prlimit", "--core=0:0", "--as=" + str(limit << 20), "--",
         binary, WRITER if writer else READER,
         "--exact", "--ignored", "--nocapture", "--test-threads=1"],
        env=env, cwd=scratch, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, text=True, timeout=300)
    elapsed = round((time.monotonic() - started) * 1000)
    lines = result.stdout.splitlines()
    # Never print the receipt, its digests or the pixel samples. Only the
    # paired process for this case gets that data, through the parent.
    prefix = "journal_receipt "
    proof = [line[len(prefix):] for line in lines if line.startswith(prefix)]
    report = "\n".join(line for line in lines if not line.startswith(prefix))
    print("journal_process", edge, limit, stage, result.returncode, elapsed, "ms", flush=True)
    print(report[-3600:], flush=True)
    if writer:
        # A signal, out-of-memory termination or assertion must not look
        # like the deliberate, post-sync process exit.
        if (result.returncode != 86 or len(proof) != 1 or len(proof[0]) > 1024
                or "journal_step interrupt " not in report
                or "journal_step new_log " not in report or "journal_step new_main " in report):
            raise ValueError("missing verified interruption")
        record = json.loads(proof[0])
        if record["edge"] != edge or record["latest"] != record["previous"] + 1:
            raise ValueError("inconsistent revision receipt")
        return proof[0]
    if (result.returncode != 0 or proof or "test result: ok. 1 passed" not in report
            or f"journal_crash_ok edge={edge} " not in report
            or any(f"journal_step {phase} " not in report for phase in
                   ("restart", "scan", "installed", "saved_copy", "closed_copy", "reopened_copy"))):
        raise ValueError("incomplete recovery")


def main():
    if (len(sys.argv) != 1 or sys.platform != "linux"
            or os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_OS") != "Linux"
            or os.environ.get("GITHUB_REPOSITORY") != REPO
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or Path.cwd() != Path(__file__).resolve().parents[1]):
        raise SystemExit("GitHub-hosted Linux workspace only, no arguments")
    failures = []
    with tempfile.TemporaryDirectory(prefix="md-journal-", dir="/tmp") as tmp:
        root = Path(tmp)
        binary = root / "journal"
        prepare(Path.cwd(), binary)
        for edge, tight in MATRIX:
            for limit in (1024, 512, tight):
                ok = False
                with tempfile.TemporaryDirectory(prefix="case-", dir=root) as case:
                    scratch = Path(case)
                    try:
                        receipt = run(binary, scratch, edge, limit)
                        run(binary, scratch, edge, limit, receipt)
                        ok = True
                    except (ValueError, subprocess.TimeoutExpired) as err:
                        failures.append((edge, limit, type(err).__name__))
                print("journal_crash_case", edge, limit, ok, flush=True)
    if failures:
        raise SystemExit(f"incomplete journal cases {failures}")


if __name__ == "__main__":
    main()
