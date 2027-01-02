"""Synthetic timing and trial checks, without an SDK, files or a device."""

import json
import os
import unittest
from unittest.mock import patch

import offline_trial as trial


def series(n, us=25):
    value = us if n else None
    return dict(n=n, p50_us=value, p95_us=value, p99_us=value, max_us=value)


def rate(n, us=10_000):
    return dict(frames=n + 1 if n else 0, interval=series(n, us), interval_sum_us=n * us)


def sheet(strokes=8, taps=0):
    lane = dict(strokes=strokes, lifts=strokes, cancelled=0, point_progress_dropped=0,
                no_projection=0, worker_replays=0, point_clean_batch=0, point_dirty_batch=40 * strokes)
    for key in ("point_worker", "point_adoption", "point_dispatch", "point_start"):
        lane[key] = series(40 * strokes)
    lane["motion"] = series(39 * strokes)
    for key in ("down", "lift_worker", "lift_adoption", "lift_projection", "batch_queue",
                "batch_compute", "batch_delivery", "batch_seal_compute"):
        lane[key] = series(strokes)
    lanes = [lane] + [dict(cancelled=0, point_progress_dropped=0, no_projection=0) for _ in range(3)]
    op = dict(dropped_observations=0, schedule_error=0, layer_no_projection=0, worker_resets=0,
              layer_activate=series(taps), layer_projection=series(taps))
    frames = {k: series(120) for k in ("all", "early_ink", "acquire", "layout", "encode_and_submit", "present")}
    frames["interactive"] = [rate(0) for _ in range(9)]
    return dict(origin="synthetic_pen_in_application", source_order=["pen", "eraser", "mouse", "finger"],
                refresh_upper_hz=[60, 75, 90, 120, 144, 165, 180, 240, 65535],
                aggregate=dict(lanes=lanes, operations=op, frames=frames))


def sample(reference=False):
    return dict(reference_engine=reference, layered_synthetic=True, depth_order=[8, 16],
                origin="app_present_return", input="synthetic_pressure_and_tilt", step_us=4167, passes_per_depth=1,
                controls=[sheet(), sheet()], imports=[sheet(2), sheet(2)],
                navigation=[sheet(0), sheet(0)], interface=[sheet(0, 12), sheet(0, 12)])


def measured_sample(reference=False):
    data = dict(sample(reference), playback_version=1, playback_clock="synthetic_monotonic_frame_thread_us",
                playback_precision="exact_nearest_rank_truncated_us")

    def exact(n, us):
        return dict(series(n, us), p95_us=us if n >= 20 else None, p99_us=us if n >= 100 else None)

    for phase, strokes in (("controls", 8), ("imports", 2)):
        for sheet_data in data[phase]:
            lane = sheet_data["aggregate"]["lanes"][0]
            sheet_data["aggregate"]["operations"]["unmatched_source"] = 0
            lane.update(moves=39 * strokes, changes=strokes, unchanged=0, raw_no_frame=0, raw_merged=0,
                        drawn_by_preview=10 * strokes, drawn_by_raster=30 * strokes,
                        worker_batches=strokes, synthetic_ends=0)
            for key in ("down", "motion", "lift_projection"):
                lane["device_" + key] = series(lane[key]["n"], 40)
            # One Down, eight Moves, then the remaining 31 Moves and Up.
            accepted = 0 if reference else strokes
            sheet_data["playback"] = dict(
                samples=41 * strokes, packets=3 * strokes, largest_packet=32,
                lift_eligible=strokes, history_eligible=strokes, lift_accepted=accepted, history_accepted=accepted,
                scheduled_to_packet=dict(exact(41 * strokes, 10), max_us=31 * 4167 + 10),
                packet_to_pointer=exact(41 * strokes, 5),
                scheduled_to_pointer=dict(exact(41 * strokes, 15), max_us=31 * 4167 + 15),
                pointer_batch=exact(3 * strokes, 20),
                scheduled_lift_to_settle=exact(strokes, 70))
    return data


