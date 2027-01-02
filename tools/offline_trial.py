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
from typing import NamedTuple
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


def counter(value, label):
    require(type(value) is int and 0 <= value < 1 << 64, f"Invalid {label} counter")
    return value


def surface_breakdown(raw, completed, elapsed):
    require(type(raw) is list and len(raw) == 7, "Missing acquisition breakdown")
    n, *fields = [counter(v, "acquisition") for v in raw]
    require(n == completed and sum(fields[:3]) == elapsed, "Incomplete acquisition timings")
    require(all(peak <= total <= n * peak for peak, total in zip(fields[3:], fields[:3])),
            "Inconsistent acquisition segment")
    names = ("queue", "read", "resume")
    return {key: value for label, total, peak in zip(names, fields[:3], fields[3:])
            for key, value in [(f"acquire_{label}_us", total), (f"acquire_{label}_max_us", peak)]}


def timing(series, label, *, bounded=False):
    """Nearest-rank tails below these counts would just relabel the maximum."""
    n = counter(series["n"], label)
    fields = ("p50_us", "p95_us", "p99_us", "max_us")
    values = [series[k] for k in fields]
    # The application diagnostics store all ranks for a nonempty histogram.
    # Exact playback timings already suppress the tails of short sequences.
    present = []
    thresholds = (1, 20, 100, 1) if bounded else (1, 1, 1, 1)
    for v, minimum in zip(values, thresholds):
        if n >= minimum:
            counter(v, label)
            present.append(v)
        else:
            require(v is None, f"Unexpected {label} timing without enough samples")
    require(present == sorted(present), f"Unordered {label} timings")
    return dict(n=n, p50_us=values[0], p95_us=values[1] if n >= 20 else None,
                p99_us=values[2] if n >= 100 else None, max_us=values[3])


def submission(sheet):
    """Only consecutive interactive presents within the same refresh period count."""
    frames = sheet["aggregate"]["frames"]
    ceilings = sheet["refresh_upper_hz"]
    rates = frames["interactive"]
    require(ceilings == [60, 75, 90, 120, 144, 165, 180, 240, 65535]
            and len(rates) == len(ceilings), "Invalid refresh buckets")
    active = total = elapsed = 0
    buckets = []
    for ceiling, rate in zip(ceilings, rates):
        observed = counter(rate["frames"], "interactive frames")
        interval = timing(rate["interval"], "interactive interval")
        n = interval["n"]
        us = counter(rate["interval_sum_us"], "interactive time")
        require(n <= max(0, observed - 1), "Too many interactive intervals")
        active += observed
        if not n:
            require(us == 0, "Unexpected time without interactive intervals")
            continue
        require(0 < us and interval["max_us"] <= us <= n * interval["max_us"],
                "Invalid interactive interval duration")
        total += n
        elapsed += us
        buckets.append(dict(upper_hz=ceiling, interval_sum_us=us, **interval))
    all_frames = counter(frames["all"]["n"], "all frames")
    require(active <= all_frames, "Too many interactive frames")
    # Durations are additive. Quantiles from distinct histograms are not.
    single = buckets[0] if len(buckets) == 1 else {}
    return dict(all_frames=all_frames, interactive_frames=active, interactive_runs=active - total,
                intervals=total, interval_sum_us=elapsed,
                submitted_hz=round(total * 1_000_000 / elapsed, 2) if total else None,
                interval_us=single.get("p95_us"), interval_p99=single.get("p99_us"),
                interval_scope="none" if not total else "single" if single else "per_refresh_bucket",
                interval_buckets=buckets)


