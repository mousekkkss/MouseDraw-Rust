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


class Timing(unittest.TestCase):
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
