"""Compare CPU cache preparation and word staging. No GPU timing claims."""
from pathlib import Path
import shutil
import subprocess
import tempfile

from layered import prepare

BASES = {
    "prior": "97d8762d127d7009c0257a1b1f127f4c67115e19",
    "current": "2153ab0457bc7101451dcf550e75a812c4fbc1f7",
}
TEST = "cache::tests::replay::upload_replay"


def build(root, label, revision):
    tree = root / label
    subprocess.run(["git", "merge-base", "--is-ancestor", revision, "HEAD"], check=True)
    subprocess.run(["git", "worktree", "add", "--detach", tree, revision], check=True)
    package = Path("crates/composite-gpu")
    probe = package / "src/cache/tests/replay.rs"
    (tree / probe.parent).mkdir(parents=True, exist_ok=True)
    shutil.copyfile(probe, tree / probe)
    cache = tree / package / "src/cache.rs"
    marker = "mod tests {\n    use super::*;"
    src = cache.read_text()
    assert src.count(marker) == 1
    cache.write_text(src.replace(marker, marker + "\n    mod replay;"))
    if label == "prior":
        # Add only the local dev-dependency needed by the driver.
        manifest = tree / package / "Cargo.toml"
        a = manifest.read_text()
        assert "mousedraw-ink" not in a
        manifest.write_text(a.replace("[dev-dependencies]",
                            '[dev-dependencies]\nmousedraw-ink = { path = "../ink" }'))
        lock = tree / "Cargo.lock"
        data = lock.read_text()
        start = data.index('name = "mousedraw-composite-gpu"')
        pos = data.index(' "mousedraw-canvas",\n', start) + len(' "mousedraw-canvas",\n')
        assert pos < data.index("[[package]]", start)
        lock.write_text(data[:pos] + ' "mousedraw-ink",\n' + data[pos:])
    prepare(tree, root / f"{label}.bin", "composite-gpu")


def run(binary, label, seq):
    out = subprocess.run([binary, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                         text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if out.returncode or "test result: ok. 1 passed" not in out.stdout:
        raise RuntimeError(out.stdout[-1700:])
    results = {}
    for line in out.stdout.splitlines():
        if "replay_cache " not in line:
            continue
        words = line.split("replay_cache ", 1)[1]
        row = dict(part.split("=", 1) for part in words.split())
        key = (int(row["size"]), row["mode"], row["phase"])
        assert key not in results
        results[key] = row["hash"]
        print("cache_replay", label, seq, words, flush=True)
    assert {k[0] for k in results} == {2048, 4096}
    phases = ("fresh live_pixel restore_live overlap motion lift raw_pixel held "
              "stale_pixel restore_stale duplicate tap tap_lift").split()
    assert set(results) == {(s, mode, phase) for s in (2048, 4096)
                            for mode in ("strong", "replay") for phase in phases}
    return results


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for label, revision in BASES.items():
            build(root, label, revision)
        truth = None
        for seq, label in enumerate(("prior", "current", "current", "prior", "current", "prior")):
            result = run(root / f"{label}.bin", label, seq)
            if truth is None:
                truth = result
            assert truth == result, "staged pixel mismatch or missing phase"
