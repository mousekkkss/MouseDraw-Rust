"""Run each synthetic layered test in a fresh, hard-limited Linux process."""
import argparse
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import tempfile

TEST = "paint::tests::memory::complex::synthetic_layered_brush"
# Device report, address-space limit, canvas, layers, bits, size, local texture, full layers.
CASES = {
    # A tight process address space is stronger than a limit on live
    # pixel storage. Also report the same amount of available system
    # memory to the production resource manager.
    # Additional stress boundaries. No overrides of scratch quota, point
    # count, history depth, serial image proof or foreground I/O limits.
    "shallow-smaller": [(384, 192, 2048, 24, 16, 1024, 0, 0)],
    "shallow-budget": [(512, 256, 8192, 128, 16, 2048, 0, 0)],
    "shallow-scale": [(512, 304, 16384, 256, 16, 2048, 0, 0)],
    "shallow-dense": [(512, 320, 4096, 48, 16, 2048, 0, 1)],
    "shallow-rgb4": [(512, 352, 4096, 48, 16, 4096, 0, 0)],
    "shallow-huge": [(512, 384, 8192, 128, 16, 4096, 0, 0)],
    "shallow-giant": [(1024, 460, 16384, 256, 16, 4096, 0, 0)],
    "shallow512": [(512, 192, 4096, 48, 16, 1024, 0, 0),
                   (512, 192, 8192, 128, 16, 1024, 0, 0),
                   (512, 224, 4096, 48, 16, 2048, 0, 0)],
    "shallow1024": [(1024, 320, 8192, 128, 16, 2048, 0, 0),
                    (1024, 384, 8192, 128, 8, 4096, 0, 0)],
    "shallow2048": [(2048, 512, 16384, 128, 16, 2048, 0, 0),
                    (2048, 640, 16384, 128, 16, 4096, 0, 0)],
    "shallow3072": [(3072, 736, 16384, 256, 16, 4096, 0, 0)],
    "shallow4096": [(4096, 864, 16384, 256, 16, 4096, 0, 0)],
    "head512": [(512, 256, 4096, 48, 16, 2048, 0, 0)],
    "head1024": [(1024, 464, 8192, 128, 8, 4096, 0, 0)],
    "head2048": [(2048, 640, 8192, 128, 16, 4096, 0, 0)],
    "head3072": [(3072, 800, 16384, 128, 8, 4096, 0, 0)],
    "head4096": [(4096, 960, 16384, 128, 16, 4096, 0, 0)],
    "overlay512": [(512, 320, 2048, 24, 8, 2048, 0, 1)],
    "overlay1024": [(1024, 480, 4096, 48, 8, 2048, 0, 1)],
    "overlay2048": [(2048, 768, 4096, 48, 16, 2048, 0, 1)],
    "overlay3072": [(3072, 1024, 4096, 128, 16, 4096, 0, 1)],
    "overlay4096": [(4096, 1200, 4096, 128, 8, 4096, 0, 1)],
    "cross2048": [(2048, 864, 8192, 48, 16, 2048, 0, 0)],
    "cross3072": [(3072, 1024, 8192, 128, 8, 3072, 0, 0)],
    "cross4096": [(4096, 1408, 8192, 128, 16, 4096, 0, 0)],
    "cross16k": [(4096, 1480, 16384, 128, 8, 4096, 0, 0)],
    "grain512": [(512, 320, 2048, 24, 8, 256, 0, 0)],
    "grain1024": [(1024, 512, 2048, 24, 16, 256, 1, 0)],
    "grain2048": [(2048, 768, 4096, 48, 8, 512, 1, 0)],
    "grain3072": [(3072, 960, 8192, 128, 16, 512, 0, 0)],
    "grain4096": [(4096, 1408, 16384, 128, 8, 512, 0, 0)],
    "cycle512": [(512, 352, 2048, 24, 8, 256, 0, 0)],
    "cycle1024": [(1024, 512, 4096, 48, 16, 384, 0, 0)],
    "cycle2048": [(2048, 768, 8192, 128, 8, 512, 0, 0)],
    "cycle3072": [(3072, 1024, 8192, 128, 16, 768, 0, 0)],
    "cycle4096": [(4096, 1480, 16384, 128, 16, 1024, 0, 0)],
    "tiny": [(512, 320, 2048, 24, 8, 256, 0, 0), (512, 448, 2048, 24, 16, 512, 1, 0)],
    "one": [(1024, 448, 2048, 24, 16, 256, 1, 0), (1024, 576, 4096, 48, 8, 512, 0, 0)],
    "two": [(2048, 768, 4096, 48, 8, 512, 1, 0), (2048, 768, 4096, 48, 16, 1024, 1, 0)],
    "three": [(3072, 960, 4096, 48, 8, 1024, 1, 0), (3072, 1152, 8192, 128, 16, 512, 0, 0)],
    "four": [(4096, 1408, 8192, 128, 16, 1024, 1, 0), (4096, 1408, 16384, 128, 8, 512, 0, 0)],
    "wide": [(4096, 1664, 4096, 48, 16, 2048, 0, 0), (4096, 1408, 4096, 48, 16, 4096, 0, 0)],
    "burst": [(1024, 672, 4096, 48, 16, 1024, 0, 0), (4096, 1600, 8192, 128, 16, 4096, 0, 0)],
    "churn512": [(512, 320, 4096, 48, 8, 512, 0, 1)],
    "churn3072": [(3072, 1024, 4096, 128, 8, 2048, 1, 4)],
    "churn-alias": [(3072, 1024, 4096, 128, 8, 2048, 1, 4)],
    "repeat512": [(512, 300, 4096, 48, 16, 512, 0, 0)],
    "repeat1024": [(1024, 560, 8192, 128, 16, 1024, 0, 0)],
    # Diagnostic headroom only. The contacts suite keeps production quotas.
    "quota2048": [(2048, 940, 8192, 128, 16, 2048, 0, 0)],
    "quota4096": [(4096, 1480, 8192, 128, 16, 4096, 0, 0)],
    "repeat2048": [(2048, 940, 8192, 128, 16, 2048, 0, 0)],
    "repeat3072": [(3072, 1100, 4096, 128, 8, 2048, 1, 2)],
    "repeat4096": [(4096, 1480, 8192, 128, 16, 4096, 0, 0)],
    "h2": [(2048, 1320, 4096, 48, 16, 4096, 0, 0)],
    "h4": [(4096, 1408, 8192, 128, 16, 4096, 0, 0)],
    "idle8": [(1024, 640, 4096, 48, 8, 1024, 0, 0), (4096, 1540, 8192, 128, 8, 4096, 0, 0)],
    "idle16": [(1024, 640, 4096, 48, 16, 1024, 0, 0), (4096, 1540, 8192, 128, 16, 4096, 0, 0)],
    "reclaim512": [(512, 366, 4096, 48, 16, 512, 0, 0)],
    "reclaim8": [(4096, 1540, 8192, 128, 8, 4096, 0, 0)],
    "reclaim16": [(4096, 1540, 8192, 128, 16, 4096, 0, 0)],
    "restore-small": [(512, 384, 16384, 256, 8, 256, 0, 0)],
    "restore-medium": [(1024, 576, 16384, 256, 16, 1024, 0, 0)],
    "restore-large": [(4096, 1536, 16384, 256, 16, 4096, 0, 0)],
    # Fully occupied, per-pixel textures mixed with separate partial layers.
    "dense512": [(512, 320, 4096, 48, 8, 512, 0, 1)],
    "dense1024": [(1024, 540, 4096, 48, 16, 1024, 1, 2)],
    "dense2048": [(2048, 864, 4096, 48, 16, 2048, 1, 3)],
    "dense3072": [(3072, 1024, 4096, 128, 8, 2048, 1, 4)],
    "dense4096": [(4096, 1480, 4096, 128, 16, 4096, 0, 4)],
    "distinct512": [(512, 320, 4096, 48, 8, 512, 0, 1)],
    "distinct1024": [(1024, 540, 4096, 48, 16, 1024, 0, 2)],
    "distinct2048": [(2048, 864, 4096, 48, 16, 2048, 1, 2)],
    "distinct3072": [(3072, 1024, 4096, 128, 8, 2048, 1, 4)],
    "distinct4096": [(4096, 1480, 4096, 128, 16, 4096, 0, 3)],
    "stack512": [(512, 320, 16384, 128, 16, 512, 0, 0), (512, 384, 16384, 256, 8, 256, 0, 0)],
    "stack1024": [(1024, 512, 16384, 256, 16, 1024, 0, 0)],
    "stack2048": [(2048, 864, 16384, 256, 16, 2048, 0, 0)],
    "stack3072": [(3072, 1000, 8192, 128, 8, 2048, 1, 0)],
    "stack4096": [(4096, 1480, 16384, 256, 16, 4096, 0, 0)],
    "tight512": [(512, 288, 4096, 48, 16, 512, 0, 0), (512, 320, 8192, 128, 16, 512, 0, 0)],
    "tight1024": [(1024, 460, 8192, 128, 16, 1024, 0, 0), (1024, 512, 16384, 128, 16, 1024, 0, 0)],
    "tight2048": [(2048, 768, 8192, 128, 16, 2048, 0, 0), (2048, 864, 16384, 128, 16, 2048, 0, 0)],
    "history": [(8192, 2400, 8192, 128, 16, 4096, 0, 0), (4096, 1408, 8192, 128, 16, 4096, 0, 0)],
    "full": [(1024, 576, 2048, 24, 8, 256, 0, 3), (4096, 1600, 4096, 48, 16, 512, 1, 2)],
}


