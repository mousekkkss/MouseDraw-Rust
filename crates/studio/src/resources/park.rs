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
}

impl Pending {
    pub(super) fn new(id: HistoryId, ready: Ready) -> Arc<Self> {
        Arc::new(Self { id, ready, adopted: AtomicBool::new(false) })
    }

    fn archive(&self) -> Option<&FrozenDocument> {
        self.adopted.load(Ordering::Acquire).then(|| self.ready.get()).flatten()
    }
}

#[derive(Default)]
pub(crate) struct Notice(Weak<Pending>);

impl Notice {
    // Called only at packet boundaries and during explicit flushes. If the
    // identity was exchanged or invalidated, park() leaves the editor alone.
    // A true return means it may be worth another poll during a long drain.
    pub(crate) fn poll(&mut self, editor: &mut Editor) -> bool {
        let Some(slot) = self.0.upgrade() else { return false; };
        if slot.ready.get().is_none() { return true; }
        if editor.park(slot.id) {
            slot.adopted.store(true, Ordering::Release);
        }
        self.0 = Weak::new();
        false
    }
}

impl ColdHistory {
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
