//! Overlap one imminent large undo write with the last raster packet.
//! Neither the speculative writer nor its receipt can publish a history
//! entry. Only the editor can do that, when it commits the actual stroke.
use super::*;
use mousedraw_canvas::tiles::BYTES;

impl ColdHistory {
    fn early_id(&self) -> Option<HistoryId> {
        self.saving.as_ref().filter(|job| job.early).map(|job| job.id)
    }

    #[cfg(test)]
    pub(crate) fn early_status(&self, editor: &Editor) -> Option<(HistoryId, bool)> {
        Some((self.early_id()?, self.needs_watchdog(editor)))
    }

    pub(super) fn needs_watchdog(&self, editor: &Editor) -> bool {
        self.reading.is_some() || self.repeat.is_some()
            || self.saving.as_ref().is_some_and(|job| {
                // Once the storage worker is done only the pen can progress.
                !(job.early && job.task.is_finished() && editor.preparing(job.id))
            })
    }
}

impl Desk {
    fn protect_project_io(&self) -> bool {
        let p = &self.projects;
        p.current.io.busy() || p.awaiting_open() || p.launch.is_some()
            || p.archiving.is_some() || p.closing.is_some() || p.leaving.is_some()
            || p.picking.is_some() || p.tabs.iter().any(|tab| tab.busy() || tab.file.io.busy())
    }

    pub(super) fn poll_early_spill(&mut self, pool: &Scheduler, hot: usize, no_read: bool) {
        let cold = &self.resources.cold;
        let active = cold.early_id();
        // A 96 MiB before-image can collide with the next split writer
        // before the OS reports low RAM. Offer only a confirmed terminal
        // packet over an already wide plane. Never delay or change a dab.
        let trimmed = self.low_memory() && self.paint.large_ending(&self.editor, false);
        let wide = !trimmed && self.memory.is_some_and(|(free, total, alarm)| {
            !alarm && (192..=total).contains(&free) && total <= 1024
                && self.paint.large_ending(&self.editor, true)
        });
        if let Some(id) = active {
            if cold.archive(id).is_some() { return; }
            // A successful seal leaves exactly this oldest resident. A
            // cancellation, replay or history exchange cannot inherit it.
            if !self.editor.preparing(id) {
                if self.editor.cold_snapshot(0).is_none_or(|(key, _)| key != id) {
                    self.resources.cold.interrupt_preparation();
                }
                // A committed entry already needs the regular write.
                // Do not cancel it just to immediately submit it again.
                return;
            }
        } else if cold.busy() || cold.withdrawn.is_some() || self.now < cold.retry_at
            || self.resources.limits.scratch == 0 || !self.resources.compact()
            || (!trimmed && !wide)
            || self.editor.history_bytes() != 0 || self.resources.spool.is_none()
            || self.editor.waiting_for(false).and_then(|id| cold.archive(id)).is_none()
        {
            return;
        }
        // A recent trim can make a large spill urgent. The actual OS low
        // flag and the scheduler's emergency free-memory floor still win.
        let free = self.memory.and_then(|(free, total, low)| {
            (!low && total > 0 && free <= total).then_some(free)
        }).unwrap_or(0);
        if free < 192 || self.resources.adaptive.defer_early_spill() || !self.raw.focused
            || !no_read || cold.reading.is_some() || cold.repeat.is_some() || self.protect_project_io()
        {
            self.resources.cold.interrupt_preparation();
            return;
        }
        if active.is_some() { return; }
        let stats = pool.stats();
        if stats.running != 0 || stats.queued_by_priority[Priority::Interactive as usize] != 0
            || stats.queued_by_priority[Priority::Save as usize] != 0
        {
            return;
        }
        let bytes = (free as usize).saturating_mul(MIB);
        // Use the same free/12 hot-step threshold as the gap between
        // contacts. A wide but nearly empty plane is not a candidate.
        let pages = if wide { (96 * MIB).div_ceil(BYTES) }
            else { (64 * MIB).max(bytes.div_ceil(6)).div_ceil(BYTES) };
        let dirty = (32 * MIB).max(bytes.div_ceil(12)).max(hot.saturating_add(1)).div_ceil(BYTES);
        let Some((id, snapshot)) = self.editor.prepare_live_snapshot(pages, dirty) else { return; };
        let Ok(root) = self.resources.limits.root(&self.data) else { return; };
        // A declined one-shot offer never alters the ordinary spill clock.
        let _admitted = self.resources.submit_spill(root, 0, id, snapshot, true).is_ok();
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        trace(if _admitted { "submit" } else { "decline" }, id);
    }
}

#[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
pub(super) fn trace(stage: &str, id: HistoryId) {
    if std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some() {
        eprintln!("lean_step pre_spill stage={stage} id={id:?} clock_us={}", Spool::writer_clock_us());
    }
}
