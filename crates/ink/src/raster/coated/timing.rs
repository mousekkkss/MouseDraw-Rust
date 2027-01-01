//! Wall time attribution for synthetic large-tip runs only. Sum the
//! unclassified intervals as well, including fallbacks and early returns.
//! Production builds do not include this module or any instrumented calls.
use std::time::{Duration, Instant};

pub(super) struct Timing {
    last: Option<Instant>,
    intervals: [Duration; 7],
    seal: bool,
    shared: bool,
    words: usize,
    projected: usize,
}

impl Timing {
    pub(super) fn new(active: bool, seal: bool, shared: bool) -> Self {
        let on = active && std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some();
        Self { last: on.then(Instant::now), intervals: [Duration::ZERO; 7], seal,
            shared, words: 0, projected: 0 }
    }

    #[inline]
    pub(super) fn span(&mut self, n: usize) {
        self.words += n;
        self.mark(0);
    }

    #[inline]
    pub(super) fn target(&mut self, n: usize) {
        self.projected += n;
        self.mark(4);
    }

    #[inline]
    pub(super) fn mark(&mut self, slot: usize) {
        if let Some(last) = self.last {
            let now = Instant::now();
            self.intervals[slot] += now.saturating_duration_since(last);
            self.last = Some(now);
        }
    }
}

impl Drop for Timing {
    fn drop(&mut self) {
        if self.last.is_none() { return; }
        use std::io::Write;
        self.mark(0);
        let [misc, paper, seed, ink, target, blend, frame] = self.intervals.map(|n| n.as_micros());
        let _ = writeln!(std::io::stderr().lock(),
            "lean_step coat_time seal={} shared={} words={} projected={} misc_us={misc} paper_us={paper} seed_us={seed} ink_us={ink} target_us={target} blend_us={blend} frame_us={frame}",
            self.seal, self.shared, self.words, self.projected);
    }
}
