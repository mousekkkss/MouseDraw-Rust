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
        // Two slots cover approximately a 120 Hz period. Preserve grouping
        // for raster kernels instead of publishing a fresh tile per sample.
        let target = match self.us_per_point {
            0 => 8,
            us => (4000 / us).clamp(4, 24) as usize,
        };
        if pending <= target + 1 {
            pending
        } else {
            target
        }
    }
}