def stroke_window(record, settle, strokes):
    """Serial synthetic Down deadlines through observed idle ticks, in integer us."""
    if "scheduled_stroke_window" not in record:
        return None  # Historical reports only contain ranks.
    window = record["scheduled_stroke_window"]
    require(type(window) is dict and strokes > 0, "Incomplete scheduled stroke window")
    span = counter(window["span_us"], "scheduled stroke span")
    total = counter(window["sum_us"], "scheduled stroke sum")
    # Each stroke has 40 scheduled intervals plus the measured Up-to-idle wait.
    waits = total - strokes * 40 * 4167
    median, peak = settle["p50_us"], settle["max_us"]
    rank = (strokes + 1) // 2
    require(peak + (strokes - rank) * median <= waits <= rank * median + (strokes - rank) * peak
            and total <= span and (strokes != 1 or span == total),
            "Inconsistent scheduled stroke window")
    # Each addend in total was truncated separately. The residual includes
    # the inter-stroke driver work and sub-microsecond rounding per stroke.
    return dict(span_us=span, sum_us=total, gap_residual_us=span - total)


def playback_observations(record, pen, series, strokes, reference):
    """Only phase-wide counts and rank summaries cross the reporting boundary."""
    points = strokes * 41
    row = {k: counter(record[k], k) for k in (
        "samples", "packets", "largest_packet", "lift_eligible", "lift_accepted",
        "history_eligible", "history_accepted")}
    packets, largest = row["packets"], row["largest_packet"]
    lifts, histories = row["lift_eligible"], row["history_eligible"]
    require(row["samples"] == points and 1 <= largest <= 41
            and strokes + lifts <= packets <= points and lifts <= strokes
            and lifts + histories <= packets and packets + 12 * lifts + 5 * histories <= points
            and largest + packets - 1 <= points <= packets * largest
            and (not lifts or largest >= 13) and (not histories or largest >= 6),
            "Inconsistent synthetic packets")
    require(row["lift_accepted"] == (0 if reference else lifts)
            and row["history_accepted"] == (0 if reference else histories),
            "Unexpected native batch hints")
    for key, size in (("scheduled_to_packet", points), ("packet_to_pointer", points),
                      ("scheduled_to_pointer", points), ("pointer_batch", packets),
                      ("scheduled_lift_to_settle", strokes)):
        row[key] = timing(record[key], key, bounded=True)
        require(row[key]["n"] == size, f"Incomplete {key} samples")
    for key in ("scheduled_to_packet", "packet_to_pointer"):
        for rank in ("p50_us", "p95_us", "p99_us", "max_us"):
            part = row[key][rank]
            require(part is None or part <= row["scheduled_to_pointer"][rank], "Inconsistent playback clock")
    require(row["scheduled_to_packet"]["max_us"] >= (largest - 1) * 4167,
            "Packet arrived before its final synthetic deadline")
    require(row["packet_to_pointer"]["max_us"] <= row["pointer_batch"]["max_us"],
            "Pointer outside its packet")

    # Down and Move have point-progress evidence. Up has separate seal
    # evidence. A stationary pulse can add worker points without another
    # pointer, and a clean batch can leave a real input without an ink frame.
    for key in ("moves", "raw_merged", "raw_no_frame", "drawn_by_preview", "drawn_by_raster",
                "point_clean_batch", "point_dirty_batch",
                "worker_batches", "synthetic_ends", "changes", "unchanged"):
        row[key] = counter(pen[key], key)
    visible = row["drawn_by_preview"] + row["drawn_by_raster"]
    require(row["moves"] == strokes * 39 and row["raw_merged"] <= row["moves"] and row["synthetic_ends"] == 0
            and row["changes"] + row["unchanged"] == strokes
            and series["lift_projection"]["n"] == row["changes"]
            and series["down"]["n"] <= strokes and series["motion"]["n"] <= row["moves"]
            and visible == series["down"]["n"] + series["motion"]["n"]
            and visible + row["raw_no_frame"] == series["point_worker"]["n"]
            and series["point_worker"]["n"] + row["raw_merged"] == strokes * 40,
            "Incomplete original pen observations")
    row["point_frame_coverage"] = ("complete" if visible == strokes * 40
                                   else "partial" if visible else "none")
    row["scheduled_stroke_window"] = stroke_window(record, row["scheduled_lift_to_settle"], strokes)
    require(series["point_dispatch"]["n"] == series["point_start"]["n"] <= series["point_worker"]["n"]
            and series["batch_queue"]["n"] == series["batch_compute"]["n"]
            == series["batch_delivery"]["n"] <= row["worker_batches"]
            and series["batch_seal_compute"]["n"] <= series["batch_compute"]["n"]
            and series["lift_worker"]["n"] == series["lift_adoption"]["n"] == strokes,
            "Incomplete worker stages")
    for key, phase in (("down", "down"), ("motion", "motion"), ("lift_projection", "lift")):
        # device_* is the synthetic deadline passed to pointer_at here.
        scheduled = timing(pen["device_" + key], "scheduled " + phase)
        require(scheduled["n"] == series[key]["n"], f"Unmatched scheduled {phase} observations")
        for rank in ("p50_us", "p95_us", "p99_us", "max_us"):
            receipt = series[key][rank]
            require(receipt is None or receipt <= scheduled[rank], f"Inconsistent scheduled {phase} clock")
        row["scheduled_" + phase + "_to_present"] = scheduled
    return row


