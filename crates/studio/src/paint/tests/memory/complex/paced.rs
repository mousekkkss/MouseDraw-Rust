//! Synthetic host clock. Only worker pixels adopted by the editor at a
//! frame boundary count. There is no GPU, physical display or pen here.
use super::*;
use crate::desk::Desk;

const INPUT_HZ: u64 = 240;
const FRAME_HZ: u64 = 120;
const UP: u64 = 32;
const LIMIT: Duration = Duration::from_secs(90);

#[derive(Default, serde::Serialize)]
pub(super) struct Contact {
    index: usize,
    events: u64,
    frames: u64,
    skipped_frames: u64,
    prefixes: u64,
    first_prefix_ack: Option<usize>,
    first_ink_us: Option<u64>,
    first_ink_peak_kib: Option<usize>,
    first_motion_us: u64,
    pub(super) lift_us: u64,
    pub(super) total_us: u64,
    max_dispatch_late_us: u64,
    pub(super) peak_backlog: usize,
    pressure_injected: bool,
    retried: bool,
    cancelled: bool,
    // Frame samples are specific to this contact. Kernel high-water marks
    // include all earlier stages of this isolated test process.
    frame_rss_kib: usize,
    frame_vm_kib: usize,
    rss_hwm_kib: usize,
    vm_peak_kib: usize,
}

impl Contact {
    fn memory(&mut self) {
        let [rss, hwm, vm, peak] = counters(["VmRSS:", "VmHWM:", "VmSize:", "VmPeak:"]);
        self.frame_rss_kib = self.frame_rss_kib.max(rss);
        self.frame_vm_kib = self.frame_vm_kib.max(vm);
        self.rss_hwm_kib = self.rss_hwm_kib.max(hwm);
        self.vm_peak_kib = self.vm_peak_kib.max(peak);
    }

    fn check(&mut self, desk: &Desk, start: Instant) {
        let paint = &desk.paint;
        self.peak_backlog = self.peak_backlog.max(paint.backlog());
        let retried = paint.trim_after_shortage || paint.trails.front().is_some_and(|t| t.retry);
        self.cancelled |= paint.refused_contact;
        if retried && !self.retried {
            self.retried = true;
            self.memory();
            eprintln!("paced_pressure index={} retries=1 cancelled={} events={} peak_kib={}",
                self.index, self.cancelled, self.events, self.vm_peak_kib);
        }
        let reason = if self.cancelled {
            "cancelled"
        } else if !paint.worker_available() {
            "worker_lost"
        } else if start.elapsed() >= LIMIT {
            "timeout"
        } else {
            return;
        };
        self.memory();
        eprintln!("paced_abort reason={reason} index={} events={} frames={} prefixes={} retries={} cancelled={} backlog={} rss_hwm_kib={} vm_peak_kib={}",
            self.index, self.events, self.frames, self.prefixes, usize::from(self.retried),
            self.cancelled, paint.backlog(), self.rss_hwm_kib, self.vm_peak_kib);
        panic!("paced worker failed: {reason}");
    }

    fn packet(&mut self, desk: &mut Desk, start: Instant) {
        self.events += 1;
        self.check(desk, start);
        desk.paint.packet_complete(&mut desk.editor, &mut desk.timing, Instant::now());
        self.check(desk, start);
    }
}

// Acknowledging a movement need not create a dab, especially for wide tips.
// Find the earliest possible motion outside the measured interval without
// drawing a reference image or retaining any additional document pages.
pub(super) fn prepare(desk: &mut Desk, spec: &StrokeSpec, point: &impl Fn(u64) -> InkPoint) -> usize {
    assert!(desk.paint.worker_available() && !desk.paint.busy());
    assert_eq!(desk.paint.backlog(), 0);
    let _ = desk.editor.take_change();
    let doc = desk.editor.doc();
    let mut sampler = PreviewSampler::new(
        spec.brush.clone().at_contact(spec.tool, doc.depth == Depth::Sixteen),
        spec.tool, spec.color, spec.seed, doc.dimensions(),
    );
    let mut dabs = Vec::new();
    sampler.push_into(point(0), &mut dabs);
    for t in 1..UP {
        dabs.clear();
        sampler.push_into(point(t), &mut dabs);
        if !dabs.is_empty() {
            return t as usize + 1;
        }
    }
    UP as usize + 1
}

fn due(index: u64, hz: u64) -> Duration {
    Duration::from_nanos((index * 1_000_000_000).div_ceil(hz))
}

fn us(d: Duration) -> u64 {
    d.as_micros() as u64
}

