"""Inspect only cloud-built trial packages and generate disposable AVD inputs.

No serial, external file, preset directory or arbitrary input is accepted.
The only Android connection belongs to emulator-smoke after its QEMU checks.
"""
import base64
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import struct
import zlib
import sys
import time
import zipfile

from release_android import certificate, sdk
from release_common import require

PACKAGE = "studio.mousedraw.rust.preview.dev"
ACTIVITY = PACKAGE + "/studio.mousedraw.rust.StudioActivity"
APK = Path("android/app/build/outputs/apk/preview/debug/app-preview-debug.apk")


def inspect_apk(abi):
    require(os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and os.environ.get("GITHUB_EVENT_NAME") == "workflow_dispatch"
            and os.environ.get("GITHUB_REF") in ("refs/heads/main", "refs/heads/codex/alpha2-performance"),
            "Use the manual hosted workflow")
    require(abi in ("arm64-v8a", "x86_64") and APK.is_file() and not APK.is_symlink(), "Trial APK missing")
    with zipfile.ZipFile(APK) as package:
        names = package.namelist()
        require(len(names) == len(set(names)), "Repeated APK entry")
        allowed = [f"lib/{abi}/libmousedraw_android.so"]
        if os.environ.get("MD_PAIRED_TRIAL") == "1":
            allowed.append(f"lib/{abi}/libmousedraw_reference.so")
        require(sorted(p for p in names if p.endswith(".so")) == allowed,
                "Unexpected trial renderer")
        require(not any(p.lower().endswith((".prbr", ".przp", ".abr", ".mds", ".mdbrush"))
                        for p in names), "Unexpected application content")
    badging = sdk("aapt", "dump", "badging", APK)
    require(f"package: name='{PACKAGE}' " in badging and "application-debuggable" in badging,
            "Expected the separate debuggable trial")
    require("application-label:'MouseDraw Offline Trial'" in badging, "Incorrect label")
    require(not re.search(r"(?m)^uses-permission", badging), "The offline trial must request no permissions")
    tree = sdk("aapt", "dump", "xmltree", APK, "AndroidManifest.xml")
    for flag in ("allowBackup", "fullBackupContent"):
        require(re.search(rf"android:{flag}\([^)]+\)=\(type 0x12\)0x0\b", tree),
                f"Missing disabled {flag}")
    require("android.permission." not in tree, "Unexpected Android permission")
    sdk("zipalign", "-c", "-P", "16", "4", APK)
    certificate(sdk("apksigner", "verify", "--verbose", "--print-certs", APK), preview=True)
    print(f"Verified {abi} offline preview, no permissions, backups disabled, separate package")
    return APK