FRAME_GROUPS = ("idle", "other", "waiting", "advance", "seal_only", "seal_advance")
FRAME_COUNTERS = ("frames", "raster_points", "preview_points", "preview_frames", "unprojected_points",
                  "after_lift", "backlog_peak", "pending_peak", "gpu_frames", "hot_frames",
                  "rebuilt_tiles", "upload_bytes", "batches", "following_frames")
DRAW_PARTS = ("setup", "callbacks", "encode", "submit", "cleanup")
FRAME_TIMES = ("early_ink", "acquire", "layout", "encode_and_submit", "present")


def frame_work(raw, pen, frames, series):
    """Validate one serial synthetic pen phase. Export only known numeric fields."""
    require(type(raw) is dict and counter(raw["missing"], "missing frame") == 0,
            "Incomplete frame breakdown")
    first = counter(raw["first_acquire_us"], "first acquire")
    groups = {}
    for key in FRAME_GROUPS:
        src = raw[key]
        row = {name: counter(src[name], name) for name in FRAME_COUNTERS}
        n = row["frames"]
        require(row["hot_frames"] <= row["gpu_frames"] <= n and row["after_lift"] <= n
                and row["preview_frames"] <= n and row["following_frames"] <= n,
                "Inconsistent frame coverage")
        advanced = row["raster_points"] + row["preview_points"]
        require(advanced >= n if key in ("advance", "seal_advance") else advanced == 0,
                "Inconsistent frame progress")
        if key in ("seal_only", "seal_advance"):
            require(row["after_lift"] == n and row["backlog_peak"] == 0
                    and row["pending_peak"] <= row["unprojected_points"] <= n * row["pending_peak"],
                    "Incomplete pen seal")
        else:
            require(not row["unprojected_points"], "Early point retirement")
        for name in FRAME_TIMES + DRAW_PARTS + ("following_acquire",):
            pair = src[name]
            require(type(pair) is list and len(pair) == 2, "Missing frame timing")
            total, peak = (counter(value, name) for value in pair)
            count = row["following_frames"] if name == "following_acquire" else n
            require(peak <= total <= peak * count, "Inconsistent frame timing")
            row[name] = [total, peak]
        require(sum(row[k][0] for k in DRAW_PARTS) == row["encode_and_submit"][0],
                "Frame cuts do not cover encode and submit")
        groups[key] = row

    def total(field):
        return sum(row[field] for row in groups.values())

    require(total("frames") == frames["all_frames"]
            and total("frames") - groups["idle"]["frames"] == frames["interactive_frames"]
            and groups["seal_only"]["frames"] + groups["seal_advance"]["frames"] == pen["lifts"]
            and total("raster_points") == pen["drawn_by_raster"]
            and total("preview_points") == pen["drawn_by_preview"]
            and total("preview_frames") == pen["observed_frames"]
            and total("unprojected_points") == pen["raw_no_frame"], "Incomplete frame evidence")
    require(total("following_frames") + 1 == frames["all_frames"]
            and sum(row["acquire"][0] - row["following_acquire"][0] for row in groups.values()) == first,
            "Unmatched subsequent acquisitions")
    for name in FRAME_TIMES:
        require(series[name]["n"] == frames["all_frames"]
                and max(row[name][1] for row in groups.values()) == series[name]["max_us"],
                "Frame breakdown differs from phase timings")
    return dict(first_acquire_us=first, **groups)


