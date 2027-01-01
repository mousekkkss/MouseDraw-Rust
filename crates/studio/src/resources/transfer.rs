//! Limit peak residency at a hot-to-cold boundary. A second undo can
//! arrive in the same frame as the first. In that case an idle spill
//! between the two history operations never had a chance to run.
use super::*;

// The low-memory platform flag is authoritative even when the scheduler
// has spare room. A zero report must still reject a read with no new job.
pub(super) fn read_limit(cap: usize, memory: Option<(u32, u32, bool)>) -> usize {
    match memory {
        Some((free, _, true)) => cap.min((free as usize).saturating_mul(MIB / 2)),
        _ => cap,
    }
}

fn fits(archive: &FrozenDocument, editor: &Editor, max: usize) -> bool {
    max >= MIB && archive.history_read(editor.doc()).restore_bytes() <= max - MIB
}

impl Desk {
    pub(super) fn precede_wide_read(&mut self, step: Repeat) -> bool {
        let Some((1..=384, 1..=512, _)) = self.memory else { return false; };
        let r = &mut self.resources;
        // A frame between keys may already have started the outgoing
        // spill. Claim its unadopted receipt instead of reading over the
        // resident it can release. A cancelled pair can also rejoin its
        // own write. Even two hot swaps back to the same revision change
        // the history ID, so neither path can rely on the cursor alone.
        let resume = r.cold.reading.is_none() && r.cold.repeat.is_none()
            && r.cold.saving.as_ref().is_some_and(|write| {
                let between = write.before_read.is_none() && write.expedited
                    && !write.early && r.cold.notice().is_some();
                (between || write.before_read == Some(step))
                    && self.editor.cold_snapshot(0).is_some_and(|(id, _)| id == write.id)
            });
        if r.limits.scratch == 0 || (r.cold.busy() && !resume) || self.now < r.cold.retry_at
            || self.editor.history_bytes() < 96 * MIB
            || !self.editor.can_undo() || !self.editor.can_redo() || !step.current(&self.editor)
        {
            return false;
        }
        // Consider only a genuinely readable destination. Shared layer
        // roots count just as they do in the actual read reservation.
        let available = read_limit(r.limits.bytes(), self.memory);
        if !r.cold.archive(step.id).is_some_and(|a| fits(a, &self.editor, available)) {
            return false;
        }
        if !resume && let Err(e) = r.begin_spill(&self.editor, &self.data, 0) {
            r.cold.retry_at = self.now + if Scheduler::queue_full(&e) { 0.25 } else { 20. };
            r.warning = e;
            return false;
        }
        let Some(write) = r.cold.saving.as_mut() else { return false; };
        // No paint worker may adopt this receipt. Only the history
        // transition below can release a resident after rechecking it.
        r.cold.pending = None;
        write.before_read = Some(step);
        r.cold.repeat = Some(step);
        self.message = "正在暂存上一条历史记录…".into();
        self.context.request_repaint();
        true
    }
}

impl Repeat {
    // Reversing direction, changing branch or a new platform alarm can
    // make the offer stale. Keep the warm original in all such cases.
    pub(super) fn can_park(self, r: &Resources, editor: &Editor, outgoing: &FrozenDocument,
        memory: Option<(u32, u32, bool)>) -> bool
    {
        let max = read_limit(r.limits.bytes(), memory);
        r.limits.scratch != 0 && r.cold.repeat == Some(self) && self.current(editor)
            && fits(outgoing, editor, max)
            && r.cold.archive(self.id).is_some_and(|a| fits(a, editor, max))
    }
}
