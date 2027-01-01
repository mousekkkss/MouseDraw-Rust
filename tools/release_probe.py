"""Isolated CI experiments. The default build and its acceptance policy are untouched."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile


def configure(mode):
    if mode in ("normal", "watch", "measure"):
        return
    if mode == "one":
        os.environ["CARGO_PROFILE_RELEASE_CODEGEN_UNITS"] = "1"
    elif mode == "full":
        os.environ["CARGO_PROFILE_RELEASE_LTO"] = "fat"
    elif mode == "fold":
        # Only intended for a Linux runner with LLVM's integrated linker.
        assert "RUSTFLAGS" not in os.environ
        os.environ["RUSTFLAGS"] = "-C link-arg=-Wl,--icf=safe"
    elif mode == "balanced":
        os.environ["CARGO_PROFILE_RELEASE_OPT_LEVEL"] = "2"
    elif mode in ("readers", "cold", "formats", "hybrid", "front"):
        # Keep the rasterizer, composition, tile codecs and history at O3.
        packages = [
            "mousedraw-interchange", "mousedraw-psd", "mousedraw-legacy",
            "mousedraw-refine", "mousedraw-gallery", "mousedraw-exchange",
            "mousedraw-brushio", "mousedraw-materials", "mousedraw-wire",
        ]
        if mode == "cold":
            packages.extend(["mousedraw-studio", "flashraw", "flashraw-codecs",
                             "flashraw-formats", "image", "image-webp", "tiff"])
        if mode in ("formats", "hybrid", "front"):
            # Neither interactive drawing nor composition gets a lower
            # optimization setting. Measure cold parsers independently.
            packages.extend(["flashraw", "flashraw-codecs", "flashraw-formats",
                             "image", "image-webp", "tiff", "zune-jpeg", "zune-core"])
        assert os.environ.get("GITHUB_ACTIONS") == "true"
        cargo = Path(".cargo")
        cargo.mkdir(exist_ok=True)
        assert not (cargo / "config").exists()
        with (cargo / "config.toml").open("x") as config:
            for package in packages:
                config.write(f'[profile.release.package."{package}"]\nopt-level = "s"\n')
            if mode in ("hybrid", "front"):
                # Vary a single application crate independently of the
                # pen and tile engines. Do not modify the source manifest.
                config.write('[profile.release.package."mousedraw-studio"]\n')
                config.write("codegen-units = 1\n")
                if mode == "front":
                    config.write("opt-level = 2\n")
    else:
        raise ValueError("unsupported experiment")


def observe_abort(binary, test, seed, env, limit, label, seq, attempts):
    """A diagnostic descendant cannot make a normal measured iteration pass."""
    if not shutil.which("gdb"):
        raise RuntimeError("missing diagnostic tool")
    cmd = ["gdb", "-quiet", "-batch", "-nx", "-iex", "set auto-load off",
           "-iex", "set debuginfod enabled off", "-ex", "set disable-randomization off",
           "-ex", "set print frame-arguments none", "-ex", "set print address off",
           "-ex", f"set exec-wrapper prlimit --as={limit << 20} --core=0 --",
           "-ex", "run", "-ex", "bt 26", "--args", binary, test, "--exact",
           "--ignored", "--nocapture", "--test-threads=1"]
    for attempt in range(attempts):
        with tempfile.TemporaryDirectory(dir=binary.parent) as child:
            result = subprocess.run(cmd, cwd=seed, timeout=180, env=dict(env, TMPDIR=child),
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        lines = result.stdout.splitlines()
        got = any(line.startswith("#0") for line in lines)
        completed = any("test result: ok. 1 passed" in line for line in lines)
        print("diagnostic_replay", label, seq, attempt, got, completed, flush=True)
        if got:
            for line in lines:
                if line.startswith("#") or "memory allocation of" in line or "lean_step " in line:
                    clean = re.sub(r"0x[0-9a-fA-F]+", "<address>", line)
                    print("shallow_trace", label, clean.strip()[:205], flush=True)
            return True
        if not completed and not any("test result: FAILED" in line for line in lines):
            raise RuntimeError("diagnostic child could not be verified")
    return False
