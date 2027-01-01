//! Keep pointer delivery and the one owner of the desk on Android's Looper.
//! Only an observed slow swap-chain wait justifies a worker. The activation
//! window expires without a timer. No extra requests or speculative frames.
use super::{App, Duration, Instant};
use std::sync::Arc;

type Wake = Arc<dyn Fn() + Send + Sync + 'static>;

#[derive(Default)]
pub(super) struct Intake {
    pub(super) wake: Option<Wake>,
    pub(super) held: Option<(Instant, Instant)>,
    stalled: Option<Instant>,
}

impl Intake {
    pub(super) fn observe(&mut self, acquired: Instant, delay: Duration, hz: f32) {
        // Approx. 4.17 ms at 60 Hz, 2.08 ms at 120 Hz. A surface with
        // immediate availability stays on its existing direct path.
        let hz = if hz.is_finite() { hz.clamp(24., 480.) } else { 60. };
        if delay >= Duration::from_secs_f32((0.25 / hz).clamp(0.002, 0.006)) {
            self.stalled = Some(acquired);
        }
    }

    pub(super) fn enabled(&self, now: Instant, focused: bool, low: bool,
                          memory: Option<(u32, u32, bool)>) -> bool {
        focused && !low && self.wake.is_some()
            && self.stalled.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(2))
            && memory.is_some_and(|(free, total, pressure)| !pressure && total > 512 && free >= 192)
    }
}

impl App {
    /// The Android bridge acknowledges a continuation separately from
    /// a submitted frame, an unconfigured surface or an acquire timeout.
    pub fn frame_pending(&self) -> bool { self.intake.held.is_some() }

    pub fn frame_ready(&self) -> bool {
        self.frame_pending() && self.display.as_ref().is_some_and(super::gpu::Display::acquire_ready)
    }

    pub(super) fn cancel_intake(&mut self) {
        self.intake.stalled = None;
        if let Some(target) = &mut self.display { target.cancel_acquire(); }
        if self.intake.held.take().is_some() {
            #[cfg(feature = "device-trial")]
            if let Some(trial) = &mut self.trial {
                trial.disarm_stream();
                trial.surface_counts[2] += 1;
            }
            // The fd callback will see that a held frame no longer exists.
            // A paused or destroyed window ignores this signal.
            if let Some(notify) = &self.intake.wake { notify(); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn use_a_helper_only_after_a_stall_and_release_it_on_pressure() {
        let now = Instant::now();
        let mut input = Intake::default();
        let available = Some((400, 2048, false));
        input.observe(now, Duration::from_millis(3), 60.);
        input.wake = Some(Arc::new(|| {}));
        assert!(!input.enabled(now, true, false, available));
        input.observe(now, Duration::from_millis(3), 120.);
        assert!(input.enabled(now, true, false, available));
        assert!(!input.enabled(now + Duration::from_secs(2), true, false, available));
        for memory in [None, Some((0, 1024, false)), Some((400, 512, false)), Some((400, 4096, true))] {
            assert!(!input.enabled(now, true, false, memory));
        }
        assert!(!input.enabled(now, false, false, available));
        assert!(!input.enabled(now, true, true, available));
        input.wake = None;
        assert!(!input.enabled(now, true, false, available));
    }

    #[test]
    fn held_frame_rearms_the_first_pen_even_if_a_non_ink_job_woke_first() {
        let mut app = App::new(Default::default(), true, None);
        let now = Instant::now();
        let calls = Arc::new(AtomicUsize::new(0));
        let out = calls.clone();
        let isolated = crate::wake::Wake::default();
        isolated.bind(Arc::new(move || { out.fetch_add(1, Ordering::Relaxed); }));
        app.desk.wake = isolated.clone();
        app.intake.held = Some((now, now));
        let mut rearmed = false;
        app.worker_ready(|| rearmed = true);
        assert!(rearmed && !app.desk.paint.busy());
        isolated.notify();
        isolated.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        app.intake.held = None;
        app.worker_ready(|| unreachable!());
        isolated.notify();
        assert_eq!(calls.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn pressure_pause_and_density_barriers_revoke_exactly_one_held_frame() {
        let data = tempfile::tempdir().unwrap();
        let mut app = App::new(data.path().to_owned(), true, None);
        let calls = Arc::new(AtomicUsize::new(0));
        let out = calls.clone();
        app.intake.wake = Some(Arc::new(move || { out.fetch_add(1, Ordering::Relaxed); }));
        let now = Instant::now();
        app.resize(800, 600, 1.);
        for step in 0..4 {
            app.intake.held = Some((now, now));
            app.intake.stalled = Some(now);
            assert!(app.frame_pending());
            assert!(!app.frame_ready());
            match step {
                0 => app.resize(800, 600, 1.5),
                1 => app.event(super::super::Event::MemoryPressure),
                2 => app.event(super::super::Event::Pause),
                _ => app.detach(),
            }
            assert!(!app.frame_pending() && app.intake.stalled.is_none());
            app.cancel_intake();
            assert_eq!(calls.load(Ordering::Relaxed), step + 1);
        }
    }
}
