"""Alternating whole-file fixture, using the same test against the old entry points."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from layered import prepare


def run(binary, case, seq, loaded):
    test = "scheduled_pressure" if loaded else "disk_pressure"
    with tempfile.TemporaryDirectory(dir=binary.parent) as tmp:
        out = subprocess.run([binary, f"tests::io_pressure::{test}", "--exact",
                              "--ignored", "--nocapture", "--test-threads=1"],
                             cwd=tmp, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    if out.returncode or "test result: ok. 1 passed" not in out.stdout:
        print(out.stdout[-1500:])
        raise RuntimeError("disk pressure failed")
    records = [json.loads(s.split("io_phase ")[1]) for s in out.stdout.splitlines()
               if "io_phase " in s]
    assert len(records) == (2 if loaded else 3)
    result = []
    for row in records:
        result.append((row["edge"], row.pop("cover"), row.pop("after")))
        print("a2_file", json.dumps(dict(row, seq=seq, rev=case)), flush=True)
    return result


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("--compare", action="store_true")
    cli.add_argument("--cold", action="store_true")
    cli.add_argument("--loaded", type=int, choices=[4, 8, 16])
    cli.add_argument("--exchange", action="store_true")
    args = cli.parse_args()
    if args.exchange:
        assert args.compare and not args.loaded and not args.cold
    if args.loaded:
        os.environ["MOUSEDRAW_BUSY_EDGE"] = str(args.loaded * 1024)
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp)
        order = ["current"]
        if args.compare:
            base = "987dde0351204d3a8ed8443ccc55defd63cb4b2f"
            if args.cold:
                base = "c890e8d2bf5f115b93db6d5747c183f7fd1a510e"
            if args.loaded:
                base = "881738a7fba5a284dbcf4dda3f8b55f314cb42f4"
            prior = path / "prior"
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", prior, base], check=True)
            tests = Path("crates/mds/src/tests.rs")
            module = tests.with_suffix("") / "io_pressure.rs"
            # The address-space recovery harness is separate from the
            # historical file timing module. Some bases predate its API.
            source = module.read_text(encoding="utf-8")
            marker = '#[cfg(target_os = "linux")]\nmod shortage;\n'
            (prior / module).write_text(source.replace(marker, ""), encoding="utf-8")
            if "mod io_pressure;" not in (prior / tests).read_text():
                with (prior / tests).open("a") as f:
                    f.write("\nmod io_pressure;\n")
            prepare(prior, path / "prior.bin", "mds")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        prepare(Path.cwd(), path / "current.bin", "mds")
        if args.exchange:
            for start, other in (("prior", "current"), ("current", "prior")):
                with tempfile.TemporaryDirectory(dir=path) as tmp:
                    for step, label in enumerate((start, other, start, other), 1):
                        cmd = [path / (label + ".bin"), "tests::io_pressure::interchange",
                               "--exact", "--ignored", "--nocapture", "--test-threads=1"]
                        out = subprocess.run(cmd, cwd=tmp, text=True, stdout=subprocess.PIPE,
                                             stderr=subprocess.STDOUT,
                                             env=dict(os.environ, MOUSEDRAW_EXCHANGE=str(step)))
                        print(label, out.stdout[-1600:], flush=True)
                        assert out.returncode == 0 and out.stdout.count("io_exchange ") == 3
            return
        first = None
        for seq, label in enumerate(order):
            row = run(path / (label + ".bin"), label, seq, args.loaded)
            if first is None:
                first = row
            if row != first:
                raise RuntimeError(f"cover mismatch in {label} {seq}")


if __name__ == "__main__":
    main()
