//! A point is indivisible. Estimate a useful publication interval from
//! completed motion runs, without using the device's sample clock or the
//! time the UI spent waiting for a surface.
use std::time::{Duration, Instant};

// Leave the rest of the refresh interval for adoption and compositing.
// Bound both publication overhead at high Hz and latency on slow panels.
pub(super) fn prefix_us(hz: f32) -> u64 {
    ((480_000. / hz) as u64).clamp(2_000, 6_000)
}

#[derive(Copy, Clone)]
pub(super) struct Work {
    pub submitted: Instant,
    pub started: Instant,
    // Only a successful suffix handoff can extend a queued packet. The
    // original through-count separates its two publication instants.
    #[cfg(feature = "diagnostics")]
    pub lift_suffix: Option<(usize, Instant)>,
}

#[derive(Default)]
pub(super) struct Pacing {
    us_per_point: u64,
}
impl Pacing {
    pub fn observe(&mut self, count: usize, elapsed: Duration) {
        // A down includes setup; a single move is also a poor predictor.
        if count < 2 {
            return;
        }
        let cost = (elapsed.as_micros() / count as u128).clamp(1, 100_000) as u64;
        self.us_per_point = match self.us_per_point {
            0 => cost,
            old if cost > old => (old + cost) / 2,
            old => (3 * old + cost) / 4,
        };
    }

    pub fn chunk(&self, pending: usize, budget_us: u64, sixteen: bool) -> usize {
        // Avoid speculative splitting at 8 bits until actual brush cost
        // warrants it. The second slot always gets the complete remainder.
        if pending < 8 || (self.us_per_point == 0 && (!sixteen || pending <= 12))
            || (self.us_per_point != 0 && self.us_per_point.saturating_mul(pending as u64) <= budget_us * 3 / 2)
        {
            return pending;
        }
        let target = budget_us.checked_div(self.us_per_point).unwrap_or(8) as usize;
        target.clamp(pending.div_ceil(3).max(4), pending / 2)
    }
}
