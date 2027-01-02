//! Generated layered pen trials only. Attribute CPU spans to the first
//! projection of input samples, without polling the GPU or reading pixels.
use super::{Contact, Frame, Lane, Monitor};
use std::{cell::Cell, collections::VecDeque, time::Instant};
use serde::Serialize;

impl Monitor {
    pub(crate) fn begin_pen_trial(&mut self, layered: bool) {
        self.begin_trial();
        if layered && let Some(session) = self.session() {
            session.frame_work = Some(Box::default());
        }
    }
}

// The renderer and desk execute on the same owner after acquisition.
// A new before_frame always replaces the slot, even after a failed draw.
#[derive(Clone, Copy, Default)]
struct Cuts {
    backlog: Option<usize>,
    scheduled: bool,
    gpu: Option<mousedraw_composite_gpu::Stats>,
    at: [Option<Instant>; 4],
}
thread_local! {
    static DRAW: Cell<Option<Cuts>> = const { Cell::new(None) };
}
pub(super) fn arm(enabled: bool) {
    DRAW.set(enabled.then(Cuts::default));
}
fn update(f: impl FnOnce(&mut Cuts)) {
    if let Some(mut c) = DRAW.take() {
        f(&mut c);
        DRAW.set(Some(c));
    }
}
pub(crate) fn canvas(gpu: bool, backlog: usize) {
    update(|c| {
        c.backlog = Some(backlog);
        c.scheduled = gpu;
    });
}
pub(crate) fn begin_callbacks() { update(|c| c.at[0] = Some(Instant::now())); }
pub(crate) fn end_callbacks() { update(|c| c.at[1] = Some(Instant::now())); }
pub(crate) fn begin_submit() { update(|c| c.at[2] = Some(Instant::now())); }
pub(crate) fn end_submit(renderer: &egui_wgpu::Renderer) {
    update(|c| {
        c.at[3] = Some(Instant::now());
        // stats() can still describe an earlier scene after CPU fallback.
        if c.scheduled { c.gpu = mousedraw_composite_gpu::stats(renderer); }
    });
}

// Keep additive totals and maxima even for buckets with too few returns
// for a percentile. No per-frame timeline is stored or exported.
#[derive(Default, Serialize)]
struct Span(u64, u64);
impl Span {
    fn add(&mut self, us: u64) {
        self.0 += us;
        self.1 = self.1.max(us);
    }
}
#[derive(Default, Serialize)]
struct Bucket {
    frames: u64,
    raster_points: u64,
    preview_points: u64,
    preview_frames: u64,
    unprojected_points: u64,
    after_lift: u64,
    backlog_peak: usize,
    pending_peak: usize,
    gpu_frames: u64,
    hot_frames: u64,
    rebuilt_tiles: u64,
    upload_bytes: u64,
    batches: u64,
    early_ink: Span,
    acquire: Span,
    layout: Span,
    setup: Span,
    callbacks: Span,
    encode: Span,
    submit: Span,
    cleanup: Span,
    encode_and_submit: Span,
    present: Span,
    following_frames: u64,
    following_acquire: Span,
}

