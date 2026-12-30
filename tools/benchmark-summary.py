"""Describe generated measurements without retaining another workflow archive."""
import json
import os
from pathlib import Path

if os.getenv("RUNNER_ENVIRONMENT") != "github-hosted" or os.getenv("GITHUB_ACTIONS") != "true":
    raise SystemExit("Only for synthetic tests on a hosted runner")

root = Path("crates/studio")
files = [
    root / f"{name}-report.json" for name in (
        "ui", "acceptance", "projection", "pacing", "paired", "relay", "handoff",
    )
]
files.extend(Path(f"{name}-report.json") for name in ("mds", "gallery", "psd", "ora"))
files.extend(Path("target/ink-bench").glob("*.json"))
with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf8") as out:
    print("### Synthetic measurements", file=out)
    print("See the test log for the measurement lines and generated report data.", file=out)
    for path in files:
        if not path.is_file() or path.is_symlink():
            continue
        value = json.loads(path.read_text(encoding="utf8"))
        line = json.dumps(value, ensure_ascii=True, separators=(",", ":"), allow_nan=False)
        print(f"- {path.name} ({len(line)} bytes)", file=out)
        if len(line) > 1024 * 1024:
            print(f"Large measurement validated on the runner: {path.name}")
            continue
        # Keep individual log lines short and unambiguous even with prefix timestamps.
        for offset in range(0, len(line), 2048):
            print(f"MD_REPORT {path.name} {offset} {len(line)} {line[offset:offset+2048]}")