pub(super) fn drive(
    desk: &mut Desk, point: &impl Fn(u64) -> InkPoint, index: usize,
    start: Instant, first_mark: usize, pressure_injected: bool,
) -> Contact {
    let base = desk.now;
    let mut row = Contact { index, pressure_injected, ..Default::default() };
    row.packet(desk, start); // Down was submitted by the shared harness.
    row.memory();
    let mut next = 1;
    let mut frame = 1;
    let mut last_visible = 0;
    let mut motion = None;
    let mut release = None;
    loop {
        // Absolute times prevent drift. A late host dispatches every input
        // separately in order and consumes just one actual frame opportunity.
        let display = start + due(frame, FRAME_HZ);
        let wake = if next <= UP { display.min(start + due(next, INPUT_HZ)) } else { display };
        if let Some(delay) = wake.checked_duration_since(Instant::now()) {
            std::thread::sleep(delay);
        }
        row.check(desk, start);
        while next <= UP {
            let received = Instant::now();
            let Some(late) = received.checked_duration_since(start + due(next, INPUT_HZ)) else {
                break;
            };
            row.max_dispatch_late_us = row.max_dispatch_late_us.max(us(late));
            if next == UP {
                release = Some(received);
                desk.paint.release_at(&mut desk.editor, point(next), received);
                let trail = desk.paint.trails.front().expect("missing active contact");
                assert!(trail.points.iter().copied().eq((0..UP).map(point)));
                assert_eq!(trail.up, Some(point(UP)));
            } else {
                motion.get_or_insert(received);
                desk.paint.point(&mut desk.editor, point(next));
            }
            row.packet(desk, start);
            next += 1;
        }
        if Instant::now() < display {
            continue;
        }

        desk.paint.before_acquire(&mut desk.editor, &mut desk.timing);
        row.check(desk, start);
        desk.wake.begin();
        desk.paint.poll(&mut desk.editor, &mut desk.timing);
        row.check(desk, start);
        desk.frame_count += 1;
        desk.now = base + start.elapsed().as_secs_f64();
        if std::mem::take(&mut desk.paint.trim_after_shortage) {
            desk.event(crate::Event::MemoryPressure);
        }
        desk.poll_resources();
        desk.paint.before_canvas(&mut desk.editor, &mut desk.timing);
        row.check(desk, start);
        let dirty = match desk.editor.take_change() {
            Change::None => false,
            Change::Tiles(keys) => !keys.is_empty(),
            Change::All => true,
        };
        let end = Instant::now();
        row.frames += 1;
        let elapsed_slots = (end.duration_since(start).as_nanos() * FRAME_HZ as u128
            / 1_000_000_000) as u64;
        row.skipped_frames += elapsed_slots.saturating_sub(frame);
        frame = elapsed_slots + 1;
        row.memory();

        // First dirty worker reply visible to the application. A late
        // contact may publish only at the seal. This excludes the cursor
        // and any predicted overlay, and does not time the GPU scanout.
        if dirty && row.first_ink_us.is_none()
            && desk.paint.trails.front().is_none_or(|t| !t.retry && t.ack > 0)
        {
            row.first_ink_us = Some(us(end.duration_since(start)));
            row.first_ink_peak_kib = Some(row.frame_rss_kib);
        }
        if let Some(t) = desk.paint.trails.front() {
            if !t.retry && dirty && t.ack >= first_mark && t.ack > last_visible {
                if row.prefixes == 0 {
                    row.first_motion_us = us(end.duration_since(motion.expect("motion prefix")));
                    row.first_prefix_ack = Some(t.ack);
                }
                last_visible = t.ack;
                row.prefixes += 1;
            }
            continue;
        }

        // A cancelled trail also disappears from the queue. Only accept
        // a real terminal worker reply and the original hardware up.
        assert_eq!(row.events, UP + 1);
        assert_eq!(desk.paint.committed as usize, index + 1);
        assert_eq!(row.frames + row.skipped_frames, elapsed_slots);
        assert_eq!(desk.paint.backlog(), 0);
        assert!(!desk.editor.drawing());
        if row.prefixes == 0 {
            assert!(dirty, "no movement or final worker pixels");
            row.first_motion_us = us(end.duration_since(motion.expect("missing move")));
        }
        row.lift_us = us(end.duration_since(release.expect("missing hardware up")));
        row.total_us = us(end.duration_since(start));
        if pressure_injected || row.retried {
            eprintln!("paced_pressure index={index} injected={pressure_injected} retries={} cancelled={} committed=true",
                usize::from(row.retried), row.cancelled);
        }
        return row;
    }
}

fn p95(values: &[u64]) -> Option<u64> {
    if values.len() < 20 {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    Some(sorted[(sorted.len() * 95).div_ceil(100) - 1])
}

pub(super) fn report(rows: &[Contact]) {
    let motion: Vec<_> = rows.iter().map(|r| r.first_motion_us).collect();
    let lift: Vec<_> = rows.iter().map(|r| r.lift_us).collect();
    eprintln!("paced_paint {}", serde_json::json!({
        "scope": "synthetic_host_worker_frames",
        "input_hz": INPUT_HZ, "frame_hz": FRAME_HZ, "n": rows.len(),
        "events": rows.iter().map(|r| r.events).sum::<u64>(),
        "frames": rows.iter().map(|r| r.frames).sum::<u64>(),
        "skipped_frames": rows.iter().map(|r| r.skipped_frames).sum::<u64>(),
        "prefixes": rows.iter().map(|r| r.prefixes).sum::<u64>(),
        "retries": rows.iter().filter(|r| r.retried).count(),
        "cancelled": rows.iter().filter(|r| r.cancelled).count(),
        "peak_backlog": rows.iter().map(|r| r.peak_backlog).max(),
        "rss_hwm_kib": rows.iter().map(|r| r.rss_hwm_kib).max(),
        "vm_peak_kib": rows.iter().map(|r| r.vm_peak_kib).max(),
        "frame_rss_kib": rows.iter().map(|r| r.frame_rss_kib).max(),
        "frame_vm_kib": rows.iter().map(|r| r.frame_vm_kib).max(),
        "first_motion_us": motion, "lift_us": lift,
        "first_motion_p95_us": p95(&motion), "lift_p95_us": p95(&lift),
        "contacts": rows,
    }));
}

#[test]
fn paced_slots_and_small_sample_reporting() {
    assert_eq!(due(2, INPUT_HZ), due(1, FRAME_HZ));
    assert_eq!(due(240, INPUT_HZ), Duration::from_secs(1));
    assert_eq!(due(UP, INPUT_HZ), Duration::from_nanos(133_333_334));
    let values: Vec<u64> = (1..=101).rev().collect();
    assert_eq!(p95(&values[..19]), None);
    assert_eq!(p95(&values[81..]), Some(19));
    assert_eq!(p95(&values), Some(96));
}