def window_sample(reference=False):
    data = measured_sample(reference)
    data["elapsed_ms"] = 24900
    for phase in ("controls", "imports", "navigation", "interface"):
        for sheet_data in data[phase]:
            sheet_data["duration_ms"] = 3000
            if "playback" in sheet_data:
                p = sheet_data["playback"]
                total = p["scheduled_lift_to_settle"]["n"] * (40 * 4167 + 70)
                p["scheduled_stroke_window"] = dict(span_us=total + 955, sum_us=total)
    return data


class Timing(unittest.TestCase):
    def test_frame_work_conserves_seal_evidence_and_next_acquire(self):
        item = measured_sample()["imports"][0]
        item["aggregate"]["lanes"][0]["observed_frames"] = 1
        item["aggregate"]["frames"]["interactive"][0] = dict(rate(3), frames=5)
        work = item["frame_work"] = dict(missing=0, first_acquire_us=25)
        for name, n in zip(trial.FRAME_GROUPS, (115, 0, 1, 2, 1, 1)):
            row = work[name] = dict.fromkeys(trial.FRAME_COUNTERS, 0)
            row.update(frames=n, following_frames=n - int(name == "idle"), gpu_frames=n)
            for stage in trial.FRAME_TIMES + trial.DRAW_PARTS + ("following_acquire",):
                count = row["following_frames"] if stage == "following_acquire" else n
                us = 5 if stage in trial.DRAW_PARTS else 25
                row[stage] = [count * us, us if count else 0]
        work["advance"].update(raster_points=20, preview_points=20, preview_frames=1)
        work["seal_advance"].update(after_lift=1, raster_points=40)
        work["seal_only"]["after_lift"] = 1
        work["waiting"].update(hot_frames=1, backlog_peak=7, unknown="not exported")

        def read():
            return trial.observations(item, 2, "imports", playback_version=1)["frame_work"]

        observed = read()
        self.assertEqual(observed["waiting"]["backlog_peak"], 7)
        self.assertNotIn("unknown", observed["waiting"])
        self.assertEqual(observed["seal_advance"]["following_acquire"], [25, 25])
        self.assertEqual(observed["idle"]["following_frames"], 114)
        for group, key, invalid in (
                (work, "missing", 1), (work, "first_acquire_us", 0),
                (work["waiting"], "raster_points", 1), (work["advance"], "preview_points", 19),
                (work["advance"], "callbacks", [11, 6]), (work["idle"], "following_frames", 115),
                (work["seal_only"], "after_lift", 0), (work["seal_advance"], "pending_peak", 2),
                (work["seal_advance"], "backlog_peak", 1),
                (work["waiting"], "gpu_frames", 0), (work["idle"], "acquire", [2875, 26])):
            with self.subTest(key=key), patch.dict(group, {key: invalid}), self.assertRaises(ValueError):
                read()

    def test_acquire_breakdown_includes_every_resume(self):
        sample = [2, 3, 5, 5, 2, 4, 4]
        values = trial.surface_breakdown(sample, 2, 13)
        self.assertEqual(values["acquire_read_us"], 5)
        self.assertEqual(values["acquire_resume_max_us"], 4)
        self.assertEqual(trial.surface_breakdown([0] * 7, 0, 0)["acquire_queue_us"], 0)
        for bad in (sample[:-1], [1] + sample[1:], sample[:4] + [0, 4, 4],
                    sample[:-1] + [6], [2, 3, 4, 5, 2, 4, 4]):
            with self.subTest(sample=bad), self.assertRaises(ValueError):
                trial.surface_breakdown(bad, 2, 13)

    def test_short_phases_keep_sample_count_and_maximum(self):
        for n in (0, 1, 8, 19, 20, 99, 100):
            with self.subTest(n=n):
                t = trial.timing(series(n), "lift")
                self.assertEqual(t["n"], n)
                self.assertEqual(t["max_us"], 25 if n else None)
                self.assertEqual(t["p95_us"], 25 if n >= 20 else None)
                self.assertEqual(t["p99_us"], 25 if n >= 100 else None)
        self.assertEqual(trial.timing(series(100, 0), "real zero")["p99_us"], 0)

    def test_missing_timings_are_not_zero_or_an_invented_rate(self):
        row = trial.observations(sheet(), 8, "controls")
        self.assertEqual(row["samples"]["lift_projection"], 8)
        self.assertEqual(row["max_us"]["lift_projection"], 25)
        self.assertIsNone(row["lift_projection"])
        self.assertIsNone(row["lift_projection_p99"])
        self.assertEqual(row["point_worker_p99"], 25)
        self.assertEqual(row["intervals"], 0)
        self.assertEqual(row["interval_scope"], "none")
        self.assertIsNone(row["submitted_hz"])
        self.assertIsNone(row["interval_us"])
        self.assertIsNone(row["interval_p99"])
        self.assertIsNone(row["phase_duration_ms"])
        self.assertIsNone(row["interactive_frames_per_stroke"])
        self.assertEqual((row["all_frames"], row["interactive_frames"], row["interactive_runs"]), (120, 0, 0))

    def test_disjoint_active_runs_include_singletons_but_do_not_add_intervals(self):
        item = sheet()
        buckets = item["aggregate"]["frames"]["interactive"]
        buckets[0] = dict(rate(2, 20_000), frames=5)
        buckets[3] = dict(rate(0), frames=1)
        metrics = trial.observations(item, 8, "controls")
        self.assertEqual(metrics["all_frames"], 120)
        self.assertEqual(metrics["interactive_frames"], 6)
        self.assertEqual(metrics["interactive_runs"], 4)
        self.assertEqual(metrics["interactive_frames_per_stroke"], 0.75)
        self.assertEqual(metrics["intervals"], 2)
        self.assertEqual(metrics["submitted_hz"], 50)
        nav = sheet(0)
        nav["aggregate"]["frames"]["interactive"][0] = dict(rate(0), frames=1)
        metrics = trial.observations(nav, 0, "navigation")
        self.assertEqual(metrics["interactive_frames"], 1)
        self.assertIsNone(metrics["interactive_frames_per_stroke"])
        self.assertIsNone(metrics["submitted_hz"])

    def test_single_and_mixed_refresh_use_duration_weighted_intervals(self):
        item = sheet()
        buckets = item["aggregate"]["frames"]["interactive"]
        buckets[0] = rate(20, 20_000)
        one = trial.submission(item)
        self.assertEqual(one["interval_us"], 20_000)
        self.assertIsNone(one["interval_p99"])
        self.assertEqual(one["submitted_hz"], 50)
        buckets[3] = rate(60, 10_000)
        mixed = trial.submission(item)
        self.assertEqual(mixed["intervals"], 80)
        self.assertEqual(mixed["interval_sum_us"], 1_000_000)
        self.assertEqual(mixed["submitted_hz"], 80)
        self.assertIsNone(mixed["interval_us"])
        self.assertIsNone(mixed["interval_p99"])
        self.assertEqual([(r["upper_hz"], r["p95_us"]) for r in mixed["interval_buckets"]],
                         [(60, 20_000), (120, 10_000)])

    def test_bad_intervals_and_bad_clocks_fail_closed(self):
        for invalid in (rate(3, 0), dict(rate(2), frames=2), dict(rate(0), interval_sum_us=1),
                        dict(rate(3), interval_sum_us=1), rate(120), rate(-1)):
            item = sheet()
            item["aggregate"]["frames"]["interactive"][0] = invalid
            with self.subTest(rate=invalid), self.assertRaises(ValueError):
                trial.submission(item)
        for bad in (dict(series(100), p99_us=None), dict(series(0), max_us=0),
                    dict(series(2), p95_us=50), series(True)):
            with self.subTest(series=bad), self.assertRaises(ValueError):
                trial.timing(bad, "frame")