# Same address, frame and history bounds as the mixed five-contact cases.
# Revisit partially painted pages using fresh seeds without a settle barrier.
STREAKS = {
    "shallow-mul4": ("rgb4", "multiply,multiply,multiply,multiply,multiply"),
    "shallow-color4": ("rgb4", "color,color,color,color,color"),
    "shallow-cross4": ("rgb4", "color,multiply,color,multiply,color"),
    "shallow-cross8": ("huge", "multiply,color,multiply,color,multiply"),
    "shallow-cross16": ("giant", "color,multiply,multiply,color,multiply"),
}
for series, (origin, _) in STREAKS.items():
    CASES[series] = CASES["shallow-" + origin]


def prepare(root, binary, package="studio", example=None, features=None, integration=None):
    target = str(Path("target").resolve())
    def cargo(*args, **opts):
        return subprocess.run(["cargo", *args], check=True, cwd=root,
                              env=dict(os.environ, CARGO_TARGET_DIR=target), **opts)
    # Remove local crates only. Never compare a copied or stale candidate executable.
    packages = json.loads(cargo("metadata", "--format-version=1", "--locked", "--no-deps",
                                stdout=subprocess.PIPE).stdout)["packages"]
    cargo("clean", "--locked", "--release", *[f'-p{p["name"]}' for p in packages])
    action = ("build", "--example", example) if example else ("test", "--lib", "--no-run")
    if integration:
        assert example is None
        action = ("test", "--test", integration, "--no-run")
    if features:
        action += ("--features", features)
    output = cargo(*action, "--release", "--locked", "-p", f"mousedraw-{package}",
                   "--message-format=json-render-diagnostics", stdout=subprocess.PIPE)
    bins = [row["executable"] for line in output.stdout.splitlines()
            if (row := json.loads(line)).get("executable") and
            (row["target"]["name"] == example if example else row["profile"]["test"])]
    assert len(bins) == 1
    shutil.copy(bins[0], binary)


