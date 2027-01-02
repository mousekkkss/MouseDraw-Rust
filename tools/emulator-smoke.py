"""Run the independent preview on one disposable, workflow-owned Android AVD.

No arguments, external device discovery or log dumps. On failure the runner
may retain one image of the synthetic preview or its own application dialog.
"""

from __future__ import annotations

import base64
import binascii
import os
import re
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

INSTANCE = os.environ.get("ORG_GRADLE_PROJECT_previewInstance", "")
if INSTANCE and not re.fullmatch(r"[1-9][0-9]{3,19}", INSTANCE):
    raise SystemExit("Invalid standalone preview identifier")
APP = "studio.mousedraw.rust.preview" + (".r" + INSTANCE if INSTANCE else "")
ACTIVITY = f"{APP}/studio.mousedraw.rust.StudioActivity"
RUNNER = f"{APP}.smoke/studio.mousedraw.rust.smoke.PreviewSmoke"
IMAGE = "system-images;android-35;default;x86_64"
AVD = "md_clean_preview"
PORT = "5578"
SAVE_CHECKS = (
    "started", "gallery", "canvas", "ink", "portrait", "landscape",
    "background", "foreground", "baseline", "redraw", "save", "suspend",
    "checkpoint", "settings", "alive",
)
READ_CHECKS = ("started", "gallery", "reopen", "latest", "alive")
CONTINUE_CHECKS = (*READ_CHECKS[:-1], "fourth", "library", "settled", "alive")
VERIFY_CHECKS = (
    "started", "gallery", "warm", "reopen", "latest", "allfour", "fullscreen", "windowed",
    "pick_preview", "pick_return", "finger_late", "finger_release", "pick_paper", "pick_ink",
    "reuse_preview", "reuse_cancel", "reuse_late", "reuse_ink",
    "repeat_ink", "repeat_cancel", "settled",
    "cache_identity", "cache_release", "cache_preserve", "alive",
)
OUT = Path("out/emulator-smoke")
SUMMARY: list[str] = []
METRICS = {
    "last_levels", "last_paper", "last_red", "last_bands", "last_width", "last_height",
    "last_pauses", "last_resumes", "last_instances", "last_surface", "last_capture",
    "last_upper", "last_middle", "last_lower", "last_added", "last_lines",
    "last_disc_red", "last_disc_paper", "last_ring_red", "last_probe_paper", "last_probe_ink",
}
SURFACES = {
    "0": "no callback", "1": "no view", "2": "focus elsewhere", "3": "hidden",
    "4": "invalid holder", "5": "wrong orientation or bounds", "10": "pixel copy succeeded",
    "11": "copy error", "12": "copy timeout", "13": "no submitted frame",
    "14": "invalid source", "15": "invalid destination", "20": "copy unavailable",
}


class Failed(Exception):
    """A fixed diagnostic label, never raw device command output."""


def report(label: str) -> None:
    print(label, flush=True)
    SUMMARY.append(label)
    with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf8") as summary:
        summary.write(f"- {label}\n")


def failure_frame(output: str) -> None:
    # Only the instrumented app can produce this bounded status field.
    # Never ask adb for display screenshots, files, application state or logs.
    parts = re.findall(r"(?m)^INSTRUMENTATION_STATUS: mdSmokeFrame=([A-Za-z0-9+/=]{1,16384})\r?$", output)
    if not parts or len(parts) > 43:
        return
    try:
        png = base64.b64decode("".join(parts), validate=True)
    except binascii.Error:
        return
    if (len(png) > 512 * 1024 or not png.startswith(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR")
            or not png.endswith(b"\x00\x00\x00\x00IEND\xaeB\x60\x82")):
        return
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "failure.png").write_bytes(png)


def run(label: str, *args: str | Path, timeout: int = 40,
        stdin: str | None = None, required: bool = True) -> str:
    try:
        proc = subprocess.run(
            args, input=stdin, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            encoding="utf-8", errors="replace", timeout=timeout, check=False,
        )
    except (subprocess.TimeoutExpired, OSError):
        raise Failed(f"{label} unavailable or timed out") from None
    if required and proc.returncode:
        raise Failed(f"{label} failed with exit code {proc.returncode}")
    return proc.stdout.strip()


