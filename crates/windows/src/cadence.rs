//! Scheduling decisions are independent of HWND, device clocks and the GPU.
use std::time::{Duration, Instant};

/// A newly attached device may time out from its very first frame.
/// Keep the existing recovery delay until a frame was actually submitted.
/// A dormant window has no next deadline and must accept the next resize.
pub fn remaining_attempts(attempts: u32, before: u64, after: u64, delay: Option<Duration>) -> u32 {
    if before == after && delay.is_some() { attempts } else { 0 }
}

#[test]
fn device_recreation_without_a_submission_is_not_a_successful_recovery() {
    let pending = Some(Duration::from_millis(8));
    assert_eq!(remaining_attempts(3, 0, 0, pending), 3);
    assert_eq!(remaining_attempts(3, 0, 1, pending), 0);
    assert_eq!(remaining_attempts(3, u64::MAX, 0, pending), 0);
    assert_eq!(remaining_attempts(3, 0, 0, None), 0);
    assert_eq!(remaining_attempts(0, 20, 20, pending), 0);
}

/// Only constrain the window dimension that exceeds the adapter limit.
/// A minimized window waits for the next real size from the OS.
pub fn bounded_size(size:[u32;2],limit:u32)->Option<[u32;2]> {
    if limit==0 || size.contains(&0) || size[0].max(size[1])<=limit {return None;}
    Some(size.map(|n|n.min(limit)))
}

#[test]
fn a_window_size_recommendation_is_finite_and_idempotent(){
    for (initial,expected) in [
        ([20000,1140],[16384,1140]),
        ([1024,23000],[1024,16384]),
        ([u32::MAX,u32::MAX],[16384,16384]),
    ]{
        assert_eq!(bounded_size(initial,16384),Some(expected));
        assert_eq!(bounded_size(expected,16384),None);
    }
    assert_eq!(bounded_size([0,u32::MAX],4096),None);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Stale,
    Request,
    Draw,
}

/// High-rate WM_POINTER messages may never reach winit's normal window
/// callbacks. Post once on first contact and, only if WM_PAINT hasn't
/// serviced that batch, once when a later packet crosses a display period.
pub struct Pulse {
    enabled: bool,
    posted: bool,
    since: Option<Instant>,
    period: Duration,
}

impl Default for Pulse {
    fn default() -> Self {
        Self {
            enabled: false,
            posted: false,
            since: None,
            period: Duration::from_secs_f64(1.0 / 60.0),
        }
    }
}

impl Pulse {
    pub fn enable(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.begin_frame();
        }
    }

    pub fn rate(&mut self, mhz: u32) {
        self.period = Duration::from_secs_f64(1000.0 / f64::from(mhz.clamp(24_000, 1_000_000)));
    }

    pub fn contact(&mut self, now: Instant) -> bool {
        if !self.enabled {
            return false;
        }
        let first = self.since.is_none();
        let start = *self.since.get_or_insert(now);
        if self.posted || (!first && now.saturating_duration_since(start) < self.period) {
            return false;
        }
        self.posted = true;
        true
    }

    pub fn dispatch(&mut self, now: Instant) -> Action {
        if !std::mem::take(&mut self.posted) {
            return Action::Stale;
        }
        match self.since {
            None => Action::Stale,
            Some(t) if now.saturating_duration_since(t) >= self.period => Action::Draw,
            Some(_) => Action::Request,
        }
    }

    pub fn begin_frame(&mut self) {
        // Keep any post that is already in the winit queue. Its callback
        // can be reused if a fresh contact arrives before it is dispatched.
        self.since = None;
    }
}

#[derive(Debug, Default)]
pub enum Redraw {
    #[default]
    Idle,
    Pending(Instant),
    Covered,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Paint {
    Skip,
    Render(Option<Duration>),
}

impl Redraw {
    /// A catch-up frame cannot retract a queued WM_PAINT. Reuse that
    /// callback if something changes before it arrives.
    pub fn request(&mut self, now: Instant) -> bool {
        match self {
            Self::Pending(_) => false,
            Self::Covered => {
                *self = Self::Pending(now);
                false
            }
            Self::Idle => {
                *self = Self::Pending(now);
                true
            }
        }
    }

    pub fn cover(&mut self, now: Instant) -> Option<Duration> {
        if let Self::Pending(t) = *self {
            *self = Self::Covered;
            Some(now.saturating_duration_since(t))
        } else {
            None
        }
    }

    pub fn arrive(&mut self, now: Instant, required: bool) -> Paint {
        match std::mem::take(self) {
            Self::Covered if !required => Paint::Skip,
            Self::Pending(t) => Paint::Render(Some(now.saturating_duration_since(t))),
            _ => Paint::Render(None),
        }
    }
}

/// There can only be one query in the worker. Keep just the newest pending
/// target on the UI thread. Serial numbers disambiguate A -> B -> A changes.
pub struct Latest<T> {
    serial: u64,
    running: Option<u64>,
    pending: Option<(u64, T)>,
}

impl<T> Default for Latest<T> {
    fn default() -> Self {
        Self { serial: 0, running: None, pending: None }
    }
}

impl<T> Latest<T> {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    pub fn invalidate(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        self.pending = None;
    }

    pub fn request(&mut self, target: T) -> Option<(u64, T)> {
        self.invalidate();
        self.pending = Some((self.serial, target));
        self.launch()
    }

    fn launch(&mut self) -> Option<(u64,T)> {
        if self.running.is_some() {
            return None;
        }
        let next = self.pending.take()?;
        self.running = Some(next.0);
        Some(next)
    }