def run(binary, label, case, seq, seed, single):
    mem, limit, edge, layers, bits, size, dense, full = case
    # Diagnostic arm only. The app and all acceptance processes are unchanged.
    arenas = "1" if label == "arena1" else "2"
    env = dict(os.environ, MALLOC_ARENA_MAX=arenas, MD_TEST_MEMORY_MIB=str(mem),
               MD_TEST_CANVAS_EDGE=str(edge), MD_TEST_LAYERS=str(layers), MD_TEST_BITS=str(bits),
               MD_TEST_BRUSH_SIZE=str(size), MD_TEST_TEXTURED=str(dense),
               MD_TEST_COVER_BACKGROUNDS=str(full))
    if label == "mapped":
        # Diagnostic control only. Never used for normal comparisons or
        # production. Return large allocations to Linux on each last drop.
        env.update(MALLOC_MMAP_THRESHOLD_="131072", MALLOC_TRIM_THRESHOLD_="131072")
    tracing = os.environ.get("MD_TEST_SHALLOW_TRACE") == "1"
    if single:
        env["MD_TEST_BRUSHES"] = "grain"
    if not seed.exists():
        seed.mkdir()
        with tempfile.TemporaryDirectory(dir=seed) as tmp:
            result = subprocess.run([binary, TEST, "--exact", "--ignored", "--nocapture",
                                    "--test-threads=1"], cwd=seed, check=True,
                                    env=dict(env, MD_TEST_SEED_ONLY="1", TMPDIR=tmp),
                                    text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            digest = result.stdout.split("seed_digest ", 1)[1].splitlines()[0]
            assert len(digest) == 64
            (seed / "digest").write_text(digest)
            if env.get("MD_TEST_SERIAL_TRUTH"):
                truth = result.stdout.split("serial_truth ", 1)[1].splitlines()[0].split()
                assert len(truth) == 3 and all(len(word) == 64 for word in truth)
                (seed / "serial").write_text(" ".join(truth))
    env["MD_TEST_SEED_DIGEST"] = (seed / "digest").read_text()

    if os.environ.get("MD_FOOTPRINT_VARIANT") == "attached":
        from release_probe import observed
        return observed(binary, TEST, seed, env, limit, seq)

    def restrict():
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
        resource.setrlimit(resource.RLIMIT_AS, (limit << 20, limit << 20))
    with tempfile.TemporaryDirectory(dir=binary.parent) as work:
        log = Path(work, "output")
        with log.open("w") as f:
            test = "paint::tests::memory::sustain::constrained_session" if "MD_TEST_CYCLES" in env else TEST
            with subprocess.Popen([binary, test, "--exact", "--ignored", "--nocapture",
                                   "--test-threads=1"], cwd=seed, preexec_fn=restrict,
                                  env=dict(env, TMPDIR=work), stdout=f, stderr=f) as process:
                _, status, usage = os.wait4(process.pid, 0)
                process.returncode = os.waitstatus_to_exitcode(status)
        result = log.read_text()
        if os.environ.get("MD_TEST_CENSUS"):
            for line in result.splitlines():
                if "trace_channels " in line:
                    print(line[line.index("trace_channels "):], flush=True)
        if os.environ.get("MD_TEST_SCRATCH_TRACE"):
            for line in result.splitlines():
                if "trace_pages" in line or "trace_final " in line:
                    print(line[line.index("trace_"):], flush=True)
        print("profile", label, case, seq, process.returncode, usage.ru_maxrss, flush=True)
        if env.get("MD_TEST_RECOVERY_COUNTS"):
            print("pressure_counts", label, case, seq, result.count("contact_replay_start"),
                  result.count("contact_replay_refused"), flush=True)
            print("joined_lifts", label, case, seq, result.count("contact_joined_lift"), flush=True)
        if tracing:
            for line in result.splitlines():
                if "lean_step " in line:
                    print("shallow", label, line[line.index("lean_step "):], flush=True)
        watching = os.environ.get("MD_FOOTPRINT_VARIANT") == "watch"
        if (tracing and process.returncode == -6 and shutil.which("gdb")) or (watching and seq == 0):
            from release_probe import observe_abort
            failed = observe_abort(binary, test, seed, env, limit, label, seq, 12 if watching else 5)
            if failed and watching:
                # This path gathers stacks only and reports a detected failure
                # even when the separately timed sample succeeded.
                print("diagnostic_abort", label, case, flush=True)
                return None
        if env.get("MD_TEST_PACED_PAINT"):
            for line in result.splitlines():
                for mark in ("paced_abort ", "paced_pressure "):
                    if mark in line:
                        print("paced_issue", case, seq, line[line.index(mark):][:350], flush=True)
        if process.returncode or "test result: ok. 1 passed" not in result:
            print(result[-2900:], flush=True)
            return None
        if "MD_TEST_CYCLES" in env:
            info = json.loads("{" + result.split("cycle_pass {", 1)[1].splitlines()[0])
            if "MD_TEST_HOUR" in env:
                assert info["measured_ms"] >= 3_600_000 and 4 <= info["groups"] <= 16384
                assert info["groups"] % 4 == 0
            else:
                assert info["groups"] == int(env["MD_TEST_CYCLES"])
            assert info["pens"] == info["groups"] * 8 and info["samples"] == info["groups"] * 426
            assert info["sleeps"] and info["memory"] == mem
            if "MD_TEST_SAVE_COST" in env:
                # Keep the capture order. A separate key/revision can be active
                # during a tab switch, outside the measured autosave window.
                import re
                for planes, journal, elapsed in re.findall(
                        r"wake_rebind planes=(\d+) journal=(\d+) us=(\d+)", result):
                    print("cycle_rebound", planes, journal, elapsed)
                costs = []
                pending = None
                for kind, values in re.findall(r"cycle_(saving|stage|commit|cost) ([0-9 ]+)", result):
                    fields = list(map(int, values.split()))
                    if kind == "saving":
                        assert pending is None and fields[0] == len(costs)
                        pending = {"key": fields}
                    elif pending is not None and kind in ("stage", "commit"):
                        if fields[0] == pending["key"][1]:
                            pending.setdefault(kind, []).append(fields[1:])
                    elif kind == "cost":
                        assert fields[:2] == pending["key"]
                        costs.append([*fields[2:], pending.get("stage", []), pending.get("commit", [])])
                        pending = None
                assert len(costs) == info["groups"] and pending is None
                assert any(x[-1] and x[-2] for x in costs)
                for index, row in enumerate(costs):
                    print("cycle_trace", index, json.dumps(row, separators=(",", ":")))
            info.update(limit_mib=limit, peak_kib=usage.ru_maxrss, rev=label, seq=seq)
            print("a2_cycle", json.dumps(info, separators=(",", ":")), flush=True)
            return (info["final"],)
        info = json.loads("{" + result.split("layered_brush {", 1)[1].splitlines()[0])
        assert len(info["samples"]) >= 1
        if env.get("MD_TEST_SERIAL_TRUTH"):
            expected = (seed / "serial").read_text().split()
            history, verify_us = result.split("history_check ", 1)[1].splitlines()[0].split()
            if [info["painted"], info["progress"], history] != expected:
                raise RuntimeError(f"ordinary point replay or history mismatch in {case} {seq}")
            assert len(info["samples"]) * 2 == len(info["switch_us"])
            info.update(history_verified=True, history_verify_us=int(verify_us))
            print("serial_exact", case, seq, len(info["samples"]), len(info["switch_us"]), flush=True)
            scans = int(result.split("writer_scans ", 1)[1].splitlines()[0])
            info.update(writer_scans=scans)
            if "writer_restarts " in result:
                restarts = int(result.split("writer_restarts ", 1)[1].splitlines()[0])
                info.update(scratch_restarts=restarts)
                print("scratch_restarts", label, case, seq, restarts, flush=True)
            print("scratch_scans", label, case, seq, scans, flush=True)
        if env.get("MD_TEST_PACED_PAINT"):
            timed = json.loads("{" + result.split("paced_paint {", 1)[1].splitlines()[0])
            assert (timed["input_hz"], timed["frame_hz"]) == (240, 120)
            assert timed["n"] == len(info["samples"]) == 5
            assert timed["events"] == 33 * timed["n"] and timed["cancelled"] == 0
            assert timed["retries"] == result.count("contact_replay_start")
            for name in ("first_motion", "lift"):
                assert len(timed[name + "_us"]) == timed["n"]
                assert timed[name + "_p95_us"] is None
            # Keep contacts requiring page recovery distinct even when
            # the original worker succeeds without a full input replay.
            returns = [list(map(int, line.split("page_return ", 1)[1].split()))
                       for line in result.splitlines() if "page_return " in line]
            assert all(len(x) == 3 and x[2] in (0, 1) for x in returns)
            assert len({x[0] for x in returns}) == len(returns)
            timed.update(rev=label, seq=seq, process_limit_mib=limit, peak_kib=usage.ru_maxrss,
                         page_returns=returns)
            print("a2_paced", json.dumps(timed, separators=(",", ":")), flush=True)
        info.update(rev=label, seq=seq, limit_mib=limit, rss_kib=usage.ru_maxrss)
        print("a2_layer", json.dumps(info, separators=(",", ":")), flush=True)
        return tuple(info[k] for k in ("initial", "painted", "progress"))


def main():
    cli = argparse.ArgumentParser()
    cli.add_argument("case", choices=CASES)
    cli.add_argument("--paced", action="store_true")
    cli.add_argument("--scenario", type=int, choices=[1, 2, 3])
    cli.add_argument("--compare", action="store_true")
    cli.add_argument("--parked", action="store_true")
    cli.add_argument("--prefixes", action="store_true")
    cli.add_argument("--proof", action="store_true")
    cli.add_argument("--repark", action="store_true")
    cli.add_argument("--census", action="store_true")
    cli.add_argument("--mapping", action="store_true")
    cli.add_argument("--duet", action="store_true")
    cli.add_argument("--expiry", action="store_true")
    cli.add_argument("--coefficients", action="store_true")
    cli.add_argument("--texture-base", action="store_true")
    cli.add_argument("--locality", action="store_true")
    cli.add_argument("--hour-baseline", action="store_true")
    cli.add_argument("--cycle-cost", action="store_true")
    cli.add_argument("--trace-limit", action="store_true")
    cli.add_argument("--arenas", action="store_true")
    cli.add_argument("--long", action="store_true")
    cli.add_argument("--hour", action="store_true")
    cli.add_argument("--verify-live", action="store_true")
    cli.add_argument("--timed-verification", action="store_true")
    args = cli.parse_args()
    variant = os.environ.get("MD_FOOTPRINT_VARIANT", "normal")
    if variant != "normal":
        assert args.case.startswith("shallow") and args.proof and not args.compare
        print("release_experiment", variant, flush=True)
        from release_probe import configure
        configure(variant)
    with tempfile.TemporaryDirectory() as scratch:
        path = Path(scratch)
        order = ["current"]
        if args.compare:
            base = "987dde0351204d3a8ed8443ccc55defd63cb4b2f"
            if args.case.startswith("overlay"):
                base = "f2632bf9aecfdb8530c7f93220b5952789282230"
            if args.case.startswith("cross"):
                base = "672d8cfc6204609508be50ff96d2853f95851087"
            if args.texture_base:
                assert args.case.startswith("grain")
                base = "061ed6520ca05e0fac20479516715801be2fc8f0"
            recovered = args.case in ("h2", "h4")
            if recovered:
                # The first revision that completed all five 4096px strokes,
                # every undo/redo and a fresh load in the same process.
                base = "6a360c27180a703945c56975f03f46839df096c8"
            if args.case in ("idle8", "idle16"):
                base = "0b4ced8f9f8bd7c178b9e048e6d6f83f4ded7e31"
            if args.case.startswith(("dense","distinct","churn")):
                base = "d68477b23027d56a3445b5111affd99ebdec82ec"
            if args.case.startswith("repeat"):
                base = "876e30f166724099383a841ca8e630f99d666d78"
            if args.locality:
                assert args.case.startswith("churn")
                base = "329c36bec063e7e969eabb37956642ea8fc142ef"
            if args.case.startswith("restore-"):
                base = "f7f2ff1ddd4ded0458eb4272f223d3989befd60e"
            if args.case.startswith("cycle"):
                base = "1b68975f1a8928ee32198a32599d54ff4d7e527c"
            if args.parked:
                assert args.case.startswith("cycle")
                base = "3ceca6e4af6327fea0407903fba475d23caa3203"
            if args.hour_baseline:
                assert args.case.startswith("cycle") and not args.parked
                base = "d0ad7a25c35710c7ac261bcd951f294ea855a659"
            if args.verify_live:
                assert args.case.startswith("restore-")
                base = "1b68975f1a8928ee32198a32599d54ff4d7e527c"
            if args.timed_verification:
                assert args.case.startswith("restore-")
                base = "378e6e9648609ce48c1c4d0784de7acf877d0ce2"
            if args.case.startswith("reclaim"):
                base = "53bb98f32a9524b26f8b9f3e0fe4e88f06bfd261"
            if args.coefficients:
                assert args.case.startswith(("cross", "grain")) or args.case in ("h2", "h4")
                base = "839f5ec132a2066bf78317eaf6ef80e9ad7e0ede"
            if args.prefixes:
                assert args.case.startswith(("head","repeat","overlay")) or args.case in ("h2","h4")
                base = "81d1d7b8766e36c881786adb2a7323ca69730ed9"
            if args.repark:
                assert args.case.startswith(("repeat","restore-")) or args.case in ("h2","h4")
                base = "a0076d2ec7ad6f48334ffae6c5f0a43aa1fb1130"
            if args.duet:
                assert args.case.startswith("repeat") or args.case in ("h2", "h4")
                base = "1f70b03d5ac9333f402892c432fe6b5d95777799"
            prior = path / "prior"
            subprocess.run(["git", "merge-base", "--is-ancestor", base, "HEAD"], check=True)
            subprocess.run(["git", "worktree", "add", "--detach", prior, base], check=True)
            files = ["memory.rs", "memory/complex.rs", "memory/profile.rs"]
            if args.case.startswith("cycle"):
                files.append("memory/sustain.rs")
            for name in files:
                source = Path("crates/studio/src/paint/tests") / name
                (prior / source.parent).mkdir(parents=True, exist_ok=True)
                # Keep the workload identical when building pre-compact APIs.
                text = source.read_text()
                if name == "memory/complex.rs":
                    # This separate real-time mode needs recent worker internals.
                    # Old revisions only run the identical unpaced path below.
                    assert not args.paced and not os.environ.get("MD_TEST_PACED_PAINT")
                    text = text.replace("mod paced;", "")
                    # Additional counters are collected only by proof runs.
                    text = "".join(line for line in text.splitlines(keepends=True)
                                   if "writer_scans " not in line and "writer_restarts " not in line)
                    for start, end, block in [
                        ("    let mut paced = ", "    for (i, name) in names.split", ""),
                        ("        let first_mark = paced.", "        let start = Instant::now();", ""),
                        ("        if let (Some(rows), Some(first_mark)) = ", "            for t in 1..32 {", "        {\n"),
                        ("    if let Some(rows) = paced {", '    eprintln!(\n        "layered_brush ', ""),
                    ]:
                        a = text.index(start)
                        text = text[:a] + block + text[text.index(end, a):]
                    assert "paced::" not in text
                if name == "memory/complex.rs" and "pub fn stroke_refused(" not in (
                        prior / "crates/canvas/src/history.rs").read_text():
                    # Early editors only expose end_at(). The extra replay
                    # check is for current --proof seeds, never comparison
                    # builds. Keep the current refusal check intact.
                    assert not args.proof and not os.environ.get("MD_TEST_SERIAL_TRUTH")
                    text = text.replace("editor.end_at(point(32)) && !editor.stroke_refused()",
                                        "editor.end_at(point(32))")
                if base.startswith("987dde0"):
                    text = text.replace("mds::load_for_editing(", "mds::load_with_limit(")
                    if name in ("memory.rs", "memory/profile.rs"):
                        # The optional quota probe is compiled even when inactive.
                        # All alpha.1 storage variants expose a contiguous row.
                        text = text.replace("let mut buf = [[0; 4]; SIDE];", "")
                        text = text.replace("tile.scan(y * SIDE, &mut buf)", "tile.row(y)")
                if name == "memory.rs" and not args.case.startswith("cycle"):
                    text = text.replace("mod sustain;", "")
                (prior / source).write_text(text)
            prepare(prior, path / "prior.bin")
            order = ["prior", "current", "current", "prior", "current", "prior"]
        # Keep profiling code out of ordinary capped runs, including the
        # repeated acceptance sweep. Only the explicit trace asks the
        # workset crate to count reuse and allocation attempts per read.
        features = "mousedraw-workset/diagnostics,heap-trace" if args.trace_limit else None
        if args.cycle_cost:
            assert args.case.startswith("cycle") and args.long and not args.compare
            assert not args.hour and not args.trace_limit
            features = "save-trace"
            os.environ["MD_TEST_SAVE_COST"] = "1"
        prepare(Path.cwd(), path / "current.bin", features=features)
        failures = []
        if args.trace_limit or variant != "normal":
            assert args.case.startswith("shallow") and not args.compare
            from code_footprint import measure
            measure(path / "current.bin")
        if args.trace_limit:
            os.environ["MD_TEST_SHALLOW_TRACE"] = "1"
            order = ["current", "arena1", "mapped"]
        if args.arenas:
            assert not args.compare and args.case.startswith("churn")
            order = ["arena2", "arena1", "arena1", "arena2", "arena1", "arena2"]
        if args.case.startswith("cycle"):
            os.environ["MD_TEST_CYCLES"] = "120" if args.long else "28" if args.compare else "4"
        if args.hour_baseline:
            assert args.compare and not args.hour and not args.long
            os.environ["MD_TEST_CYCLES"] = "60"
        if args.hour:
            assert args.case.startswith("cycle") and not args.compare
            os.environ.update(MD_TEST_HOUR="1", MD_TEST_CYCLES="16384")
        if args.mapping:
            assert not (args.compare or args.arenas) and args.case in ("h2","h4","repeat4096")
            order = ["normal", "mapped", "mapped", "normal", "mapped", "normal"]
            os.environ["MD_TEST_HISTORY_TRACE"] = "1"
        if args.census:
            os.environ["MD_TEST_CENSUS"] = "1"
        if args.expiry:
            assert not args.compare and (args.case.startswith("repeat") or args.case in ("h2", "h4"))
            os.environ["MD_TEST_RELEASE_IDLE"] = "1"
        if args.proof:
            assert args.case.startswith(("repeat", "shallow")) and not args.compare and not args.mapping
            trials = int(os.environ.get("MD_TIGHT_TRIALS", "6"))
            assert trials in (6, 18, 30)
            assert trials == 6 or (args.scenario and args.case.startswith("shallow"))
            order = ["current"] * trials
            # Compute independent expected image and order on the fixture
            # side only. Timed processes retain the original AS limit.
            os.environ["MD_TEST_SERIAL_TRUTH"] = "1"
        if args.paced:
            assert args.case.startswith("shallow") and args.proof
            os.environ["MD_TEST_PACED_PAINT"] = "1"
        if args.repark or args.duet:
            os.environ["MD_TEST_HISTORY_TRACE"] = "1"
        if args.case in ("idle8", "idle16"):
            os.environ["MD_TEST_PACK"] = "1"
            os.environ["MD_TEST_STANDBY"] = "440"
        if args.case.startswith("reclaim"):
            os.environ["MD_TEST_PACK"] = "1"
            if args.case == "reclaim512":
                os.environ["MD_TEST_FREE"] = "220"
        if args.case.startswith("churn"):
            os.environ["MD_TEST_REOPEN"] = "6"
        if args.case.startswith("overlay"):
            os.environ["MD_TEST_EDIT_BASE"] = "tint" if args.case == "overlay3072" else "rgb"
            os.environ["MD_TEST_BRUSHES"] = {
                "overlay512": "grain", "overlay1024": "mono", "overlay2048": "paper",
                "overlay3072": "multiply", "overlay4096": "color",
            }[args.case]
        if args.case.startswith("head"):
            os.environ["MD_TEST_BRUSHES"] = {
                "head512": "grain", "head1024": "grain", "head2048": "mono",
                "head3072": "paper", "head4096": "grain",
            }[args.case]
        if args.case.startswith("grain"):
            os.environ["MD_TEST_BRUSHES"] = ",".join(["grain"] * 10)
        if args.case in STREAKS:
            assert args.paced and args.proof and not args.compare
            os.environ["MD_TEST_BRUSHES"] = STREAKS[args.case][1]
        if args.case.startswith("quota"):
            os.environ["MD_TEST_SCRATCH_TRACE"] = "1"
        if args.case.startswith(("repeat", "quota")):
            os.environ["MD_TEST_BRUSHES"] = "grain,paper,mono,color,multiply,grain,color,mono,paper,multiply,mono,grain"
        if args.case.startswith("distinct") or args.case in ("churn512", "churn3072", "repeat3072"):
            os.environ["MD_TEST_UNIQUE_PLANES"] = "1"
        if args.case == "burst" or args.case.startswith(("stack", "restore-", "dense", "distinct", "churn", "repeat", "quota")):
            os.environ["MD_TEST_BURST"] = "1"
        if args.scenario and (not args.case.startswith("shallow") or args.scenario > len(CASES[args.case])):
            raise ValueError("invalid scenario for this tier")
        for ix, case in enumerate(CASES[args.case]):
            if args.scenario and args.scenario != ix + 1:
                continue
            if args.case.startswith("shallow"):
                os.environ.update(MD_TEST_FREE=str(case[1]), MD_TEST_BURST="1", MD_TEST_RECOVERY_COUNTS="1")
            # Keep the 5-contact, all-history stress separate. The unmodified
            # release cannot spill the 4,096px series within its restore cap.
            single = args.case.startswith("cross") or (args.case == "wide" and case[5] == 4096)
            seed = path / f"generated-{ix}"
            first = None
            for seq, label in enumerate(order):
                binary = "current" if args.arenas or args.mapping or args.trace_limit else label
                digests = run(path / (binary + ".bin"), label, case, seq, seed, single)
                if not digests:
                    failures.append([case, label, seq])
                    continue
                if first is None:
                    first = digests
                if digests != first:
                    raise RuntimeError(f"pixel or history mismatch in {case} {label} {seq}")
        if failures:
            raise RuntimeError(f"unsuccessful processes: {failures}")


if __name__ == "__main__":
    main()
