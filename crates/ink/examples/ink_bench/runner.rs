//! Time only the ink APIs. Validation, fixture setup, output, memory
//! accounting and measurement aggregation are outside the reported samples.

use crate::matrix::{INTERVAL_US, MOVES, PREDICTION_US, SAMPLES, SEED, Trial};
use crate::report::{Measurements, Row, peak_rss_bytes};
use crate::surface::Field;
use mousedraw_ink::{Color, Dab, InkPoint, PreviewSampler, Stroke};
use std::time::Instant;

pub const WARMUPS: usize = 2;
pub const REPEATS: usize = 3;
const COLOR: Color = [0x49d1, 0x278e, 0x9f32, 0xffff];

pub fn elapsed_ns(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

fn same_dabs(actual: &[Dab], expected: &[Dab], phase: &str) {
    assert_eq!(actual.len(), expected.len(), "{phase} count");
    for (i, (a, b)) in actual.iter().zip(expected).enumerate() {
        assert_eq!(a, b, "{phase} dab {i}");
    }
}

impl Trial {
    /// Spacing intentionally decouples input count from dab count. Check the
    /// timestamp and pressure actually retained by each input filter. During
    /// a hold prediction is absent, so the timed airbrush pulse is the probe.
    fn accepted(&self, id: usize, emitted: &[Dab], probe: Option<InkPoint>) {
        let p = self.points[id];
        assert_eq!(p.time_us, id as u64 * INTERVAL_US);
        if id == SAMPLES - 1 {
            // A physical lift consumes all sensor channels. With a spaced
            // head the remaining distance may be shorter than one pitch.
            assert_eq!(probe, Some(p), "missing or filtered release");
            if self.brush.continuous(self.tool) {
                let last = emitted.last().expect("missing continuous endpoint");
                assert_eq!([last.x, last.y], [p.x, p.y], "filtered endpoint");
            }
            return;
        }
        if id == 0 {
            assert_eq!(emitted.len(), 1);
            assert_eq!([emitted[0].x, emitted[0].y], [p.x, p.y]);
            return;
        }
        let previous = self.points[id - 1];
        if p.x == previous.x && p.y == previous.y {
            assert!(self.brush.airbrush_hz > 0.0 && probe.is_none());
            assert_eq!(emitted.len(), 1, "stationary pulse {id}");
            assert_eq!([emitted[0].x, emitted[0].y], [p.x, p.y]);
        } else {
            let point = probe.expect("missing moving input");
            assert_eq!(point.time_us, p.time_us + 1, "missing timestamp {id}");
            assert_eq!(point.pressure, p.pressure, "missing pressure {id}");
        }
    }

    /// The first warm-up uses one allocating push per input, no prediction
    /// and a different partition of each scanline. Its actual RGBA16 pages
    /// remain available for exact comparison against every subsequent pass.
    fn reference<'a>(&self, base: &'a [Color]) -> (Field<'a>, Vec<Dab>) {
        let mut field = Field::new(self.size, base, true);
        let mut stroke = Stroke::new(self.brush.clone(), self.tool, COLOR, SEED).scalar_reference();
        let mut expected = Vec::new();
        for (id, &point) in self.points[..SAMPLES - 1].iter().enumerate() {
            let dabs = stroke.push(point, &mut field);
            self.accepted(id, &dabs, stroke.predict(1));
            expected.extend(dabs);
        }
        let first = expected.len();
        let up = stroke.finish_at_into(self.points[SAMPLES - 1], &mut field, &mut expected);
        self.accepted(SAMPLES - 1, &expected[first..], up);
        (field, expected)
    }

    fn sample_preview(&self, expected: &[Dab], data: &mut Measurements) -> usize {
        let mut output = Vec::with_capacity(expected.len());
        let mut predicted = Vec::with_capacity(256);
        let mut predicted_count = 0;
        let start = Instant::now();
        let mut sampler =
            PreviewSampler::new(self.brush.clone(), self.tool, COLOR, SEED, self.size);
        sampler.push_into(self.points[0], &mut output);
        let mut total = elapsed_ns(start);
        data.push("preview_down", total);
        self.accepted(0, &output, sampler.predict(1));
        let mut count = 1;
        for id in 1..=MOVES {
            let first = output.len();
            let start = Instant::now();
            sampler.push_into(self.points[id], &mut output);
            let ns = elapsed_ns(start);
            data.push("preview_move", ns);
            total += ns;
            self.accepted(id, &output[first..], sampler.predict(1));
            count += 1;
            predicted.clear();
            let start = Instant::now();
            sampler.predict_into(PREDICTION_US, &mut predicted);
            data.push("preview_predict", elapsed_ns(start));
            predicted_count += std::hint::black_box(predicted.as_slice()).len();
        }
        let first = output.len();
        let start = Instant::now();
        let up = sampler.finish_sample_into(self.points[SAMPLES - 1], &mut output);
        let lift = elapsed_ns(start);
        self.accepted(SAMPLES - 1, &output[first..], up);
        count += 1;
        data.push("preview_lift", lift);
        data.push("preview_trace", total + lift);
        assert_eq!(count, SAMPLES);
        same_dabs(&output, expected, "preview");
        data.preview_accepted += count;
        predicted_count
    }

    fn sample_raster(
        &self,
        field: &mut Field<'_>,
        expected: &[Dab],
        data: &mut Measurements,
        scalar: bool,
    ) {
        let mut output = Vec::with_capacity(expected.len());
        let start = Instant::now();
        let mut pen = Stroke::new(self.brush.clone(), self.tool, COLOR, SEED);
        if scalar {
            pen = pen.scalar_reference();
        }
        pen.push_into(self.points[0], field, &mut output);
        let mut total = elapsed_ns(start);
        data.push("raster_down", total);
        self.accepted(0, &output, pen.predict(1));
        let mut count = 1;
        for id in 1..=MOVES {
            let first = output.len();
            let start = Instant::now();
            pen.push_into(self.points[id], field, &mut output);
            let ns = elapsed_ns(start);
            data.raster_move(ns, output.len() - first);
            total += ns;
            self.accepted(id, &output[first..], pen.predict(1));
            count += 1;
        }
        let first = output.len();
        let start = Instant::now();
        let up = pen.finish_at_into(self.points[SAMPLES - 1], field, &mut output);
        let lift = elapsed_ns(start);
        self.accepted(SAMPLES - 1, &output[first..], up);
        count += 1;
        data.push("raster_lift", lift);
        data.push("raster_trace", total + lift);
        assert_eq!(count, SAMPLES);
        same_dabs(&output, expected, "raster");
        data.raster_accepted += count;
    }

    pub fn measure(&self, base: &[Color]) -> Row {
        let (reference, expected) = self.reference(base);
        let (changed, digest) = reference.written();
        let mut measured = Measurements::default();
        let paired = self.size == [3840, 2160] && self.zoom == 100;
        let mut scalar = Measurements::default();
        let mut page_peak = 0;
        let mut compared = 0;
        let mut mismatches = 0;
        // Warm up each path twice. Keep the first raster as the reference.
        let predicted = self.sample_preview(&expected, &mut Measurements::default());
        for index in 1..WARMUPS + REPEATS {
            let mut scratch = Measurements::default();
            let data = if index < WARMUPS {
                &mut scratch
            } else {
                &mut measured
            };
            let count = self.sample_preview(&expected, data);
            assert_eq!(predicted, count);
            for use_scalar in [index % 2 == 0, index % 2 != 0] {
                if use_scalar && !paired {
                    continue;
                }
                let mut field = Field::new(self.size, base, false);
                if use_scalar && index >= WARMUPS {
                    self.sample_raster(&mut field, &expected, &mut scalar, true);
                } else {
                    self.sample_raster(&mut field, &expected, data, use_scalar);
                }
                let (pixels, different) = field.compare(&reference);
                assert!(pixels >= changed);
                assert_eq!(
                    different, 0,
                    "{} {:?} {}% RGBA16 mismatch",
                    self.name, self.size, self.zoom
                );
                if !use_scalar {
                    if index >= WARMUPS {
                        compared += pixels;
                        mismatches += different;
                    }
                    page_peak = page_peak.max(field.page_high_bytes());
                }
            }
        }
        assert_eq!(measured.preview_accepted, REPEATS * SAMPLES);
        assert_eq!(measured.raster_accepted, REPEATS * SAMPLES);
        if paired {
            assert_eq!(scalar.raster_accepted, REPEATS * SAMPLES);
        }
        Row {
            preset: self.name,
            width: self.size[0],
            height: self.size[1],
            zoom_percent: self.zoom,
            brush_px: self.brush.size as u32,
            measured_inputs_per_path: REPEATS * SAMPLES,
            preview_received: measured.preview_accepted,
            raster_received: measured.raster_accepted,
            real_dabs_per_trace: expected.len(),
            predictive_dabs_per_trace: predicted,
            pixels_changed: changed,
            rgba16_digest: digest,
            rgba16_page_pixels_compared: compared,
            rgba16_mismatches: mismatches,
            page_payload_high_bytes: page_peak,
            cumulative_rss_high_bytes: peak_rss_bytes(),
            raster_move_activity: measured.activity(),
            timing: measured.summarize(),
            paired_scalar_timing: paired.then(|| scalar.summarize()),
        }
    }
}