def alpha_bitmap(seed):
    """Generate a non-uniform RGBA16 texture with no external source."""
    def chunk(kind, contents):
        return (struct.pack(">I", len(contents)) + kind + contents
                + struct.pack(">I", zlib.crc32(kind + contents)))

    rows = bytearray()
    for y in range(13):
        rows.append(0)
        for x in range(17):
            value = (x * 1349 + y * 4237 + seed * 1379) % 54000 + 1024
            rows.extend(struct.pack(">4H", 65535, 65535, 65535, value))
    head = struct.pack(">IIBBBBB", 17, 13, 16, 6, 0, 0, 0)
    return (bytes.fromhex("89504e470d0a1a0a") + chunk(b"IHDR", head)
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def fixture(index):
    props = {
        "display-name": "Synthetic input " + str(index),
        "head-properties": {"spacing": 0.11, "softness": 0.32 * (index % 3), "flow": 0.77},
        "stroke-properties": {"paint-size": 28 + (index * 19) % 104, "size-maximum": 1},
        "source-properties": {}, "dynamics-properties": {},
    }
    if index % 8 == 1:
        # Built-in Android resource identifiers never resolve to archive files.
        props["source-properties"]["head"] = "org.example.studio:drawable/head_copic_flat"
        props["source-properties"]["stroke texture"] = "org.example.studio:raw/texture_4"
    if index % 2:
        props["jitter-properties"] = {"angle": 0.2, "scatter": 0.17, "size": 0.18}
    if index & 2:
        props["source-properties"]["custom-head"] = "tip.png"
    if index & 4:
        props["source-properties"]["custom-stroke texture"] = "texture.png"
        props["texture-properties"] = {"pressure": 0.55, "stretch": 1.7}
    if index >= 8:
        props["head-properties"]["spacing"] = 0.08 + (index % 7) * 0.016
        props["head-properties"]["flow"] = 0.25 + (index % 6) * 0.12
    stream = io.BytesIO()
    with zipfile.ZipFile(stream, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("properties.json", json.dumps(props))
        if index & 2:
            archive.writestr("tip.png", alpha_bitmap(index))
        if index & 4:
            archive.writestr("texture.png", alpha_bitmap(index + 7))
    return base64.b64encode(stream.getvalue()).decode("ascii")


def exercise(emulator, apk, report, failed):
    command = emulator.command
    if command("shell", "getprop", "ro.product.cpu.abi") != "x86_64" or apk != APK:
        raise failed("The synthetic trial requires the disposable x86_64 emulator")
    if "Success" not in command("install", "-t", "--no-streaming", apk, timeout=70):
        raise failed("Trial installation failed")
    paired = os.environ.get("MD_PAIRED_TRIAL") == "1"
    if paired:
        if os.environ.get("MOUSEDRAW_LAYER_TRIAL") != "1":
            raise failed("Paired mode is for generated layers only")
        expected = playback(emulator, report, failed, True)
        command("shell", "am", "force-stop", PACKAGE)
        command("shell", "run-as", PACKAGE, "mv", "files/bench", "files/completed-reference")
        command("shell", "input", "keyevent", "KEYCODE_HOME")
    actual = playback(emulator, report, failed, False)
    if paired:
        if not expected[0] or expected[0] != actual[0]:
            raise failed("Generated pen trajectories differ between engines")
        if not expected[1] or expected[1] != actual[1]:
            mismatch = [depth for depth, a, b in zip((8, 16), expected[1], actual[1]) if a != b]
            raise failed(f"Generated reference and candidate document contents differ at {mismatch}")
        report("Both isolated engines matched after every generated sheet")


def playback(emulator, report, failed, reference):
    command = emulator.command
    report("Engine reference" if reference else "Engine current")
    # QEMU reports boot completion before rotation, launcher and early
    # memory reclaim have settled. Do not arm a one-shot run during setup.
    deadline = time.monotonic() + 75
    consecutive = 0
    while time.monotonic() < deadline:
        memory = command("shell", "cat", "/proc/meminfo")
        available = re.search(r"(?m)^MemAvailable:\s+(\d+)", memory)
        state = command("shell", "dumpsys", "power")
        focus = command("shell", "dumpsys window | grep mCurrentFocus", required=False)
        stable = (available and int(available[1]) >= 786432 and "mWakefulness=Awake" in state
                  and re.search(r"mCurrentFocus=.*(?:[Ll]auncher|[Hh]ome)", focus))
        consecutive = consecutive + 1 if stable else 0
        if consecutive >= 3:
            break
        time.sleep(1)
    else:
        raise failed("Emulator did not reach a stable launcher")
    private = f"run-as {PACKAGE} "
    command("shell", private + "mkdir -p files/bench")
    layered = os.environ.get("MOUSEDRAW_LAYER_TRIAL") == "1"
    extended = os.environ.get("MOUSEDRAW_ALL_PRESETS") == "1"
    count = (8 if extended else 2) if layered else (64 if extended else 2)
    if layered:
        command("shell", "-T", private + "sh -c 'cat > files/bench/scenario'", stdin="layers\n")
        if reference:
            command("shell", private + "touch files/bench/reference")
    for index in range(0 if layered else count):
        payload = fixture(index)
        command("shell", "-T", private + f"sh -c 'base64 -d > files/bench/{index:03}.prbr'",
                stdin=payload + "\n")
    command("shell", "-T", private + "sh -c 'cat > files/bench/ready'", stdin=f"{count}\n")
    if "Status: ok" not in command("shell", "am", "start", "-W", "-n", ACTIVITY):
        raise failed("Trial failed to launch")
    pid = command("shell", "pidof", PACKAGE)
    deadline = time.monotonic() + 690
    while time.monotonic() < deadline:
        if command("shell", "pidof", PACKAGE, required=False) != pid:
            raise failed("Trial process exited or restarted")
        raw = command("shell", private + "cat files/bench/result.json", required=False)
        if raw.startswith("{"):
            break
        time.sleep(1)
    else:
        emulator.app_errors(pid)
        raise failed("Trial did not finish")
    emulator.app_errors(pid)
    data = json.loads(raw)
    if data.get("reference_engine") is not reference:
        raise failed("The wrong trial engine was loaded")
    counts = data["counts"]
    status = data.get("status", "")
    if not re.fullmatch("[a-z]{1,18}", status):
        raise failed("Invalid trial status")
    report(f"Trial {status}, {int(counts['commits'])} commits, {int(counts['pages'])} verified pages")
    expected_commits = 2 * (count + 8)
    if (data["schema"] != 3 or status != "ok" or counts["imported"] != 2 * count
            or any(len(data[k]) != 2 for k in ("imports", "controls", "navigation", "interface"))
            or counts["gesture_pairs"] != 100 or counts["layer_taps"] != 24
            or counts["dial_frames"] != 38 or counts["pick_frames"] != 38
            or counts["changed_imported"] != 2 * count or counts["rejected"] != 0
            or counts["controls"] != 16 or counts["commits"] != expected_commits
            or counts["samples"] != 41 * expected_commits or counts["undo_redo"] != 2 or counts["pages"] <= 0
            or data["physical_pen"] or data["optical_latency"]):
        fields = ("imported", "changed_imported", "rejected", "samples", "controls", "undo_redo", "gesture_pairs")
        report("Generated playback counters " + " ".join(f"{k}={int(counts[k])}" for k in fields))
        raise failed("Trial outcome mismatch")
    for sheet, expected in ([(s, 8) for s in data["controls"]] + [(s, count) for s in data["imports"]]
                            + [(s, 0) for s in data["navigation"] + data["interface"]]):
        agg = sheet["aggregate"]
        pen = agg["lanes"][0]
        if (sheet["origin"] != "synthetic_pen_in_application" or pen["strokes"] != expected
                or pen["lifts"] != expected or pen["cancelled"] or agg["operations"]["schedule_error"]
                or agg["frames"]["all"]["n"] == 0):
            raise failed("Foreground observations incomplete")
    for session in data["interface"]:
        op = session["aggregate"]["operations"]
        if op["layer_activate"]["n"] != 12 or op["layer_projection"]["n"] != 12:
            raise failed("Layer activation did not reach a presented frame")
    report("Both touch layouts passed 24 layer taps, 38 diameter and 38 foreground sampling frames")
    report(f"Checked {count} generated presets per depth and {41 * expected_commits} input samples")
    if bool(data.get("layered_synthetic")) != layered:
        raise failed("Unexpected synthetic scenario")
    if layered:
        if counts["sheet_layers"] != [48, 128] or counts["mask_layers"] != [10, 26]:
            raise failed("Incorrect mask or layer count")
        if not all(counts["reload_us"]):
            raise failed("Both project reloads must be measured")
        report("4K/48 and 8K/128 generated workflows passed exact MDS reload")
        for key in ("initial_ready_ms", "save_wait_ms", "reload_us", "gpu_peak_bytes",
                    "max_upload_bytes", "peak_backlog"):
            report(f"layer_trial {key}={counts[key]}")
        for phase in ("controls", "imports", "navigation", "interface"):
            for i, item in enumerate(data[phase]):
                agg = item["aggregate"]
                frames = agg["frames"]
                intervals = max(frames["interactive"], key=lambda x: x["interval"]["n"])
                n = intervals["interval"]["n"]
                hz = n * 1e6 / max(1, intervals["interval_sum_us"])
                # Only aggregate timings from the generated AVD session.
                # These intervals overlap and must not be summed to
                # estimate a frame or touch-to-screen latency.
                lanes = agg["lanes"][0]
                metrics = {k: lanes[k]["p95_us"] for k in (
                    "down", "motion", "point_worker", "lift_worker", "lift_projection",
                    "point_dispatch", "point_start", "point_adoption", "batch_queue",
                    "batch_compute", "batch_delivery", "batch_seal_compute", "lift_adoption")}
                for k in ("early_ink", "acquire", "layout", "encode_and_submit", "present"):
                    metrics[k] = frames[k]["p95_us"]
                for k in ("point_worker", "point_adoption", "lift_projection"):
                    metrics[k + "_p99"] = lanes[k]["p99_us"]
                metrics["frame_p50"] = frames["all"]["p50_us"]
                metrics["frame_p99"] = frames["all"]["p99_us"]
                metrics["interval_p99"] = intervals["interval"]["p99_us"]
                metrics["layer_show"] = agg["operations"]["layer_projection"]["p95_us"]
                report("layer_trial " + json.dumps(dict(phase=phase, depth=[8, 16][i],
                       intervals=n, submitted_hz=round(hz, 2), interval_us=intervals["interval"]["p95_us"],
                       frame_us=frames["all"]["p95_us"], **metrics)))
    else:
        report("Both 6K depths passed generated imports, pen contacts, undo, redo and exact MDS reload")
    report("Two-finger pan, rotation and scaling passed without adding a stroke or changing revision")
    return counts.get("generated_paths"), counts.get("generated")


if __name__ == "__main__":
    if sys.argv[1:] == ["generated-stream"]:
        for index in range(64):
            record = base64.b64decode(fixture(index))
            sys.stdout.buffer.write(struct.pack("<I", len(record)))
            sys.stdout.buffer.write(record)
    elif sys.argv[1:] == ["x86_64"]:
        inspect_apk("x86_64")
    elif len(sys.argv) == 1:
        apk = inspect_apk("arm64-v8a")
        folder = Path("out/trial")
        folder.mkdir(parents=True)
        dest = folder / "MouseDraw-Offline-Trial.apk"
        shutil.copyfile(apk, dest)
        with dest.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        (folder / "SHA256SUMS.txt").write_text(f"{digest}  {dest.name}\n", encoding="ascii")
        print("Trial APK sha256", digest)
    else:
        raise SystemExit("Unknown ABI")