def observations(sheet, expected, phase, *, playback_version=0, reference=False):
    """Validate one engine, phase and depth. Do not pool diagnostics across trials."""
    agg = sheet["aggregate"]
    op, frames, lanes = agg["operations"], agg["frames"], agg["lanes"]
    require(sheet["origin"] == "synthetic_pen_in_application"
            and sheet["source_order"] == ["pen", "eraser", "mouse", "finger"]
            and len(lanes) == 4, "Unexpected foreground input")
    for field in ("schedule_error", "dropped_observations", "layer_no_projection"):
        n = counter(op[field], field)
        require(n == 0, f"Foreground observations incomplete ({field}={n})")
    for source, lane in zip(sheet["source_order"], lanes):
        for field in ("cancelled", "point_progress_dropped", "no_projection"):
            n = counter(lane[field], field)
            require(n == 0, f"Foreground observations incomplete ({source}.{field}={n})")
    pen = lanes[0]
    require(counter(pen["strokes"], "strokes") == counter(pen["lifts"], "lifts") == expected,
            "Foreground pen count mismatch")
    if phase == "interface":
        require(op["layer_activate"]["n"] == op["layer_projection"]["n"] == 12,
                "Layer activation did not reach a presented frame")

    overall = timing(frames["all"], "frame")
    require(overall["n"] > 0, "No foreground frames")
    series = {k: timing(pen[k], k) for k in (
        "down", "motion", "point_worker", "lift_worker", "lift_projection",
        "point_dispatch", "point_start", "point_adoption", "batch_queue",
        "batch_compute", "batch_delivery", "batch_seal_compute", "lift_adoption")}
    require(series["point_worker"]["n"] == series["point_adoption"]["n"]
            == counter(pen["point_clean_batch"], "clean points") + counter(pen["point_dirty_batch"], "dirty points"),
            "Inconsistent worker observations")
    for k in ("early_ink", "acquire", "layout", "encode_and_submit", "present"):
        series[k] = timing(frames[k], k)
    series["layer_show"] = timing(op["layer_projection"], "layer projection")
    # Preserve the existing P95 field names. Include sample sizes and the
    # corresponding maxima so short phases never appear to have zero latency.
    metrics = {k: v["p95_us"] for k, v in series.items()}
    duration = counter(sheet["duration_ms"], "phase duration") if "duration_ms" in sheet else None
    frames = submission(sheet)
    # This is a phase-wide ratio. Even a pen phase can contain other
    # interactive submissions, as well as frames with no new pigment.
    active = frames["interactive_frames"]
    metrics["interactive_frames_per_stroke"] = round(active / expected, 3) if expected and active else None
    for k in ("point_worker", "point_adoption", "lift_projection"):
        metrics[k + "_p99"] = series[k]["p99_us"]
    require(("playback" in sheet) == bool(playback_version and expected),
            "Missing or unexpected playback timing")
    if playback_version and expected:
        require(counter(op["unmatched_source"], "unmatched_source") == 0, "Unmatched pen input")
        metrics["playback"] = playback_observations(sheet["playback"], pen, series, expected, reference)
        window = metrics["playback"]["scheduled_stroke_window"]
        if window is not None:
            require(duration is not None and window["span_us"] // 1000 <= duration,
                    "Scheduled stroke window outside phase")
    if "frame_work" in sheet:
        require(playback_version and expected, "Unexpected frame breakdown")
        metrics["frame_work"] = frame_work(sheet["frame_work"], pen, frames, series)
    series["frame"] = overall
    return dict(frame_p50=overall["p50_us"], frame_us=overall["p95_us"], frame_p99=overall["p99_us"],
                samples={k: v["n"] for k, v in series.items()},
                max_us={k: v["max_us"] for k, v in series.items()},
                worker_resets=counter(op["worker_resets"], "worker resets"),
                worker_replays=counter(pen["worker_replays"], "worker replays"),
                phase_duration_ms=duration, **frames, **metrics)


