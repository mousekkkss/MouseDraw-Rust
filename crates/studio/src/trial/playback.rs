//! Synthetic input. Deadlines and observed instants use the
//! same monotonic clock. The period is exactly STEP microseconds, not a
//! measurement of a physical sensor. Slow frames collect more pending points.
//! Record every original call before entering pointer_at, even if it produces
//! no new ink. No per-point timestamps leave this recorder.
use super::{LAST, Outcome, Pointer};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Condvar, Mutex},
    time::Instant,
};

// Only the debug device-trial module has this clock. It can signal the
// existing non-blocking native descriptor, never access an App or GPU.
// One absolute deadline is armed at a time. If the owner is slow it will
// collect the entire due prefix before arming the next deadline.
#[derive(Default)]
struct Alarm {
    due: Option<Instant>,
    signals: u64,
    stopped: bool,
}

#[derive(Default)]
struct Slot {
    alarm: Mutex<Alarm>,
    changed: Condvar,
}

pub(super) type Notify = Arc<dyn Fn() + Send + Sync + 'static>;

struct Timer(Arc<Slot>);

impl Timer {
    fn start(wake: Notify) -> Outcome<Self> {
        let slot = Arc::new(Slot::default());
        let worker = slot.clone();
        std::thread::Builder::new().name("trial-input-clock".into()).spawn(move || {
            let mut alarm = worker.alarm.lock().unwrap();
            while !alarm.stopped {
                let Some(due) = alarm.due else {
                    alarm = worker.changed.wait(alarm).unwrap();
                    continue;
                };
                let remaining = due.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    alarm.due = None;
                    alarm.signals += 1;
                    // The Android callback only sets a latch and writes a
                    // nonblocking socket. Serialize this with disarm so a
                    // cancelled timer cannot publish a subsequent signal.
                    wake();
                } else {
                    alarm = worker.changed.wait_timeout(alarm, remaining).unwrap().0;
                }
            }
        }).map_err(|_| "thread")?;
        Ok(Self(slot))
    }

    fn set(&self, due: Option<Instant>) {
        let mut alarm = self.0.alarm.lock().unwrap();
        if alarm.due != due {
            alarm.due = due;
            self.0.changed.notify_one();
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        let mut alarm = self.0.alarm.lock().unwrap();
        alarm.stopped = true;
        self.0.changed.notify_one();
    }
}

#[derive(Default)]
pub(super) struct Stream {
    timer: Option<Timer>,
    // [owner packets, original samples] in control/import order per depth.
    by_phase: [[u64; 2]; 4],
}

impl Stream {
    pub(super) fn arm(&mut self, at: Instant, wake: Option<&Notify>) -> Outcome<()> {
        if self.timer.is_none() {
            self.timer = Some(Timer::start(wake.ok_or("wake")?.clone())?);
        }
        self.set(Some(at));
        Ok(())
    }

    pub(super) fn set(&self, due: Option<Instant>) {
        if let Some(timer) = &self.timer {
            timer.set(due);
        }
    }

    pub(super) fn packet(&mut self, sheet: usize, imported: bool, samples: usize) {
        let phase = &mut self.by_phase[(sheet - 1) * 2 + usize::from(imported)];
        phase[0] += 1;
        phase[1] += samples as u64;
    }

    pub(super) fn report(&self, report: &mut Value) {
        self.set(None);
        let signals = self.timer.as_ref().map_or(0, |t| t.0.alarm.lock().unwrap().signals);
        report["stream_signals"] = json!(signals);
        report["stream_wakes"] = json!(self.by_phase.iter().map(|p| p[0]).sum::<u64>());
        report["stream_samples"] = json!(self.by_phase.iter().map(|p| p[1]).sum::<u64>());
        report["stream_by_phase"] = json!(self.by_phase);
    }
}

// Equivalent to android::packet::ends_in_lift for this single pen stream.
// The ordinal zero is a Down, and only the final ordinal is an Up.
pub(super) fn lift_eligible(first: u64, through: u64, last: u64) -> bool {
    first > 0 && through == last && first <= last && (13..=48).contains(&(last - first + 1))
}

// A trajectory check for generated layers only. Include the actual sensor
// values and timestamps, but never the host frame times or packet boundaries.
pub(super) fn generated_path(key: u64, point: Pointer) -> u64 {
    let pair = |a: f32, b: f32| u64::from(a.to_bits()) | (u64::from(b.to_bits()) << 32);
    [
        point.id, point.source as u64, point.phase as u64, u64::from(point.buttons),
        point.time_us, pair(point.x, point.y), pair(point.pressure, point.tilt_x),
        pair(point.tilt_y, point.azimuth),
    ].into_iter().fold(key, |v, word| (v ^ word).wrapping_mul(0x100000001b3))
}

