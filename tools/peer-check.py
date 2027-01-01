"""Build only the isolated synthetic peer test executables on standard runners."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
    raise SystemExit("Run the native peer check on a hosted builder")
windows = sys.platform == "win32"
args = [] if windows else ["--target", "aarch64-linux-android"]
output = subprocess.check_output(["cargo", "test", "--locked", "-p", "mousedraw-studio",
                                  "--release", "--features", "peer-trial", "--test", "peer",
                                  *args, "--no-run",
                                  "--message-format=json-render-diagnostics"], text=True)
builds = [json.loads(line) for line in output.splitlines() if line.startswith("{")]
exe, = [Path(r["executable"]) for r in builds if r.get("executable")
        and r["target"]["name"] == "peer" and r["profile"]["test"]]
target = Path("out/handoff-control")
target.mkdir(parents=True)
peer = target / ("peer.exe" if windows else "peer")
shutil.copy2(exe, peer)
if windows:
    names = subprocess.check_output([str(peer.resolve()), "--list", "--format", "terse"], text=True)
    assert {line for line in names.splitlines() if line.endswith(": test")} == {
        f"lan::tests::process::{role}: test"
        for role in ("separate_host", "replica", "direct::source_peer", "direct::receive_direct")
    }
    for check in ("separate_host", "direct::receive_direct"):
        log = subprocess.check_output([str(peer.resolve()), f"lan::tests::process::{check}",
                                       "--exact", "--ignored", "--nocapture"], timeout=120, text=True)
        assert "test result: ok. 1 passed" in log
        print(log)
else:
    llvm = Path(os.environ["ANDROID_NDK_HOME"]) / "toolchains/llvm/prebuilt/linux-x86_64/bin"
    subprocess.run([llvm / "llvm-strip", "--strip-all", peer], check=True)
    header = subprocess.check_output([llvm / "llvm-readelf", "-h", peer], text=True)
    assert "AArch64" in header
assert 0 < peer.stat().st_size < 96 << 20
with peer.open("rb") as f:
    print("Generated peer", peer.name, peer.stat().st_size, hashlib.file_digest(f, "sha256").hexdigest())