    pub fn complete(&mut self, id: u64) -> (bool, Option<(u64,T)>) {
        if self.running != Some(id) {
            return (false, None);
        }
        self.running = None;
        (id == self.serial, self.launch())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us(value: u64) -> Duration {
        Duration::from_micros(value)
    }

    #[test]
    fn continuous_eight_khz_input_never_posts_for_every_sample() {
        for mhz in [60_000, 120_000, 240_000] {
            let mut pulse = Pulse::default();
            pulse.enable(true);
            pulse.rate(mhz);
            let start = Instant::now();
            let mut last_draw = start;
            let mut draws = 0;
            let mut posts = 0;
            for sample in 0..8000 {
                let now = start + us(125 * sample);
                if !pulse.contact(now) {
                    continue;
                }
                posts += 1;
                match pulse.dispatch(now) {
                    Action::Request => assert_eq!(posts, draws * 2 + 1),
                    Action::Draw => {
                        assert!(now - last_draw >= pulse.period);
                        last_draw = now;
                        draws += 1;
                        assert_eq!(posts, draws * 2);
                        pulse.begin_frame();
                    }
                    Action::Stale => panic!("active contact was lost"),
                }
            }
            let expected = mhz / 1000;
            assert!(draws >= expected * 9 / 10 && draws <= expected);
            assert!(posts <= expected * 2 + 1);
        }
    }

    #[test]
    fn queued_contact_reuses_only_one_notification_until_dispatch() {
        let t = Instant::now();
        let mut pulse = Pulse::default();
        pulse.enable(true);
        pulse.rate(120_000);
        assert!(pulse.contact(t));
        for i in 1..1000 {
            assert!(!pulse.contact(t + us(i * 100)));
        }
        assert_eq!(pulse.dispatch(t + us(100_000)), Action::Draw);
        pulse.begin_frame();
        assert_eq!(pulse.dispatch(t + us(100_000)), Action::Stale);
    }

    #[test]
    fn timely_paint_invalidates_late_posts_and_new_input_can_reuse_them() {
        let t = Instant::now();
        let mut pulse = Pulse::default();
        pulse.enable(true);
        pulse.rate(120_000);
        assert!(pulse.contact(t));
        assert_eq!(pulse.dispatch(t), Action::Request);
        assert!(!pulse.contact(t + us(8333)));
        assert!(pulse.contact(t + us(8334)));
        pulse.begin_frame();
        assert_eq!(pulse.dispatch(t + us(9000)), Action::Stale);
        assert!(pulse.contact(t + us(9500)));
        pulse.begin_frame();
        assert!(!pulse.contact(t + us(30_000)));
        assert_eq!(pulse.dispatch(t + us(30_200)), Action::Request);
    }

    #[test]
    fn recovery_and_hidden_windows_suspend_pulses_without_replaying_old_contact() {
        let t = Instant::now();
        let mut pulse = Pulse::default();
        assert!(!pulse.contact(t));
        pulse.enable(true);
        assert!(pulse.contact(t));
        pulse.enable(false);
        assert!(!pulse.contact(t + us(40_000)));
        pulse.enable(true);
        assert_eq!(pulse.dispatch(t + us(50_000)), Action::Stale);
        assert!(pulse.contact(t + us(50_100)));
        assert_eq!(pulse.dispatch(t + us(50_200)), Action::Request);
    }

    #[test]
    fn first_request_clock_is_preserved_and_counted_once() {
        let t = Instant::now();
        let mut redraw = Redraw::default();
        assert!(redraw.request(t));
        assert!(!redraw.request(t + us(1000)));
        assert_eq!(redraw.arrive(t + us(1300), false), Paint::Render(Some(us(1300))));
        assert!(redraw.request(t + us(2000)));
        assert_eq!(redraw.cover(t + us(12_000)), Some(us(10_000)));
        assert_eq!(redraw.cover(t + us(13_000)), None);
        assert_eq!(redraw.arrive(t + us(14_000), false), Paint::Skip);
        assert_eq!(redraw.arrive(t + us(15_000), false), Paint::Render(None));
    }

    #[test]
    fn covered_paint_is_retained_for_exposure_deadline_and_fresh_samples() {
        let t = Instant::now();
        let mut redraw = Redraw::default();
        assert!(redraw.request(t));
        assert_eq!(redraw.cover(t + us(9000)), Some(us(9000)));
        assert_eq!(redraw.arrive(t + us(9100), true), Paint::Render(None));
        assert!(redraw.request(t + us(9200)));
        assert!(redraw.cover(t + us(18_000)).is_some());
        assert!(!redraw.request(t + us(18_100)));
        assert!(!redraw.request(t + us(18_200)));
        assert_eq!(redraw.arrive(t + us(18_300), false), Paint::Render(Some(us(200))));
    }

    #[test]
    fn monitor_burst_runs_only_first_and_latest_and_rejects_delayed_results() {
        let mut state = Latest::default();
        let (first, _) = state.request(0).unwrap();
        for target in 1..=1000 {
            assert!(state.request(target).is_none());
        }
        assert!(state.busy());
        let (current, next) = state.complete(first);
        assert!(!current);
        let (id, target) = next.unwrap();
        assert_eq!(target, 1000);
        assert_eq!(state.complete(first), (false, None));
        assert!(state.busy());
        assert_eq!(state.complete(id), (true, None));
        assert!(!state.busy());
    }

    #[test]
    fn reusing_a_monitor_after_suspend_cannot_accept_a_previous_reading() {
        let mut state = Latest::default();
        let (first, _) = state.request("A").unwrap();
        assert!(state.request("B").is_none());
        state.invalidate();
        assert!(state.request("A").is_none());
        let (current, next) = state.complete(first);
        assert!(!current);
        let (id, target) = next.unwrap();
        assert_eq!(target, "A");
        state.invalidate();
        assert_eq!(state.complete(id), (false, None));
        assert!(!state.busy());
    }
}