def previews(sdk: Path) -> tuple[Path, Path]:
    out = Path("android/app/build/outputs/apk")
    app = out / "preview/release/app-preview-release.apk"
    tests = list((out / "androidTest/preview/release").glob("*.apk"))
    if not app.is_file() or len(tests) != 1:
        raise Failed("Missing preview or isolated instrumentation APK")
    with zipfile.ZipFile(app) as apk:
        entries = [path for path in apk.namelist() if path.startswith("lib/") and path.endswith(".so")]
        if entries != ["lib/x86_64/libmousedraw_android.so"]:
            raise Failed("Expected only the x86_64 preview renderer")
    aapt = sdk / "build-tools/36.0.0/aapt"
    for apk, package in ((app, APP), (tests[0], APP + ".smoke")):
        meta = run("APK inspection", aapt, "dump", "badging", apk)
        if not any(line.startswith(f"package: name='{package}' ") for line in meta.splitlines()):
            raise Failed("Unexpected preview package identity")
    return app, tests[0]


class Emulator:
    def __init__(self, sdk: Path, process: subprocess.Popen):
        self.process = process
        self.adb = sdk / "platform-tools/adb"

    def command(self, *args: str | Path, **options) -> str:
        if self.process.poll() is not None:
            raise Failed("Emulator stopped unexpectedly")
        return run("Emulator " + str(args[0]), self.adb, "-s", f"emulator-{PORT}", *args, **options)

    def boot(self) -> None:
        deadline = time.monotonic() + 210
        while time.monotonic() < deadline:
            ready = self.command("shell", "getprop", "sys.boot_completed", required=False, timeout=15)
            if ready == "1":
                break
            time.sleep(2)
        else:
            raise Failed("Boot deadline exceeded")
        if (self.command("shell", "getprop", "ro.boot.qemu") != "1"
                and self.command("shell", "getprop", "ro.kernel.qemu") != "1"):
            raise Failed("Expected an Android emulator")
        if self.command("shell", "getprop", "ro.product.cpu.abi") != "x86_64":
            raise Failed("Incorrect test ABI")
        if self.command("shell", "getprop", "ro.build.version.sdk") != "35":
            raise Failed("Incorrect test SDK")
        # A requested heap size does not establish the resulting Android RAM.
        mem = self.command("shell", "cat", "/proc/meminfo")
        total = re.search(r"(?m)^MemTotal:\s+(\d+) kB", mem)
        available = re.search(r"(?m)^MemAvailable:\s+(\d+) kB", mem)
        if not total or not available:
            raise Failed("Cannot measure AVD memory")
        report(f"avd_ram total_kib={total.group(1)} available_kib={available.group(1)}")
        self.command("shell", "wm", "size", "800x1280")
        self.command("shell", "wm", "density", "160")
        self.command("shell", "input", "keyevent", "KEYCODE_WAKEUP")
        self.command("shell", "wm", "dismiss-keyguard")
        self.command("shell", "wm", "user-rotation", "lock", "1")
        time.sleep(1)
        report("Clean API 35 x86_64 emulator ready with KVM and SwiftShader")

    def app_errors(self, pid: str) -> None:
        # Scope native failures to the app PID and ANRs to this exact package.
        # Neither log is printed, written to a file, or added to the summary.
        if not re.fullmatch(r"[1-9][0-9]{0,8}", pid):
            raise Failed("Invalid preview process identifier")
        lines = self.command("logcat", "-d", "--pid", pid, "-b", "main", "-b", "crash")
        for marker in ("FATAL EXCEPTION", "Fatal signal", "JNI DETECTED ERROR",
                       "panicked at", "wgpu error:", "Validation Error", "UnsatisfiedLinkError"):
            if marker in lines:
                raise Failed("Application error marker " + marker)
        system = self.command("logcat", "-d", "-b", "system", "ActivityManager:E", "*:S")
        if f"ANR in {APP}" in system:
            raise Failed("Application not responding")

    def document_locks(self) -> None:
        # An Android test executable uses the same MDS and journal writers as
        # the APK. The shell sandbox needs no access to app-private storage.
        binary = Path("out/emulator-tests/lock-checks")
        if not binary.is_file() or binary.resolve() != Path.cwd() / binary:
            raise Failed("Missing isolated document lock test")
        with binary.open("rb") as stream:
            header = stream.read(20)
        if not (header.startswith(b"\x7fELF\x02\x01") and header[16:20] == b"\x03\x00\x3e\x00"):
            raise Failed("Expected a position-independent x86_64 test executable")
        report("Verifying document and recovery locks on the disposable Android filesystem")
        target = "/data/local/tmp/md-lock-checks"
        test = "tests::a_contended_saved_document_and_journal_accept_the_same_revision_after_release"
        self.command("push", binary, target)
        self.command("shell", "chmod", "700", target)
        output = self.command("shell", "env", "TMPDIR=/data/local/tmp", target, "--exact", test,
                              "--test-threads=1", "--format", "pretty", "--color", "never",
                              required=False)
        if (f"test {test} ... ok" not in output or
                "test result: ok. 1 passed; 0 failed;" not in output):
            source = re.search(r"crates/mds/src/tests\.rs:(\d{1,6}):", output)
            if source:
                report(f"Document lock assertion at synthetic test line {source[1]}")
            if "CANNOT LINK EXECUTABLE" in output:
                report("Android could not link the lock test executable")
            raise Failed("Document lock conflict and retry checkpoints did not pass")
        report("Document and recovery writes refused contention, then retried without losing pixels")

    def instrument(self, phase: str) -> str:
        expected, description = {
            "save": (SAVE_CHECKS, "Creating a synthetic document"),
            "read": (READ_CHECKS, "Reopening the synthetic document in a different process"),
            "continue": (CONTINUE_CHECKS, "Reopening, drawing a fourth stroke and returning to the gallery"),
            "verify": (VERIFY_CHECKS, "Checking keyboard reopen, ink, fullscreen, pickup, pen ID reuse and cache ownership"),
        }[phase]
        report(description)
        output = self.command("shell", "am", "instrument", "-w", "-r", "--no-window-animation",
                              "-e", "mdPhase", phase, RUNNER, timeout=210, required=False)
        checks = re.findall(r"(?m)^INSTRUMENTATION_STATUS: mdSmoke=([a-z_]{1,36})\.(\d{1,9})\s*$", output)
        for label, value in checks:
            if label == "checkpoint":
                note = {"1": "grew", "2": "unchanged", "3": "shorter"}.get(value, "unknown")
                report(f"Project length {note} before restart, checking the rendered content")
            elif label in expected and label not in ("started", "alive"):
                report(f"{label} checkpoint {value}")
            elif label == "last_surface":
                report(f"Surface {value} — {SURFACES.get(value, 'unknown')}")
            elif label in METRICS:
                report(f"{label} {value}")
            elif label.startswith("failed_") and label[7:] in (*expected, "startup"):
                report(f"Failure in {label[7:]} at instrumentation line {value}")
        if any(label.startswith("failed_") for label, _ in checks):
            failure_frame(output)
        if checks and checks[0][0] == "started":
            self.app_errors(checks[0][1])
        if (tuple(label for label, _ in checks) != expected
                or checks[0][1] != checks[-1][1]
                or "INSTRUMENTATION_RESULT: mdSmokeResult=passed" not in output
                or "INSTRUMENTATION_CODE: -1" not in output
                or "INSTRUMENTATION_FAILED" in output):
            raise Failed("Missing or unsuccessful native checkpoints")
        return checks[0][1]

    def open_traces(self):
        pids = set()
        # Each activation must pass by itself, even on a cold process.
        # The sequence aborts at its first failure. Never retry an open.
        interleave = os.environ.get("MD_OPEN_STRESS") == "thumbnail"
        repeats = 12 if os.environ.get("MD_OPEN_STRESS") == "1" else 1
        gates = ["hold", "ready", "ready", "hold"] * 2 if interleave else ["normal"] * repeats
        for phase, gate in [("open_tap", "normal")] + [("open_key", g) for g in gates]:
            self.command("shell", "am", "force-stop", APP)
            output = self.command("shell", "am", "instrument", "-w", "-r", "--no-window-animation",
                                  "-e", "mdPhase", phase, "-e", "mdThumb", gate, RUNNER, timeout=330, required=False)
            checks = re.findall(r"(?m)^INSTRUMENTATION_STATUS: mdSmoke=([a-z_]{1,36})\.(\d{1,9})\s*$", output)
            times = {k: int(v) for k, v in checks if k not in ("started", "alive")}
            report(f"layered_open {phase} {times}")
            if ("INSTRUMENTATION_RESULT: mdSmokeResult=passed" not in output
                    or "INSTRUMENTATION_CODE: -1" not in output or not checks
                    or checks[0][0] != "started" or checks[-1][0] != "alive"
                    or checks[0][1] != checks[-1][1] or checks[0][1] in pids):
                raise Failed("Single activation on the generated project failed")
            if gate == "hold":
                if ("trace_thumb_timeout" in times or not
                        times["trace_thumb_hold"] <= times["trace_key_received"] <= times["trace_enter"] <= times["trace_activate"]):
                    raise Failed("Enter did not interrupt a pending thumbnail")
            if gate == "ready" and times["trace_thumb_ready"] > times["trace_key_received"]:
                raise Failed("Expected a completed thumbnail before Enter")
            if phase == "open_key" and times.get("trace_enter", 0) <= 0:
                raise Failed("Expected exactly one gallery Enter")
            pids.add(checks[0][1])
            self.app_errors(checks[0][1])
            if ceiling := os.environ.get("MD_OPEN_TEST_TIER"):
                if (times.get("trace_app_mib") != int(ceiling)
                        or not 0 <= times["trace_free_mib"] <= int(ceiling) * 2 // 3):
                    raise Failed("Expected an explicitly limited app tier on a larger guest")
            keys = ["activate", "admit", "read", "decoded", "adopt", "installed", "presented"]
            frame = ("installed", "widgets", "view_ready", "textures", "tessellated", "refined",
                     "buffers", "encoded", "enqueued", "submitted", "presented")
            stamps = [times["trace_" + k] for k in frame]
            if stamps != sorted(stamps) or times["good_reads"] < 1:
                raise Failed("Invalid single-frame timestamps")
            stages = [times["trace_" + k] for k in keys]
            keys = (["original", "painted", "undone", "redone", "saved", "verified_save"]
                    if phase == "open_tap" else ["verified_reopen"])
            stages += [times["trace_" + k] for k in keys]
            if phase == "open_tap" and times.get("contacts") != 24:
                raise Failed("Expected 24 pressure-varying test strokes")
            if stages != sorted(stages):
                raise Failed("Invalid gallery milestone order")
            report(f"Single activation passed {phase}, activate-to-submit {stages[6]-stages[0]} us, "
                   f"read and validate {stages[3]-stages[2]} us")

    def exercise(self, app: Path, tests: Path) -> None:
        for apk in (app, tests):
            if "Success" not in self.command("install", "-t", "--no-streaming", apk, timeout=70):
                raise Failed("Preview installation failed")
        if os.environ.get("MD_OPEN_EDGE"):
            return self.open_traces()
        writer = self.instrument("save")
        report("The same preview process completed all drawing and pause checkpoints")

        # Android may terminate a process when instrumentation finishes.
        # Confirm an independent ordinary launcher start remains alive too.
        self.command("shell", "am", "force-stop", APP)
        launch = self.command("shell", "am", "start", "-W", "-n", ACTIVITY)
        if "Status: ok" not in launch:
            raise Failed("Uninstrumented launch failed")
        initial = self.command("shell", "pidof", APP)
        time.sleep(4)
        if initial == writer or initial != self.command("shell", "pidof", APP):
            raise Failed("Uninstrumented preview restarted")
        self.app_errors(initial)
        report("Uninstrumented launch stayed alive without app crash or ANR markers")

        # Do not reinstall or clear the app. The next instrumented process
        # must choose its one fresh project from disk through the real gallery.
        self.command("shell", "am", "force-stop", APP)
        extended = os.environ.get("MOUSEDRAW_EXTENDED_TEST") in ("true", "1")
        reader = self.instrument("continue" if extended else "read")
        if reader in (writer, initial):
            raise Failed("The saved document check did not use a new process")
        report("All three synthetic strokes survived the process restart")
        if extended:
            self.command("shell", "am", "force-stop", APP)
            final = self.instrument("verify")
            if final in (reader, writer, initial):
                raise Failed("The continuation check did not use a new process")
            report("The single original project retained four strokes without an active recovery copy")


def main() -> None:
    # Never enumerate devices or accept a serial/path from a caller. This tool
    # has no local mode and runs only inside the manually dispatched job.
    env = os.environ
    if (env.get("GITHUB_ACTIONS") != "true" or env.get("GITHUB_EVENT_NAME") != "workflow_dispatch"
            or env.get("RUNNER_OS") != "Linux" or env.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or env.get("SYSTEM_IMAGE") != IMAGE or not env.get("GITHUB_STEP_SUMMARY")):
        raise SystemExit("Only the hosted Android emulator workflow may run this test")
    sdk = Path(env["ANDROID_HOME"])
    trial = env.get("MOUSEDRAW_OFFLINE_TRIAL") == "1"
    pair = env.get("MD_CI_AVD_PAIR") == "1"
    if pair:
        test_dir = Path("out/emulator-tests")
    elif trial:
        import offline_trial
        app = offline_trial.inspect_apk("x86_64")
    else:
        app, tests = previews(sdk)
    with tempfile.TemporaryDirectory(dir=env["RUNNER_TEMP"], prefix="md-avd-") as temp:
        env["ANDROID_AVD_HOME"] = temp
        manager = sdk / "cmdline-tools/latest/bin/avdmanager"
        run("AVD creation", manager, "create", "avd", "-n", AVD, "-k", IMAGE, "-d", "pixel_4",
            stdin="no\n", timeout=60)
        run("ADB server", sdk / "platform-tools/adb", "start-server")
        mb = env.get("MD_OPEN_MEMORY") or ("4096" if trial else "3072")
        if mb not in ("1536", "2048", "2560", "3072", "4096"):
            raise Failed("Unsupported AVD memory")
        report(f"Requested AVD RAM {mb} MiB")
        args = [
            sdk / "emulator/emulator", "-avd", AVD, "-port", PORT, "-accel", "on",
            "-cores", "2", "-memory", mb, "-gpu", "swiftshader", "-no-window",
            "-no-audio", "-no-boot-anim", "-no-snapshot", "-wipe-data", "-no-metrics",
            "-camera-back", "none", "-camera-front", "none",
        ]
        with subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.STDOUT) as process:
            try:
                emulator = Emulator(sdk, process)
                emulator.boot()
                if pair:
                    remote = "/data/local/tmp/md-lan-checks"
                    emulator.command("push", test_dir / "x86_64-linux-android", remote, timeout=90)
                    emulator.command("shell", "chmod", "700", remote)
                    report("Pairing independent desktops and Android replica over AVD reverse loopback")
                    host = test_dir / "x86_64-unknown-linux-gnu"
                    output = run("Two native peers", host, "lan::tests::process::separate_host",
                                 "--exact", "--ignored", "--nocapture", timeout=200, required=False)
                    results = re.findall(r"lan_process avd=true initial=\d+ sent=\d+ received=\d+ resume_us=\d+", output)
                    if len(results) != 1 or "test result: ok. 1 passed" not in output:
                        for detail in re.findall(r"(?:panicked at [\w/.-]+:\d+:\d+|online=\d+, rev=\d+, pending=\d+, conflict=\w+|CANNOT LINK EXECUTABLE)", output):
                            report(detail)
                        raise Failed("Native desktop to Android handoff did not converge")
                    report(results[0])
                    return
                if env.get("MOUSEDRAW_LOCK_TEST") == "1":
                    emulator.document_locks()
                if trial:
                    offline_trial.exercise(emulator, app, report, Failed)
                else:
                    emulator.exercise(app, tests)
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=15)
                    except subprocess.TimeoutExpired:
                        process.kill()


if __name__ == "__main__":
    try:
        main()
    except Failed as error:
        report(f"Failed — {error}")
        OUT.mkdir(parents=True, exist_ok=True)
        (OUT / "status.txt").write_text("\n".join(SUMMARY) + "\n", encoding="utf-8")
        sys.exit(1)
