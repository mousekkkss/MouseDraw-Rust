"""Compare scene admission work using identical offscreen submissions on one runner."""
import json
import os
from pathlib import Path
import filecmp
import statistics
import subprocess
import tempfile

from layered import prepare

BASE = "a97ae3f80aa21298d4af9f198c8d51e4f4a14543"
TEST = "scene::viewport::viewport_budget_cost"


def sample(binary, mib, mode):
    env = dict(os.environ, MD_VIEWPORT_CASE=f"{mib} {mode}")
    out = subprocess.run(
        [binary, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
        env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if out.returncode or out.stdout.count("viewport_budget mib=") != 1:
        raise RuntimeError(out.stdout[-1600:])
    line = out.stdout.split("viewport_budget ", 1)[1].splitlines()[0]
    fields = dict(token.split("=", 1) for token in line.split())
    assert fields.pop("mode") == mode and int(fields.pop("mib")) == mib
    row = {key: int(value) for key, value in fields.items()}
    assert row["samples"] == 41 and row["hwm_kib"] > 0
    return row


def summary(rows):
    for key in ("entries", "accepted", "nav_lod", "layers", "tiles"):
        assert len({row[key] for row in rows}) == 1
    return {key: statistics.median(r[key] for r in rows) for key in rows[0]}


def compare(root):
    prior = root / "prior"
    subprocess.run(["git", "merge-base", "--is-ancestor", BASE, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", prior, BASE], check=True)
    try:
        for name, source in (("A", prior), ("B", Path.cwd())):
            prepare(source, root / name, package="composite-gpu")
        assert not filecmp.cmp(root / "A", root / "B", shallow=False)
        for mib in (16, 24, 64, 192):
            for mode in ("still", "ink", "nav", "overview", "sparse"):
                runs = {"A": [], "B": []}
                for name in "ABBABAAB":
                    runs[name].append(sample(root / name, mib, mode))
                before, after = (summary(runs[k]) for k in "AB")
                for key in ("layers", "tiles", "accepted", "nav_lod", "samples"):
                    assert before[key] == after[key], (key, mib, mode, runs)
                if before["accepted"]:
                    assert before["entries"] == after["entries"]
                else:
                    assert after["entries"] <= before["entries"]
                if (mib == 16 and mode == "nav") or (mib in (16, 24) and mode in ("ink", "still", "overview")):
                    assert after["entries"] < before["entries"]
                print("viewport_pair", json.dumps(dict(mib=mib, mode=mode, before=before,
                                                       after=after)), flush=True)
    finally:
        subprocess.run(["git", "worktree", "remove", prior], check=True)


if __name__ == "__main__":
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as scratch:
        compare(Path(scratch))
