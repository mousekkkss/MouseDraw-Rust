//! A synchronous flush can last longer than the preceding spill. Reclaim
//! only the exact verified history entry without waiting on file I/O.
//! ColdHistory owns the receipt. Neither the storage job nor the pen
//! worker can keep an invalidated receipt alive.
use super::*;
use std::sync::{
    Arc, OnceLock, Weak,
    atomic::{AtomicBool, Ordering},
};

pub(super) type Ready = Arc<OnceLock<FrozenDocument>>;

pub(super) struct Pending {
    id: HistoryId,
    ready: Ready,
    adopted: AtomicBool,
    first_refusal: OnceLock<std::time::Instant>,
}

impl Pending {
    pub(super) fn new(id: HistoryId, ready: Ready) -> Arc<Self> {
        Arc::new(Self { id, ready, adopted: AtomicBool::new(false), first_refusal: OnceLock::new() })
    }

    fn archive(&self) -> Option<&FrozenDocument> {
        self.adopted.load(Ordering::Acquire).then(|| self.ready.get()).flatten()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Notice(Weak<Pending>);

impl Notice {
    pub(crate) fn preparing(&self, editor: &Editor) -> bool {
        self.0.upgrade().is_some_and(|slot| editor.preparing(slot.id))
    }

    // Only consider an already submitted large plane. The byte count
    // alone may refer to a long run of small edits, or the very first
    // stroke over an empty layer. Keep no live plane in the notice.
    pub(crate) fn large_previous_plane(&self, editor: &Editor) -> bool {
        const LARGE: usize = 64 << 20;
        if editor.history_bytes() < LARGE || editor.can_redo() { return false; }
        let Some(slot) = self.0.upgrade() else { return false; };
        !slot.adopted.load(Ordering::Acquire)
            && editor.cold_snapshot(0).is_some_and(|(id, snapshot)| {
                slot.id == id && snapshot.plane_parts().is_some_and(|(_, plane)| {
                    plane.len() >= LARGE / mousedraw_canvas::tiles::BYTES
                })
            })
    }

    pub(crate) fn first_refusal(&self) -> Option<std::time::Instant> {
        self.0.upgrade()?.first_refusal.get().copied()
    }

    // This path runs only on the serial raster lane after hardware lift
    // and after *both* full and striped allocation have failed. Do not
    // submit work, adopt an archive, lock the editor or retain the slot
    // over a sleep. A retired receipt permits a new allocation attempt,
    // never an assumption that pixels were archived or can be discarded.
    #[cold]
    pub(crate) fn wait_for_return(&self, ticket: &Weak<()>, budget: Duration) -> bool {
        loop {
            if ticket.strong_count() == 0 { return false; }
            let Some(slot) = self.0.upgrade() else { return true; };
            if slot.adopted.load(Ordering::Acquire) { return true; }
            let elapsed = slot.first_refusal.get_or_init(std::time::Instant::now).elapsed();
            drop(slot);
            if elapsed >= budget { return false; }
            std::thread::sleep((budget - elapsed).min(Duration::from_millis(4)));
        }
    }

    // Called only at packet boundaries and during explicit flushes. If the
    // identity was exchanged or invalidated, park() leaves the editor alone.
    // A true return means it may be worth another poll during a long drain.
    pub(crate) fn poll(&mut self, editor: &mut Editor) -> bool {
        let Some(slot) = self.0.upgrade() else { return false; };
        if slot.ready.get().is_none() || editor.preparing(slot.id) { return true; }
        if editor.park(slot.id) {
            slot.adopted.store(true, Ordering::Release);
            #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
            early::trace("notice_park", slot.id);
        }
        self.0 = Weak::new();
        false
    }
}

impl ColdHistory {
    // A synchronous flush must not wait for speculative storage. Cancellation
    // is cooperative. Keep any unclaimed result out of the archive directory
    // and let the normal idle retirement queue release its last disk owner.
    pub(crate) fn interrupt_preparation(&mut self) {
        if !self.saving.as_ref().is_some_and(|job| job.early) { return; }
        let hold = self.pending.as_ref().filter(|slot| slot.archive().is_none())
            .map(|slot| slot.ready.clone());
        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
        if let Some(slot) = &self.pending { early::trace("withdraw", slot.id); }
        drop(self.take_spill());
        if let Some(ready) = hold
            && (ready.get().is_some() || Arc::strong_count(&ready) > 1)
        {
            debug_assert!(self.withdrawn.is_none());
            self.withdrawn = Some(ready);
        }
    }

    #[cfg(test)]
    pub(crate) fn staged_receipt(&mut self, id: HistoryId) -> (Notice, Arc<OnceLock<FrozenDocument>>) {
        let ready = Ready::default();
        self.pending = Some(Pending::new(id, ready.clone()));
        (self.notice().unwrap(), ready)
    }

    pub(super) fn notice(&self) -> Option<Notice> {
        self.pending.as_ref().filter(|s| !s.adopted.load(Ordering::Acquire))
            .map(|slot| Notice(Arc::downgrade(slot)))
    }

    // A history command can arrive before the regular resource tick.
    pub(crate) fn archive(&self, id: HistoryId) -> Option<&FrozenDocument> {
        self.older.get(&id).or_else(|| self.pending.as_ref().filter(|s| s.id == id)?.archive())
    }

    pub(super) fn take_spill(&mut self) -> Option<Spill> {
        if let Some(slot) = self.pending.take()
            && let Some(snapshot) = slot.archive()
        {
            // The map slot was reserved before the task was submitted.
            self.older.insert(slot.id, snapshot.clone());
        }
        self.saving.take()
    }
}
