//! Share one event-loop notification between background producers. The
//! UI thread is the only consumer. All data stays in the studio's queues.

use std::sync::atomic::{AtomicU8, Ordering};

const POSTED: u8 = 1;
const DIRTY: u8 = 2;

#[derive(Default)]
pub struct Wake {
    state: AtomicU8,
}

impl Wake {
    /// Called after publishing a result. Return true only for the producer
    /// responsible for posting a winit event. Once a frame is requested,
    /// later packets join that frame even if dispatch has already happened.
    pub fn notify(&self) -> bool {
        self.state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                Some(match state {
                    0 => POSTED | DIRTY,
                    other => other | DIRTY,
                })
            })
            == Ok(0)
    }

    /// Input or WM_PAINT can beat a queued notification. A stale event must
    /// not invalidate a second frame unless new work arrived in the meantime.
    pub fn dispatched(&self) -> bool {
        self.state.fetch_and(!POSTED, Ordering::AcqRel) & DIRTY != 0
    }

    /// Call immediately before polling the studio. A result arriving during
    /// that frame must be able to request another, including a final pen-up.
    pub fn begin_frame(&self) {
        self.state.fetch_and(!DIRTY, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_post_covers_a_burst_until_the_frame_starts() {
        let wake = Wake::default();
        assert!(wake.notify());
        for _ in 0..64 {
            assert!(!wake.notify());
        }
        assert!(wake.dispatched());
        for _ in 0..64 {
            assert!(!wake.notify());
        }
        wake.begin_frame();
        assert!(wake.notify());
        assert!(wake.dispatched());
    }

    #[test]
    fn input_frame_that_consumes_results_makes_old_events_harmless() {
        let wake = Wake::default();
        assert!(wake.notify());
        wake.begin_frame();
        assert!(!wake.dispatched());
        assert!(wake.notify());
    }

    #[test]
    fn result_during_input_frame_reuses_still_queued_event() {
        let wake = Wake::default();
        assert!(wake.notify());
        wake.begin_frame();
        assert!(!wake.notify());
        assert!(wake.dispatched());
        assert!(!wake.notify());
        wake.begin_frame();
        assert!(wake.notify());
    }
}