#[derive(Default)]
pub(super) struct Playback {
    samples: usize,
    largest_packet: usize,
    lift_eligible: usize,
    lift_accepted: usize,
    history_eligible: usize,
    history_accepted: usize,
    scheduled_to_packet: Vec<u64>,
    packet_to_pointer: Vec<u64>,
    scheduled_to_pointer: Vec<u64>,
    pointer_batch: Vec<u64>,
    scheduled_lift_to_settle: Vec<u64>,
}

fn us(start: Instant, end: Instant) -> Outcome<u64> {
    let elapsed = end.checked_duration_since(start).ok_or("clock")?;
    elapsed.as_micros().try_into().map_err(|_| "clock")
}

// Sort only after stopping the timed phase. The higher ranks of short
// sequences would simply relabel the maximum, so leave them unavailable.
fn summary(values: &mut Vec<u64>) -> Value {
    values.sort_unstable();
    let n = values.len();
    let rank = |p: usize| values[(n * p).div_ceil(100) - 1];
    let result = json!({
        "n": n,
        "p50_us": (n > 0).then(|| rank(50)),
        "p95_us": (n >= 20).then(|| rank(95)),
        "p99_us": (n >= 100).then(|| rank(99)),
        "max_us": values.last(),
    });
    values.clear();
    result
}

impl Playback {
    pub(super) fn new(strokes: usize) -> Self {
        // At most 272 strokes per phase. Reuse storage across both depths.
        let samples = strokes * (LAST as usize + 1);
        Self {
            scheduled_to_packet: Vec::with_capacity(samples),
            packet_to_pointer: Vec::with_capacity(samples),
            scheduled_to_pointer: Vec::with_capacity(samples),
            pointer_batch: Vec::with_capacity(samples),
            scheduled_lift_to_settle: Vec::with_capacity(strokes),
            ..Self::default()
        }
    }

    pub(super) fn point(&mut self, at: Instant, packet: Instant, delivered: Instant) -> Outcome<()> {
        self.scheduled_to_packet.push(us(at, packet)?);
        self.packet_to_pointer.push(us(packet, delivered)?);
        self.scheduled_to_pointer.push(us(at, delivered)?);
        Ok(())
    }

    pub(super) fn packet(&mut self, start: Instant, end: Instant, records: usize,
                         lift: bool, accepted: bool) -> Outcome<()> {
        self.samples += records;
        self.largest_packet = self.largest_packet.max(records);
        self.lift_eligible += usize::from(lift);
        self.lift_accepted += usize::from(lift && accepted);
        self.history_eligible += usize::from((6..=12).contains(&records));
        self.history_accepted += usize::from(!lift && accepted);
        self.pointer_batch.push(us(start, end)?);
        Ok(())
    }

    // The next driver tick that observes a committed stroke may be later
    // than its presentation. This is a scheduling bound, never a display time.
    pub(super) fn settled(&mut self, lift: Instant, now: Instant) -> Outcome<()> {
        self.scheduled_lift_to_settle.push(us(lift, now)?);
        Ok(())
    }

    pub(super) fn finish(&mut self, mut report: Value) -> Outcome<Value> {
        if self.samples != self.scheduled_lift_to_settle.len() * (LAST as usize + 1)
            || self.samples != self.scheduled_to_packet.len()
            || self.samples != self.packet_to_pointer.len()
            || self.samples != self.scheduled_to_pointer.len()
        {
            return Err("samples");
        }
        report["playback"] = json!({
            "samples": std::mem::take(&mut self.samples),
            "packets": self.pointer_batch.len(),
            "largest_packet": std::mem::take(&mut self.largest_packet),
            "lift_eligible": std::mem::take(&mut self.lift_eligible),
            "lift_accepted": std::mem::take(&mut self.lift_accepted),
            "history_eligible": std::mem::take(&mut self.history_eligible),
            "history_accepted": std::mem::take(&mut self.history_accepted),
            "scheduled_to_packet": summary(&mut self.scheduled_to_packet),
            "packet_to_pointer": summary(&mut self.packet_to_pointer),
            "scheduled_to_pointer": summary(&mut self.scheduled_to_pointer),
            "pointer_batch": summary(&mut self.pointer_batch),
            "scheduled_lift_to_settle": summary(&mut self.scheduled_lift_to_settle),
        });
        Ok(report)
    }
}