class Integrity(unittest.TestCase):
    def test_elapsed_and_stroke_windows_are_aligned_across_engines_and_scoped_to_pen_phases(self):
        pair = []
        for reference in (True, False):
            data = window_sample(reference)
            data["imports"][1]["playback"]["scheduled_stroke_window"]["private"] = ["omit-me"]
            rows = trial.measurements(data, 2, reference, True, ValueError)
            pair.append(trial.Playback([123], [[1], [2]], dict(reload_us=[1, 2]), rows))
            self.assertNotIn("omit-me", json.dumps(rows))
            self.assertTrue(all(r["trial_elapsed_ms"] == 24900 and r["phase_duration_ms"] == 3000 for r in rows))
            self.assertTrue(all("playback" not in r for r in rows[4:]))
            for row in rows[:4]:
                p = row["playback"]
                self.assertEqual(p["point_frame_coverage"], "complete")
                total = (8 if row["phase"] == "controls" else 2) * (40 * 4167 + 70)
                self.assertEqual(p["scheduled_stroke_window"],
                                 dict(span_us=total + 955, sum_us=total, gap_residual_us=955))
        log = []
        with patch.dict(os.environ, GITHUB_RUN_ID="900", GITHUB_RUN_ATTEMPT="1"):
            trial.publish(pair, log.append, ValueError)
        self.assertTrue(any("First visible ink" in line and "unavailable" in line for line in log))
        self.assertNotIn("omit-me", "".join(log))

    def test_legacy_ranks_cannot_supply_or_mix_with_scheduled_windows(self):
        old = trial.measurements(measured_sample(True), 2, True, True, ValueError)
        self.assertIsNone(old[0]["trial_elapsed_ms"])
        self.assertIsNone(old[0]["playback"]["scheduled_stroke_window"])
        new = trial.measurements(window_sample(), 2, False, True, ValueError)
        pair = [trial.Playback([123], [[1], [2]], {}, rows) for rows in (old, new)]
        with self.assertRaisesRegex(ValueError, "windows differ"):
            trial.publish(pair, self.fail, ValueError)
        data = window_sample()
        del data["imports"][1]["playback"]["scheduled_stroke_window"]
        with self.assertRaisesRegex(ValueError, "Partial scheduled"):
            trial.measurements(data, 2, False, True, ValueError)

    def test_malformed_or_partial_phase_durations_are_rejected(self):
        total = 2 * (40 * 4167 + 70)
        for bad in (None, {}, dict(span_us=True, sum_us=total), dict(span_us=total - 1, sum_us=total),
                    dict(span_us=total + 10, sum_us=total - 1), dict(span_us=total + 10, sum_us=total + 1),
                    dict(span_us=3001000, sum_us=total)):
            data = window_sample()
            data["imports"][1]["playback"]["scheduled_stroke_window"] = bad
            with self.subTest(window=bad), self.assertRaisesRegex(ValueError, "current imports 16-bit"):
                trial.measurements(data, 2, False, True, ValueError)
        for elapsed in (False, -1, 23999):
            with self.subTest(elapsed=elapsed), self.assertRaises(ValueError):
                trial.measurements(dict(window_sample(), elapsed_ms=elapsed), 2, False, True, ValueError)
        data = window_sample()
        data["controls"][1]["duration_ms"] = None
        with self.assertRaisesRegex(ValueError, "phase duration"):
            trial.measurements(data, 2, False, True, ValueError)

    def test_synthetic_waits_have_separate_counts_and_no_private_fields(self):
        for reference in (False, True):
            data = measured_sample(reference)
            phase = data["imports"][0]
            phase["playback"]["brush_name"] = "omit-me"
            phase["playback"]["packet_to_pointer"]["private"] = "omit-me"
            rows = trial.measurements(data, 2, reference, True, ValueError)
            self.assertNotIn("omit-me", json.dumps(rows))
            self.assertTrue(all(r["playback_version"] == 1 for r in rows))
            self.assertTrue(all("playback" not in r for r in rows[4:]))
            self.assertEqual(rows[0]["playback"]["scheduled_to_pointer"]["p99_us"], 15)
            p = rows[2]["playback"]
            self.assertEqual(p["driver_precision"], "exact_nearest_rank_truncated_us")
            self.assertEqual(p["step_us"], 4167)
            self.assertEqual(p["samples"], 82)
            self.assertEqual(p["lift_eligible"], 2)
            self.assertEqual(p["lift_accepted"], 0 if reference else 2)
            self.assertEqual(p["scheduled_to_pointer"]["p95_us"], 15)
            self.assertIsNone(p["scheduled_to_pointer"]["p99_us"])
            self.assertEqual(p["scheduled_motion_to_present"]["n"], 78)
            self.assertEqual(p["scheduled_motion_to_present"]["p95_us"], 40)
            self.assertIsNone(p["scheduled_lift_to_present"]["p95_us"])
            self.assertIsNone(p["pointer_batch"]["p95_us"])
            self.assertEqual(p["scheduled_lift_to_settle"]["max_us"], 70)

    def test_new_clock_must_be_complete_and_never_mix_with_old_pairs(self):
        for key in ("playback_clock", "playback_precision", "playback_version"):
            data = measured_sample()
            del data[key]
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "clock or precision"):
                trial.measurements(data, 2, False, True, ValueError)
        current = measured_sample()
        del current["controls"][1]["playback"]
        with self.assertRaisesRegex(ValueError, "current controls 16-bit"):
            trial.measurements(current, 2, False, True, ValueError)
        old_rows = trial.measurements(sample(True), 2, True, True, ValueError)
        new_rows = trial.measurements(measured_sample(), 2, False, True, ValueError)
        self.assertTrue(all(r["playback_version"] == 0 and "playback" not in r for r in old_rows))
        pair = [trial.Playback([123], [[1], [2]], {}, rows) for rows in (old_rows, new_rows)]
        log = []
        with self.assertRaisesRegex(ValueError, "protocols differ"):
            trial.publish(pair, log.append, ValueError)
        self.assertEqual(log, [])

    def test_broken_packet_counts_or_measurement_populations_fail(self):
        for key, value in (("samples", 81), ("packets", 1), ("largest_packet", 12), ("lift_eligible", 3),
                           ("history_accepted", 1), ("lift_accepted", 0), ("scheduled_to_pointer", series(83)),
                           ("packet_to_pointer", dict(series(82, 30), p99_us=None)),
                           ("scheduled_to_packet", dict(series(82, 5), p99_us=None, max_us=31 * 4167 - 1)),
                           ("pointer_batch", series(6)), ("scheduled_lift_to_settle", series(0))):
            data = measured_sample()
            data["imports"][0]["playback"][key] = value
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "current imports 8-bit"):
                trial.measurements(data, 2, False, True, ValueError)
        data = measured_sample(True)
        data["controls"][0]["playback"]["lift_accepted"] = 1
        with self.assertRaisesRegex(ValueError, "native batch hints"):
            trial.measurements(data, 2, True, True, ValueError)
        for key, value in (("moves", 77), ("synthetic_ends", 1), ("device_down", series(1)),
                           ("device_motion", series(77)), ("device_motion", series(78, 24)),
                           ("batch_queue", series(1)),
                           ("point_start", series(79)), ("raw_no_frame", 1), ("raw_merged", 1)):
            data = measured_sample()
            data["imports"][1]["aggregate"]["lanes"][0][key] = value
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "current imports 16-bit"):
                trial.measurements(data, 2, False, True, ValueError)

    def test_clean_frames_and_synchronous_fallback_preserve_original_point_count(self):
        data = measured_sample()
        lane = data["imports"][1]["aggregate"]["lanes"][0]
        lane.update(drawn_by_preview=19, raw_no_frame=1, motion=series(77), device_motion=series(77, 40),
                    point_clean_batch=1, point_dirty_batch=79,
                    point_start=series(0), point_dispatch=series(0), batch_queue=series(0),
                    batch_delivery=series(0), batch_compute=series(0), batch_seal_compute=series(0))
        row = trial.measurements(data, 2, False, True, ValueError)[3]
        self.assertEqual(row["playback"]["raw_no_frame"], 1)
        self.assertEqual(row["playback"]["point_frame_coverage"], "partial")
        self.assertEqual(row["playback"]["point_clean_batch"], 1)
        self.assertEqual(row["playback"]["point_dirty_batch"], 79)
        self.assertEqual(row["samples"]["point_worker"], 80)
        self.assertEqual(row["samples"]["batch_compute"], 0)
        self.assertIsNone(row["batch_compute"])

    def test_missing_and_failed_observations_are_scoped_to_one_phase_and_depth(self):
        for field in ("dropped_observations", "layer_no_projection", "schedule_error",
                      "point_progress_dropped", "no_projection", "cancelled"):
            data = sample()
            aggregate = data["imports"][1]["aggregate"]
            target = aggregate["operations"] if field in aggregate["operations"] else aggregate["lanes"][0]
            target[field] = 1
            with self.subTest(field=field), self.assertRaisesRegex(ValueError, f"current imports 16-bit .*{field}"):
                trial.measurements(data, 2, False, True, ValueError)
            del target[field]
            with self.subTest(missing=field), self.assertRaisesRegex(ValueError, "missing diagnostic"):
                trial.measurements(data, 2, False, True, ValueError)
        data = sample()
        data["navigation"][0]["aggregate"]["lanes"][3]["no_projection"] = 1
        with self.assertRaisesRegex(ValueError, "finger.no_projection"):
            trial.measurements(data, 2, False, True, ValueError)

    def test_original_pen_count_frame_and_layer_guards_still_apply(self):
        for key, value in (("lifts", 7), ("strokes", 7), ("point_adoption", series(1))):
            item = sheet()
            item["aggregate"]["lanes"][0][key] = value
            with self.subTest(key=key), self.assertRaises(ValueError):
                trial.observations(item, 8, "controls")
        item = sheet(0, 12)
        item["aggregate"]["operations"]["layer_projection"] = series(11)
        with self.assertRaisesRegex(ValueError, "Layer activation"):
            trial.observations(item, 0, "interface")
        item = sheet()
        item["aggregate"]["frames"]["all"] = series(0)
        with self.assertRaisesRegex(ValueError, "No foreground frames"):
            trial.observations(item, 8, "controls")

    def test_no_relabelling_engine_depth_or_scenario(self):
        for key, value in (("reference_engine", True), ("depth_order", [16, 8]), ("layered_synthetic", False),
                           ("step_us", 8333), ("passes_per_depth", 2), ("origin", "other")):
            with self.subTest(key=key), self.assertRaises(ValueError):
                trial.measurements({**sample(), key: value}, 2, False, True, ValueError)

    def test_single_run_uses_only_approved_aggregates(self):
        data = dict(sample(), layered_synthetic=False, extra="omit-me")
        data["controls"][0]["aggregate"]["operations"]["worker_resets"] = 1
        rows = trial.measurements(data, 2, False, False, ValueError)
        log = []
        with patch.dict(os.environ, GITHUB_RUN_ID="987", GITHUB_RUN_ATTEMPT="1"):
            trial.publish([trial.Playback(None, None, {}, rows)], log.append, ValueError)
        self.assertNotIn("omit-me", "".join(log))
        observed = [json.loads(s.removeprefix("offline_trial ")) for s in log if s.startswith("offline_trial ")]
        self.assertEqual(len(observed), 8)
        self.assertTrue(all(r["mode"] == "single" and not r["workflow_retry"] for r in observed))
        self.assertEqual(observed[0]["worker_resets"], 1)

    def test_paired_rows_are_separate_and_identify_workflow_retries(self):
        pair = []
        for reference in (True, False):
            data = sample(reference)
            data["imports"][0]["aggregate"]["frames"]["interactive"][0] = rate(25, 20_000 if reference else 40_000)
            rows = trial.measurements(data, 2, reference, True, ValueError)
            pair.append(trial.Playback([123], [[1], [2]], dict(reload_us=[1, 2]), rows))
        for attempt in ("1", "2"):
            log = []
            with patch.dict(os.environ, GITHUB_RUN_ID="789", GITHUB_RUN_ATTEMPT=attempt):
                trial.publish(pair, log.append, ValueError)
            rows = [json.loads(line.removeprefix("layer_trial ")) for line in log if line.startswith("layer_trial ")]
            self.assertEqual(len(rows), 16)
            self.assertTrue(all(r["workflow_retry"] == (attempt == "2") and r["workflow_attempt"] == int(attempt)
                                and r["mode"] == "paired" and r["run"] == "789" for r in rows))
            rates = {(r["engine"], r["phase"], r["depth"]): r["submitted_hz"] for r in rows}
            self.assertEqual(rates["reference", "imports", 8], 50)
            self.assertEqual(rates["current", "imports", 8], 25)
            self.assertIsNone(rates["current", "imports", 16])

    def test_stream_needs_a_measured_owner_clock_and_matching_output_in_either_order(self):
        a, b = measured_sample(), measured_sample()
        b.update(playback_clock=trial.CLOCKS[True], stream_samples=21, stream_wakes=4,
                 stream_signals=3, stream_by_phase=[[1, 10], [0, 0], [1, 4], [2, 7]])
        first = trial.Playback([17], [[3], [4]], dict(reload_us=[1, 2]),
                               trial.measurements(a, 2, False, True, ValueError))
        second = trial.Playback(first.paths, first.digests, trial.owner_summary(b),
                                trial.measurements(b, 2, False, True, ValueError, stream=True))
        with patch.dict(os.environ, GITHUB_RUN_ID="7", GITHUB_RUN_ATTEMPT="1"):
            for order in ((False, True), (True, False)):
                pair = [[first, second][i] for i in order]
                log = []
                trial.publish(pair, log.append, ValueError, delivery=order)
                phases = [json.loads(s.removeprefix("layer_trial_summary ")) for s in log
                          if s.startswith("layer_trial_summary ")]
                self.assertEqual([p["delivery"] for p in phases], ["owner" if v else "frame" for v in order])
                self.assertEqual([p["position"] for p in phases], [1, 2])
                self.assertTrue(all(p["mode"] == "clock_pair" and p["engine"] == "current" for p in phases))
                with self.assertRaises(ValueError):
                    trial.publish(pair[::-1], self.fail, ValueError, delivery=order)
        with self.assertRaises(ValueError):
            trial.measurements(b, 2, False, True, ValueError)
        with self.assertRaises(ValueError):
            trial.measurements(a, 2, False, True, ValueError, stream=True)
        for bad in (dict(stream_samples=20), dict(stream_signals=0), dict(stream_wakes=True),
                    dict(stream_by_phase=[[1, 10], [0, 0], [1, 4], [5, 7]], stream_wakes=7),
                    dict(stream_by_phase=[[1, 321], [0, 0], [1, 4], [2, 7]], stream_samples=332)):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                trial.owner_summary(dict(b, **bad))

    def test_failed_pair_cannot_publish_unmatched_timings(self):
        a = trial.Playback([123], [[1], [2]], {}, [{"engine": "reference"}])
        b = a._replace(rows=[{"engine": "current"}])
        for bad in (a, b._replace(paths=[456]), b._replace(digests=[[1], [3]])):
            log = []
            with self.subTest(second=bad), self.assertRaises(ValueError):
                trial.publish([a, bad], log.append, ValueError)
            self.assertEqual(log, [])


if __name__ == "__main__":
    unittest.main(verbosity=2)
