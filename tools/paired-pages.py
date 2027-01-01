"""Paired synthetic fresh-process comparisons. Never read user projects."""
from hashlib import sha256
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

COST = "1f520362be2df9b200dcc9df7987debb982a9f23"
SELECTION = "efd9f385a32abfcee880d6f23cfcb65f7b7fa4e1"
TINT = "41739b5f39dec68870c04236a03a2c3e485b1e73"
SWATCHES = "85a896c42409652cee7348bbea75ce74db4a8c0d"
JUMBO = "2657b889caf80888bc753cab765f45df06d42f3f"
CASES = {
    "quad": ("04f15dee3332b32c46ce5130d7fd2de3c091bdd5", "canvas", "history::partition::tests::prefixes::tint::held_prefix_cost", "tint_profile"),
    "jumbo": (JUMBO, "canvas", "history::partition::tests::prefixes::tint::held_prefix_cost", "tint_profile"),
    "swatches": (SWATCHES, "output", "palette::checks::exact::few_color_profile", "index_exact_profile"),
    "tint": (TINT, "canvas", "history::partition::tests::prefixes::tint::held_prefix_cost", "tint_profile"),
    "index": (COST, "output", "palette::checks::indexed_profile", "indexed_png_profile"),
    "selection": (SELECTION, "mds", "tests::selection_pages::selection_memory_tier", "a16_selection"),
    "ledger": (COST, "mds", "write::ledger::publish_memory_tier", "mds_ledger"),
}


def binary(folder, name, side, member):
    cmd = ["cargo", "test", "--locked", "--release", "--lib", "-p", "mousedraw-" + member]
    log = subprocess.check_output(cmd + ["--no-run", "--message-format=json-render-diagnostics"], cwd=folder)
    binaries = [msg["executable"] for line in log.splitlines()
                if (msg := json.loads(line)).get("executable") and msg["profile"]["test"]]
    assert len(binaries) == 1
    shutil.copy(binaries[0], name)
    if side == "current":
        subprocess.run([name, "--test-threads=2"], check=True, cwd=folder)


def tasks(suite):
    if suite == "selection":
        for n in (2048, 4096, 8192):
            yield str(n), dict(MD_TEST_SELECTION_EDGE=str(n))
    elif suite == "swatches":
        for colors in (8, 128, 255, 256, 257, 258, 4096):
            for cap in (32, 80, 128):
                yield colors, dict(MD_INDEX_COLORS=str(colors), MD_INDEX_MIB=str(cap))
    elif suite in ("tint", "jumbo", "quad"):
        for width in ((1024,) if suite == "tint" else (2048, 4096)):
            for stamp in ("round", "bitmap"):
                for base in ("multi", "duo", "empty"):
                    yield (width, stamp, base), dict(MD_TINT_CASE=stamp + " " + base, MD_TINT_WIDTH=str(width))
    elif suite == "ledger":
        for n in (3072, 16384, 65536):
            yield str(n), dict(MD_TEST_LEDGER_PAGES=str(n))
    else:
        for key, high in (("ink4", 128), ("art8", 512), ("wide16", 256)):
            for cap in ([high, 80, 32] if key == "ink4" else [high, 32]):
                yield key, dict(MD_INDEX_MIB=str(cap), MD_INDEX_CASE=key)


def run(program, test, marker, params):
    p = subprocess.run([program, test, "--ignored", "--exact", "--nocapture", "--test-threads=1"],
                       env=dict(os.environ, **params), text=True, stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT)
    if p.returncode:
        print(p.stdout, flush=True)
        p.check_returncode()
    result, = [line.split(marker + " ", 1)[1] for line in p.stdout.splitlines() if marker + " " in line]
    if result.startswith("{"):
        return json.loads(result)
    return {k: int(v) if v.isdigit() else v for k, v in
            re.findall(r"(\w+)=(\w+)", result.replace("Some(", ""))}


def compare(suite, root):
    base, crate, test, marker = CASES[suite]
    old = root / "original"
    subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", old, base], check=True)
    # Worktrees have the same package names and paths. A common target
    # directory can let Cargo mark the older checkout's test as fresh.
    builds = set()
    for side, folder in (("before", old), ("current", Path.cwd())):
        os.environ["CARGO_TARGET_DIR"] = str(root / ("build-" + side))
        binary(folder, root / side, side, crate)
        assert (root / side).stat().st_size
        digest = sha256((root / side).read_bytes()).hexdigest()
        print("page_build", side, digest, flush=True)
        builds.add(digest)
    assert len(builds) == 2, "the two sides must use different executables"
    truth = {}
    for seq, side in enumerate(("before", "current", "current", "before", "current", "before")):
        for key, env in tasks(suite):
            row = run(root / side, test, marker, env)
            print("page_pair", json.dumps({**row, "side": side, "trial": seq}), flush=True)
            reference = truth.setdefault(key, row)
            if suite == "selection":
                assert row["required"] == reference["required"]
                assert row["logical_bytes"] == reference["logical_bytes"]
                n = 1 if side == "current" else row["logical_pages"]
                assert row["block_reads"] == row["resident_pages"] == n
            elif suite == "swatches":
                assert row["colors"] == key and row["budget_mib"] == int(env["MD_INDEX_MIB"])
                for field in ("indices", "palette", "alpha", "dither", "size", "layers"):
                    assert row[field] == reference[field], (key, field)
                assert row["mode"] == {32: 2, 80: 1, 128: 0}[row["budget_mib"]]
            elif suite in ("tint", "jumbo", "quad"):
                assert (row["size"], row["kind"], row["base"]) == key
                assert row["digest"] == reference["digest"] and len(row["digest"]) == 4
                assert row["depth"] == 16
                assert row["batched_down"] == (side == "current" or suite == "quad")
            elif suite == "ledger":
                assert row["pages"] == reference["pages"]
                if side == "current":
                    assert row["same_slot"] == "true" and row["leftover_slots"] == 0
                    assert row["retained_slots"] <= reference["fresh_slots"]
            else:
                assert reference["status"] == "ok"
                if side == "before" and row["budget_mib"] != reference["budget_mib"]:
                    assert row["status"] == "budget"
                    continue
                assert row["status"] == "ok"
                for field in ("indices", "palette", "alpha", "dither", "size", "layers"):
                    assert row[field] == reference[field], (row["case"], field)
                if row["budget_mib"] == reference["budget_mib"]:
                    assert row["wire"] == reference["wire"]


if __name__ == "__main__":
    assert os.environ.get("GITHUB_ACTIONS") == "true"
    with tempfile.TemporaryDirectory() as tmp:
        compare(sys.argv[1], Path(tmp))
