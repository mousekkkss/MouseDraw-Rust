//! A failed wide contact gets one exact replay. If the previous large
//! plane is already being written, give that specific receipt a chance
//! to return the old pages first. Never wait on a worker or start IO here.
use super::{Editor, Instant, Duration, Paint, Tool, Trail};
use crate::resources::ParkNotice;

// A paused scheduler or stalled disk must not hold the input log forever.
// Count only time the replay could otherwise have run, never pen-down time.
const MAX_WAIT: Duration = Duration::from_secs(2);

pub(super) struct Wait {
    notice: ParkNotice,
    started: Option<Instant>,
    #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
    id: u64,
}

impl Wait {
    pub(super) fn eligible(t: &Trail, editor: &Editor, pending: Option<&ParkNotice>) -> Option<Self> {
        let notice = Self::candidate(t, editor, pending)?;
        Some(Self {
            started: notice.first_refusal(), notice,
            #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
            id: t.id,
        })
    }

    pub(super) fn candidate(t: &Trail, editor: &Editor, pending: Option<&ParkNotice>) -> Option<ParkNotice> {
        if !t.initial_compact_serial || !t.initial_constrained || t.retry
            || t.spec.tool != Tool::Brush || t.spec.brush.size < 4096.
            || t.history.is_some() || editor.doc().edit_mask
        {
            return None;
        }
        pending.filter(|p| p.large_previous_plane(editor)).cloned()
    }

    // The producer keeps processing input while the worker tries to
    // recover one page. Charge the same deadline as the fallback replay.
    #[cold]
    pub(super) fn reclaim(notice: &ParkNotice, ticket: &std::sync::Weak<()>, _id: u64) -> bool {
        #[cfg(test)]
        let start = Instant::now();
        let ready = notice.wait_for_return(ticket, MAX_WAIT / 2);
        #[cfg(test)]
        if std::env::var_os("MD_TEST_RECOVERY_COUNTS").is_some() {
            eprintln!("page_return {_id} {} {}", start.elapsed().as_micros(), u8::from(ready));
        }
        ready
    }

    pub(super) fn start(&mut self, editor: &Editor) {
        if self.started.is_none() {
            self.started = Some(Instant::now());
            self.report("pending", editor);
        }
    }

    fn remaining(&self) -> Option<Duration> {
        Some(MAX_WAIT.saturating_sub(self.started?.elapsed()))
    }

    fn done(&mut self, editor: &mut Editor) -> bool {
        let before = editor.history_bytes();
        if !self.notice.poll(editor) {
            self.report(if editor.history_bytes() < before { "parked" } else { "retired" }, editor);
            return true;
        }
        if self.remaining() == Some(Duration::ZERO) {
            self.report("timeout", editor);
            return true;
        }
        false
    }

    pub(super) fn report(&self, _reason: &str, _editor: &Editor) {
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        if std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some() {
            eprintln!("lean_step replay_wait id={} reason={} wait_us={} park={} used={}",
                self.id, _reason, self.started.map_or(0, |at| at.elapsed().as_micros()),
                _editor.parked().count(), _editor.history_bytes());
        }
    }
}

impl Paint {
    pub(super) fn check_recovery(&mut self, editor: &mut Editor) -> bool {
        if self.recovery.as_mut().is_some_and(|wait| wait.done(editor)) {
            self.recovery = None;
            return true;
        }
        false
    }

    /// Resource polling can retire a failed or cancelled receipt after
    /// this frame has already drained paint replies. There may be no
    /// further wake. Resume immediately, through the same ordered lane.
    pub(crate) fn resume_after_spill(&mut self, editor: &mut Editor) {
        if self.check_recovery(editor) { self.dispatch(editor); }
    }

    pub(crate) fn recovery_wake(&self) -> Option<Duration> {
        self.recovery.as_ref()?.remaining()
    }
}

#[cfg(test)]
mod tests;
