//! A point is indivisible. Estimate a useful publication interval from
//! completed motion runs, without using the device's sample clock or the
//! time the UI spent waiting for a surface.
use std::time::{Duration, Instant};

#[derive(Copy, Clone)]
pub(super) struct Work {
    pub submitted: Instant,
    pub started: Instant,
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

    pub fn chunk(&self, pending: usize) -> usize {
        // Keep small or cheap runs contiguous. The first slot should show
        // useful progress after about half a 120 Hz period. The second gets
        // every remaining point, without a round trip to the display loop.
        if pending < 8 || (self.us_per_point == 0 && pending <= 12)
            || (self.us_per_point != 0 && self.us_per_point.saturating_mul(pending as u64) <= 6000)
        {
            return pending;
        }
        let target = if self.us_per_point == 0 { 8 } else { (4000 / self.us_per_point) as usize };
        target.clamp(pending.div_ceil(3).max(4), pending / 2)
    }
}