CLOCKS = {False: "synthetic_monotonic_frame_thread_us", True: "synthetic_monotonic_owner_wake_us"}


def owner_summary(data):
    """Only active, measured input during a blocked acquire counts as an independent run."""
    fields = ("stream_wakes", "stream_samples", "stream_signals")
    totals = {key: counter(data[key], key) for key in fields}
    pairs = data["stream_by_phase"]
    require(type(pairs) is list and len(pairs) == 4, "Missing owner phases")
    observed = []
    for index, pair in enumerate(pairs):
        require(type(pair) is list and len(pair) == 2, "Missing owner counters")
        packets, samples = [counter(x, "owner") for x in pair]
        sheet = data[("controls", "imports")[index % 2]][index // 2]["playback"]
        strokes = sheet["samples"] // 41
        require(packets <= samples <= 40 * strokes and packets <= sheet["packets"] - strokes
                and bool(samples) == bool(packets), "Inconsistent owner packet count")
        observed.append([packets, samples])
    require(sum(p[0] for p in observed) == totals["stream_wakes"]
            and sum(p[1] for p in observed) == totals["stream_samples"]
            and all(totals.values()), "Missing or unmatched owner clock activity")
    return dict(**totals, stream_by_phase=observed)


def measurements(data, count, reference, layered, failed, *, stream=False):
    engine = "reference" if reference else "current"
    if data.get("reference_engine") is not reference:
        raise failed("The wrong trial engine was loaded")
    if (data.get("layered_synthetic") is not layered or data.get("depth_order") != [8, 16]
            or data.get("origin") != "app_present_return" or data.get("input") != "synthetic_pressure_and_tilt"
            or data.get("step_us") != 4167 or data.get("passes_per_depth") != 1):
        raise failed("Unexpected synthetic scenario, clock or depth order")
    if reference and not layered:
        raise failed("Reference engine is for generated layers only")
    if stream and (reference or not layered or "playback_clock" not in data):
        raise failed("Owner clock is for current generated layers only")
    if not stream and any(k.startswith("stream_") for k in data):
        raise failed("Unexpected owner counters")
    version = data.get("playback_version", 0)
    if ("playback_version" in data or "playback_clock" in data or "playback_precision" in data) and (
            type(version) is not int or version != 1
            or data.get("playback_clock") != CLOCKS[stream]
            or data.get("playback_precision") != "exact_nearest_rank_truncated_us"):
        raise failed("Unexpected playback clock or precision")
    try:
        elapsed = counter(data["elapsed_ms"], "trial elapsed") if "elapsed_ms" in data else None
    except ValueError as error:
        raise failed(str(error)) from None
    rows = []
    for phase, expected in (("controls", 8), ("imports", count), ("navigation", 0), ("interface", 0)):
        if len(data[phase]) != 2:
            raise failed("Missing trial depth")
        for depth, sheet in zip((8, 16), data[phase]):
            label = f"{engine} {phase} {depth}-bit"
            try:
                require(layered or "frame_work" not in sheet, "Frame breakdown outside generated layers")
                metrics = observations(sheet, expected, phase, playback_version=version, reference=reference)
            except (KeyError, IndexError, TypeError):
                raise failed(f"{label} missing diagnostic fields") from None
            except ValueError as error:
                raise failed(f"{label} {error}") from None
            if version and expected:
                metrics["playback"].update(clock=data["playback_clock"], step_us=4167,
                                           driver_precision=data["playback_precision"],
                                           present_precision="histogram_upper_bound_exact_max_us")
            rows.append(dict(engine=engine, phase=phase, depth=depth, presets_per_depth=count,
                             playback_version=version, trial_elapsed_ms=elapsed, **metrics))
    windows = {row["playback"]["scheduled_stroke_window"] is not None for row in rows if "playback" in row}
    if len(windows) > 1:
        raise failed("Partial scheduled stroke windows across phases")
    if elapsed is not None and sum(row["phase_duration_ms"] or 0 for row in rows) > elapsed:
        raise failed("Phase durations exceed trial elapsed time")
    return rows


class Playback(NamedTuple):
    paths: list | None
    digests: list | None
    summary: dict
    rows: list


def publish(results, report, failed, *, delivery=None):
    """Release timings only after both sides have passed and matched."""
    paired = len(results) == 2
    if delivery is not None:
        if not paired or delivery not in ((False, True), (True, False)):
            raise failed("Expected one run per delivery clock")
        for result, stream in zip(results, delivery):
            if (not result.summary or bool(result.summary.get("stream_samples")) != stream
                    or any(row.get("playback", {}).get("clock") != CLOCKS[stream]
                           for row in result.rows if row.get("phase") in ("controls", "imports"))):
                raise failed("Unexpected owner or frame clock")
        engines = ("current", "current")
    else:
        engines = ("reference", "current") if paired else ("current",)
    if len(results) != len(engines) or any(
            not result.rows or any(row["engine"] != engine for row in result.rows)
            for result, engine in zip(results, engines)):
        raise failed("Unexpected trial engine order")
    versions = {row.get("playback_version", 0) for result in results for row in result.rows}
    if len(versions) != 1:
        raise failed("Playback protocols differ between engines")
    windows = {row["playback"].get("scheduled_stroke_window") is not None
               for result in results for row in result.rows if "playback" in row}
    if len(windows) > 1:
        raise failed("Scheduled stroke windows differ between engines")
    measured = {"frame_work" in row for result in results for row in result.rows if "playback" in row}
    if len(measured) > 1:
        raise failed("Partial frame breakdown across pen phases")
    if paired:
        expected, actual = results
        if not expected.paths or expected.paths != actual.paths:
            raise failed("Generated pen trajectories differ between engines")
        if not expected.digests or expected.digests != actual.digests:
            mismatch = [d for d, a, b in zip((8, 16), expected.digests or [], actual.digests or []) if a != b]
            raise failed(f"Generated reference and candidate document contents differ at {mismatch}")
        report("Both isolated sessions matched after every generated sheet")
    # This is the Actions attempt, not the number of engine launches or
    # worker replays. A separate dispatch has its own run ID.
    attempt = os.environ.get("GITHUB_RUN_ATTEMPT", "")
    run_id = os.environ.get("GITHUB_RUN_ID", "")
    if any(not re.fullmatch("[1-9][0-9]{0,19}", s) for s in (attempt, run_id)):
        raise failed("Invalid hosted trial identity")
    identity = dict(run=run_id, workflow_attempt=int(attempt), workflow_retry=attempt != "1",
                    mode="clock_pair" if delivery else "paired" if paired else "single",
                    origin="synthetic_avd_present_return")
    report("App submissions only. No optical latency or screen FPS. Null means unavailable. "
           "P95 needs 20 samples and P99 needs 100. Mixed refresh tails are per bucket.")
    report("trial_elapsed_ms is repeated per run. Phase duration includes idle gaps, and imports include "
           "undo, redo and save. submitted_hz uses only consecutive same-refresh interactive returns. "
           "Interactive frames per stroke is a phase ratio, not a count of visible updates on each stroke.")
    if versions == {1}:
        report("Synthetic deadlines every 4167 us on the reported clock. Playback queue and settle ranks "
               "use every observation, truncated to integer us. Settle is the next idle check. "
               "Present and worker ranks use histogram upper bounds. No Android input or sensor latency.")
        report("Point frame coverage counts original Down/Move inputs with projection evidence. "
               "Clean and dirty identify their covering worker batch. Neither measures visible pixel changes.")
    if windows == {True}:
        report("Scheduled stroke span runs from the first planned Down to the last observed settle. "
               "Sum excludes time between strokes. First visible ink to final completion is unavailable.")
    if measured == {True}:
        report("frame_work timings are [sum,max] in us. Advance means new Down/Move projection evidence. "
               "Seal is terminal and hot means no atlas rebuild or source upload. "
               "Backlog is paint work at canvas capture. Pending is original inputs lacking frame evidence. "
               "Callbacks include composition, preview and intermediate submits. Submit times the final "
               "queue call. Following acquire belongs to the next return, not GPU completion.")
    for index, (result, engine) in enumerate(zip(results, engines)):
        if delivery:
            identity.update(delivery="owner" if delivery[index] else "frame", position=index + 1)
        prefix = "layer_trial " if result.summary else "offline_trial "
        if result.summary:
            report("layer_trial_summary " + json.dumps(dict(**identity, engine=engine, **result.summary)))
        for row in result.rows:
            report(prefix + json.dumps(dict(**identity, **row), separators=(",", ":")))


def exercise(emulator, apk, report, failed):
    command = emulator.command
    if command("shell", "getprop", "ro.product.cpu.abi") != "x86_64" or apk != APK:
        raise failed("The synthetic trial requires the disposable x86_64 emulator")
    if "Success" not in command("install", "-t", "--no-streaming", apk, timeout=70):
        raise failed("Trial installation failed")
    paired = os.environ.get("MD_PAIRED_TRIAL") == "1"
    clock = os.environ.get("MD_CLOCK_STREAM", "")
    delivery = {"stream": (False, True), "stream-first": (True, False)}.get(clock)
    if clock and (paired or not delivery):
        raise failed("Invalid owner clock request")
    if (paired or delivery) and os.environ.get("MOUSEDRAW_LAYER_TRIAL") != "1":
        raise failed("Paired mode is for generated layers only")
    results = []
    for index, stream in enumerate(delivery or ((False, False) if paired else (False,))):
        if index:
            command("shell", "am", "force-stop", PACKAGE)
            target = "files/completed-clock" if delivery else "files/completed-reference"
            command("shell", "run-as", PACKAGE, "mv", "files/bench", target)
            command("shell", "input", "keyevent", "KEYCODE_HOME")
        results.append(playback(emulator, report, failed, paired and not index, stream=stream))
    publish(results, report, failed, delivery=delivery)


def playback(emulator, report, failed, reference, *, stream=False):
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
    command("shell", private + "mkdir -p files")
    command("shell", private + "mkdir files/bench")
    layered = os.environ.get("MOUSEDRAW_LAYER_TRIAL") == "1"
    extended = os.environ.get("MOUSEDRAW_ALL_PRESETS") == "1"
    count = (8 if extended else 2) if layered else (64 if extended else 2)
    if layered:
        command("shell", "-T", private + "sh -c 'cat > files/bench/scenario'", stdin="layers\n")
        if reference:
            command("shell", private + "touch files/bench/reference")
        if stream:
            command("shell", private + "touch files/bench/stream")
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
    counts = data["counts"]
    status = data.get("status", "")
    if not re.fullmatch("[a-z]{1,18}", status):
        raise failed("Invalid trial status")
    report(f"Engine status {status}, {int(counts['commits'])} commits, {int(counts['pages'])} verified pages")
    expected_commits = 2 * (count + 8)
    if (data["schema"] != 3 or status != "ok" or counts["imported"] != 2 * count
            or counts["gesture_pairs"] != 100 or counts["layer_taps"] != 24
            or counts["dial_frames"] != 38 or counts["pick_frames"] != 38
            or counts["changed_imported"] != 2 * count or counts["rejected"] != 0
            or counts["controls"] != 16 or counts["commits"] != expected_commits
            or counts["samples"] != 41 * expected_commits or counts["undo_redo"] != 2 or counts["pages"] <= 0
            or data["physical_pen"] or data["optical_latency"]):
        fields = ("imported", "changed_imported", "rejected", "samples", "controls", "undo_redo", "gesture_pairs")
        report("Generated playback counters " + " ".join(f"{k}={int(counts[k])}" for k in fields))
        raise failed("Trial outcome mismatch")
    coverage = data.get("coverage", [])
    if (data.get("all_imports_changed") is not True or counts.get("unchanged_imported") != 0
            or len(coverage) != count or not all(
                c.get("attempts") == [1, 1] and c.get("changed") == [1, 1]
                and c.get("rejected") == [0, 0] and c.get("unchanged") == [0, 0]
                for c in coverage)):
        raise failed("Individual synthetic input coverage mismatch")
    rows = measurements(data, count, reference, layered, failed, stream=stream)
    if layered and any("frame_work" not in row for row in rows if row["phase"] in ("controls", "imports")):
        raise failed("Missing synthetic pen frame breakdown")
    report("Both touch layouts passed 24 layer taps, 38 diameter and 38 foreground sampling frames")
    report(f"Checked {count} generated presets per depth and {41 * expected_commits} input samples")
    summary = {}
    if layered:
        if counts["sheet_layers"] != [48, 128] or counts["mask_layers"] != [10, 26]:
            raise failed("Incorrect mask or layer count")
        if (len(counts.get("generated_paths", [])) != expected_commits
                or len(counts.get("generated", [])) != 2 or any(len(d) != 32 for d in counts["generated"])):
            raise failed("Missing generated trajectories or document digests")
        try:
            for key in ("initial_ready_ms", "save_wait_ms", "reload_us"):
                require(len(counts[key]) == 2, "Missing per-depth timing")
                summary[key] = [counter(v, key) for v in counts[key]]
            for key in ("gpu_peak_bytes", "max_upload_bytes", "peak_backlog"):
                summary[key] = counter(counts[key], key)
        except (KeyError, TypeError, ValueError):
            raise failed("Incomplete layer summary") from None
        surface = data.get("surface_counts")
        if surface is not None:
            require(type(surface) is list and len(surface) == 5, "Missing acquisition counters")
            sent, completed, deferred, wakes, wait_us = [counter(v, "surface") for v in surface]
            require(sent == completed + deferred and (not reference or not sent),
                    "Acquisition request count mismatch")
            require(completed > 0 or wait_us == 0, "Unmatched acquisition time")
            summary.update(acquire_requests=sent, acquire_returns=completed, acquire_deferred=deferred,
                           acquire_wakes=wakes, acquire_elapsed_us=wait_us)
            if "surface_wait_us" in data:
                summary.update(surface_breakdown(data["surface_wait_us"], completed, wait_us))
        if stream:
            try:
                summary.update(owner_summary(data))
                require(summary.get("acquire_returns", 0) > 0 and summary["stream_wakes"] <= summary["acquire_wakes"],
                        "Missing blocked acquisitions")
            except (KeyError, TypeError, ValueError):
                raise failed("Unverified owner clock activity") from None
        if not all(summary["reload_us"]):
            raise failed("Both project reloads must be measured")
        report("4K/48 and 8K/128 generated workflows passed exact MDS reload")
    else:
        report("Both 6K depths passed generated imports, pen contacts, undo, redo and exact MDS reload")
    report("Two-finger pan, rotation and scaling passed without adding a stroke or changing revision")
    return Playback(counts.get("generated_paths"), counts.get("generated"), summary, rows)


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
