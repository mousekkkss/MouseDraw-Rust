"""Compare the fixed Android trial driver without presentation or native input."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import tempfile

from layered import prepare


def prior_driver():
    spec = importlib.util.spec_from_file_location("android_driver", "tools/reference-engine.py")
    driver = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(driver)
    old = driver.stage()
    tests = Path("crates/studio/src/trial/tests.rs")
    (old / tests).write_text("mod scheduling;\n", encoding="utf-8")
    probe = tests.with_suffix("") / "scheduling.rs"
    (old / probe.parent).mkdir(exist_ok=True)
    shutil.copyfile(probe, old / probe)
    return old


def launch(binary, hz, label, seq, truth):
    env = dict(os.environ, MD_TRIAL_CLOCK=str(hz), MALLOC_ARENA_MAX="2")
    with tempfile.TemporaryDirectory() as directory:
        with tempfile.TemporaryFile() as fp:
            with subprocess.Popen([str(binary), "trial::tests::scheduling::layered_frame_budget",
                                   "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                                  stdout=fp, stderr=subprocess.STDOUT,
                                  env=dict(env, TMPDIR=directory), cwd=directory) as process:
                _, status, usage = os.wait4(process.pid, 0)
                process.returncode = os.waitstatus_to_exitcode(status)
            fp.seek(0)
            log = fp.read().decode()
    if process.returncode or "1 passed" not in log:
        print(log[-1800:])
        raise SystemExit("Editor replay did not finish")
    row = json.loads(log.split("layer_schedule ", 1)[1].splitlines()[0])
    signature = [row.pop("paths"), row.pop("planes")]
    if truth is not None and truth != signature:
        raise SystemExit("A sample trajectory or complete sheet changed")
    row.update(seq=seq, rev=label, rss_kib=usage.ru_maxrss)
    parts = row.pop("run")
    elapsed = row.pop("intervals")
    assert len(parts) == len(elapsed) == row["strokes"][-1][-1]

    def tails(items):
        items = sorted(items)
        return [items[(len(items) * p - 1) // 100] for p in (50, 95, 99, 100)]
    row.update(interval=tails(elapsed), dispatch=tails(a for a, _ in parts),
               layout=tails(b for _, b in parts), total=sum(elapsed), frames=len(parts))
    print("schedule_check", json.dumps(row, separators=(",", ":")), flush=True)
    return signature


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("--compare", action="store_true")
    args = cli.parse_args()
    if (os.environ.get("GITHUB_ACTIONS"), os.environ.get("GITHUB_EVENT_NAME"),
            os.environ.get("RUNNER_ENVIRONMENT")) != ("true", "workflow_dispatch", "github-hosted"):
        raise SystemExit("Manual public hosted test only")
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    order = ["current"]
    with tempfile.TemporaryDirectory() as work:
        out = Path(work).resolve()
        if args.compare:
            prepare(prior_driver(), out / "prior", features="device-trial")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), out / "current", features="device-trial")
        for hz in (60, 120):
            truth = None
            for seq, label in enumerate(order):
                truth = launch(out / label, hz, label, seq, truth)


if __name__ == "__main__":
    main()