const NAMES: [&str; 6] = [
    "idle", "other", "waiting", "advance", "seal_only", "seal_advance",
];
#[derive(Default)]
pub(super) struct Capture {
    rows: [Bucket; NAMES.len()],
    previous: Option<usize>,
    cumulative: [u64; 4],
    first_acquire_us: u64,
    missing: u64,
}
impl Capture {
    pub(super) fn observe(&mut self, frame: &Frame, pen: &Lane, tracks: &VecDeque<Contact>) {
        let totals = [pen.drawn_by_raster, pen.drawn_by_preview, pen.observed_frames, pen.raw_no_frame];
        let [raster, preview, draws, unseen]: [u64; 4] =
            std::array::from_fn(|i| totals[i] - self.cumulative[i]);
        self.cumulative = totals;
        let prior = self.previous.take();
        let Some(Cuts { backlog: Some(backlog), gpu, at: [Some(a), Some(b), Some(c), Some(d)], .. }) = DRAW.take()
        else {
            self.missing += 1;
            return;
        };
        if !(frame.rendered <= a && a <= b && b <= c && c <= d && d <= frame.submitted) {
            self.missing += 1;
            return;
        }
        // "Advance" is new projection evidence for a Down or Move. Neither
        // a repeated preview nor the final seal by itself proves progress.
        let current = tracks.iter().find(|t| t.lane == 0);
        let group = if !frame.active || !frame.refresh.is_finite() || frame.refresh < 1. {
            0
        } else if let Some(contact) = current {
            2 + 2 * usize::from(contact.result.is_some()) + usize::from(raster + preview != 0)
        } else {
            1
        };
        let elapsed = |start: Instant, end: Instant| end.saturating_duration_since(start).as_micros() as u64;
        let wait = elapsed(frame.acquiring, frame.acquired);
        if let Some(id) = prior {
            // A long acquisition can follow a costly prior submission.
            // Do not link across independent trial phases.
            self.rows[id].following_frames += 1;
            self.rows[id].following_acquire.add(wait);
        } else {
            self.first_acquire_us = wait;
        }
        self.previous = Some(group);
        let row = &mut self.rows[group];
        row.frames += 1;
        row.raster_points += raster;
        row.preview_points += preview;
        row.preview_frames += draws;
        row.unprojected_points += unseen;
        row.backlog_peak = row.backlog_peak.max(backlog);
        if let Some(t) = current {
            row.after_lift += u64::from(t.lift.is_some());
            // On a terminal frame these are the original inputs retired
            // without projection evidence. Do not erase them on seal.
            row.pending_peak = row.pending_peak.max(t.outstanding.len());
        }
        if let Some(stats) = gpu {
            row.gpu_frames += 1;
            row.hot_frames += u64::from(stats.composited_tiles == 0 && stats.upload_bytes == 0);
            row.rebuilt_tiles += u64::from(stats.composited_tiles);
            row.upload_bytes += stats.upload_bytes;
            row.batches += u64::from(stats.batches);
        }
        row.early_ink.add(elapsed(frame.start, frame.acquiring));
        row.acquire.add(wait);
        row.layout.add(elapsed(frame.acquired, frame.rendered));
        // Cumulative boundaries sum exactly to the original encode_and_submit.
        // update_buffers includes preview, composition and any intermediate
        // queue submissions. submit times the final Queue::submit call only.
        let [a,b,c,d,end] = [a,b,c,d,frame.submitted].map(|t| elapsed(frame.rendered, t));
        row.setup.add(a);
        row.callbacks.add(b - a);
        row.encode.add(c - b);
        row.submit.add(d - c);
        row.cleanup.add(end - d);
        row.encode_and_submit.add(end);
        row.present.add(elapsed(frame.submitted, frame.returned));
    }

