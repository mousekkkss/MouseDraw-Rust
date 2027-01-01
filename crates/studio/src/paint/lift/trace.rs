//! Synthetic single-writer harness. Match the original (id, through) across
//! release and take. Both clocks start at exactly the same batch.submitted.
//! Measure before touching an offer and print only after leaving its lock.
use super::*;
use std::sync::OnceLock;

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some_and(|v| v == "1"))
}

pub(super) fn queued(t: &Trail, constrained: bool, window: Window) {
    if constrained && t.sent > MAX_POINTS && t.points.len() - t.sent <= MAX_AFTER_MOTION
        && t.spec.brush.paper_enabled() && enabled()
    {
        eprintln!("lean_step lift_queue id={} offset={} through={} limit={}",
            t.id, t.sent, t.points.len(), window.lift_limit());
    }
}

pub(super) struct Release {
    id: u64, through: usize, total: usize, waiting: usize, ns: u128,
}

pub(super) fn release(t: &Trail, compact: bool) -> Option<Release> {
    if !compact || t.in_flight == 0 || t.retry || t.seal_sent || !t.gaps.is_empty()
        || !enabled() { return None; }
    Some(Release {
        id: t.id, through: t.sent, total: t.points.len(), waiting: t.in_flight,
        ns: t.submitted?.elapsed().as_nanos(),
    })
}

impl Drop for Release {
    fn drop(&mut self) {
        eprintln!("lean_step lift_up id={} through={} total={} waiting={} up_ns={}",
            self.id, self.through, self.total, self.waiting, self.ns);
    }
}

pub(super) fn start(b: &Batch) -> Option<(usize, u128)> {
    if b.end || b.offset <= MAX_POINTS || b.retry || b.parallel || !b.compact || !enabled() {
        return None;
    }
    Some((b.offset + b.points.len(), b.submitted.elapsed().as_nanos()))
}

pub(super) fn finish(b: &Batch, through: usize, ns: u128, moved: bool) {
    eprintln!("lean_step lift_take id={} offset={} through={} take_ns={} moved={} final_through={} end={}",
        b.id, b.offset, through, ns, moved, b.offset + b.points.len(), b.end);
}