    pub(super) fn report(&self) -> serde_json::Value {
        let mut data = serde_json::json!({
            "missing": self.missing, "first_acquire_us": self.first_acquire_us,
        });
        for (key, row) in NAMES.into_iter().zip(&self.rows) {
            data[key] = serde_json::json!(row);
        }
        data
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{Phase, Sample, Source};
    use serde_json::json;
    use std::time::Duration;

    fn submit(m: &mut Monitor, start: Instant, wait: u64, revision: u64, backlog: usize) {
        let at = |us| start + Duration::from_micros(us);
        m.before_frame();
        m.canvas(9, revision, 1);
        canvas(true, backlog);
        update(|c| {
            c.at = [10, 14, 19, 25].map(|n| Some(at(wait + n)));
            c.gpu = Some(mousedraw_composite_gpu::Stats::default());
        });
        m.present(Frame {
            start, acquiring: at(2), acquired: at(2 + wait), rendered: at(7 + wait),
            submitted: at(27 + wait), returned: at(30 + wait), active: false, refresh: 60.,
        });
    }

    #[test]
    fn active_waits_and_terminal_receipts_are_not_new_projection_evidence() {
        let mut monitor = Monitor::default();
        monitor.begin_pen_trial(true);
        let start = Instant::now();
        let at = |n| start + Duration::from_millis(n);
        let sample = |n| Sample { received: at(n), device: None };
        let s = monitor.session().unwrap();
        let mut first = Contact::new(1, 9, Source::Pen);
        first.receive(&mut s.stats.lanes[0], Phase::Down, 1, sample(0));
        s.tracks.push_back(first);
        submit(&mut monitor, at(1), 20, 1, 1);
        monitor.ack(1, 1, 2, None, true, start);
        submit(&mut monitor, at(2), 30, 2, 0);
        // A second identical active frame cannot count the same point twice.
        submit(&mut monitor, at(3), 50, 2, 0);
        let s = monitor.session().unwrap();
        s.tracks[0].receive(&mut s.stats.lanes[0], Phase::Move, 2, sample(4));
        s.tracks[0].receive(&mut s.stats.lanes[0], Phase::Up, 2, sample(5));
        s.tracks[0].adopt(&mut s.stats.lanes[0], 2, 3, Some(true), false, at(6), at(7));
        submit(&mut monitor, at(8), 70, 3, 0);
        let s = monitor.session().unwrap();
        let mut last = Contact::new(2, 9, Source::Pen);
        last.receive(&mut s.stats.lanes[0], Phase::Down, 1, sample(9));
        last.receive(&mut s.stats.lanes[0], Phase::Up, 1, sample(10));
        last.adopt(&mut s.stats.lanes[0], 1, 4, Some(true), true, at(11), at(12));
        s.tracks.push_back(last);
        submit(&mut monitor, at(13), 90, 4, 0);
        submit(&mut monitor, at(14), 110, 4, 0);
        let report = monitor.end_trial().unwrap();
        let work = &report["frame_work"];
        assert_eq!(work["missing"], 0);
        assert_eq!(work["first_acquire_us"], 20);
        assert_eq!(work["waiting"]["frames"], 2);
        assert_eq!(work["waiting"]["hot_frames"], 2);
        assert_eq!(work["waiting"]["backlog_peak"], 1);
        assert_eq!(work["waiting"]["pending_peak"], 1);
        assert_eq!(work["waiting"]["callbacks"], json!([8,4]));
        assert_eq!(work["waiting"]["submit"], json!([12,6]));
        assert_eq!(work["waiting"]["encode_and_submit"], json!([40,20]));
        assert_eq!(work["waiting"]["following_acquire"], json!([100,70]));
        assert_eq!(work["advance"]["raster_points"], 1);
        assert_eq!(work["seal_only"]["unprojected_points"], 1);
        assert_eq!(work["seal_only"]["pending_peak"], 1);
        assert_eq!(work["seal_only"]["backlog_peak"], 0);
        assert_eq!(work["seal_advance"]["raster_points"], 1);
        assert_eq!(work["seal_advance"]["following_acquire"], json!([110,110]));
        assert_eq!(work["idle"]["frames"], 1);
        assert_eq!(work["idle"]["following_frames"], 0);
        assert_eq!(report["aggregate"]["frames"]["interactive"][0]["frames"], 5);
    }

    #[test]
    fn ordinary_trial_stays_unarmed_and_missing_draws_are_not_hot_frames() {
        let mut monitor = Monitor::default();
        monitor.begin_pen_trial(false);
        monitor.before_frame();
        canvas(true, 3);
        assert!(DRAW.take().is_none());
        assert!(monitor.end_trial().unwrap().get("frame_work").is_none());
        monitor.begin_pen_trial(true);
        let t = Instant::now();
        monitor.before_frame();
        monitor.present(Frame {
            start:t, acquiring:t, acquired:t, rendered:t, submitted:t, returned:t,
            active:false, refresh:60.,
        });
        let report = monitor.end_trial().unwrap();
        assert_eq!(report["frame_work"]["missing"], 1);
        assert_eq!(report["frame_work"]["idle"]["hot_frames"], 0);
    }
}
