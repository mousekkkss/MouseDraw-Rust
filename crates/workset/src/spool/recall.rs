//! Short undo sequences commonly read a state and immediately park it
//! in the opposite direction. Keep up to three verified directories
//! (current, neighbour, outgoing), never the decoded pixels or document.
//! A match only offers a previous directory to the normal writer. It
//! still checks the disk, plane identity and integrity of every block.
use super::*;
use mousedraw_canvas::tiles::TilesToken;
use std::time::{Duration, Instant};

const LIFETIME: Duration = Duration::from_secs(4);
const SLOTS: usize = 3;

#[cfg(test)]
thread_local! {
    pub(super) static REFUSE: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}
#[cfg(test)]
pub(super) fn reservation(stage: u8, size: usize) -> usize {
    if REFUSE.get() != Some(stage) { return size; }
    REFUSE.set(None);
    usize::MAX
}

pub(super) struct Restored {
    current: TilesToken,
    layout: Vec<TilesToken>,
    pages: Archive,
    at: Instant,
}

#[derive(Clone, Copy)]
pub(super) enum Prior<'a> {
    Frozen(&'a FrozenDocument),
    Restored(&'a Restored),
}
impl Prior<'_> {
    pub(super) fn matches(self, i: usize, live: &Tiles) -> bool {
        match self {
            Self::Frozen(f) => f.0.tokens.get(i).is_some_and(|(t, _)| t.matches(live)),
            Self::Restored(r) => r.layout.get(i).is_some_and(|t| t.matches(live)),
        }
    }
    pub(super) fn pages(&self) -> &Archive {
        match self {
            Self::Frozen(f) => &f.0.pages,
            Self::Restored(r) => &r.pages,
        }
    }
}

#[derive(Default)]
pub(super) struct Recent(Mutex<Vec<Restored>>);
impl Recent {
    #[cfg(test)]
    pub(super) fn age_for_test(&self) {
        for entry in lock(&self.0).iter_mut() {
            entry.at -= LIFETIME;
        }
    }

    pub(super) fn release(&self) {
        // Closing a segment can acquire the quota lock. Never do it
        // under the cache or account lock.
        let old = std::mem::take(&mut *lock(&self.0));
        drop(old);
    }

    pub(super) fn find(&self, doc: &Document) -> Option<Restored> {
        self.find_active(doc.layer(doc.active)?.plane(doc.edit_mask))
    }

    pub(super) fn find_active(&self, active: &Tiles) -> Option<Restored> {
        let mut slots = lock(&self.0);
        if slots.is_empty() { return None; }
        let i = slots.iter().rposition(|r| {
            r.at.elapsed() < LIFETIME && r.current.matches(active)
        })?;
        Some(slots.remove(i))
    }
}

impl Spool {
    /// Called on the history worker only. Bind identities here, before
    /// returning the validated document to anyone who could edit it.
    pub fn restore_history(&self, request: HistoryRead, context: &Context,
        limit: usize) -> Result<Document, String>
    {
        let pages = request.archive.0.pages.clone();
        let doc = request.thaw_with_limit(context, limit)?;
        let used = self.used_bytes();
        let cap = self.limit_bytes();
        if used >= cap - cap / 4 || pages.disk_bytes() > cap / 3
            || !(64..=16384).contains(&pages.page_count())
            || doc.current_plane().len() < 32
            || !pages.0.planes.iter().find_map(|plane| plane.first())
                .is_some_and(|(_, b)| Arc::ptr_eq(&b.segment.charge.disk, &self.disk))
        {
            return Ok(doc);
        }
        // This optional reuse index must never put an already verified
        // undo result at risk. Its size is known from the exact archive.
        let mut layout = Vec::new();
        let count = pages.plane_count();
        #[cfg(test)]
        let count = reservation(1, count);
        if layout.try_reserve_exact(count).is_err() { return Ok(doc); }
        for plane in planes(&doc) { layout.push(plane.token()); }
        let item = Restored {
            current: doc.current_plane().token(),
            layout, pages, at: Instant::now(),
        };
        let mut slots = lock(&self.recent.0);
        let extra = 1;
        #[cfg(test)]
        let extra = reservation(2, extra);
        if slots.len() < SLOTS && slots.try_reserve(extra).is_err() { return Ok(doc); }
        let old = (slots.len() == SLOTS).then(|| slots.remove(0));
        slots.push(item);
        drop(slots);
        drop(old);
        Ok(doc)
    }

    /// Never block the render loop. A single timer after the most
    /// recent read bounds the retention of discretionary scratch files.
    pub fn history_expiry(&self) -> Option<Duration> {
        let Ok(slots) = self.recent.0.try_lock() else {
            return Some(Duration::from_millis(100));
        };
        slots.last().map(|last| LIFETIME.saturating_sub(last.at.elapsed()))
    }

    /// Return directory handles to drop on the application's release
    /// worker. Only the last owner of an individual segment closes it.
    pub fn expire_history(&self, pressure: bool) -> Vec<Archive> {
        self.expire_buffers();
        let Ok(mut slots) = self.recent.0.try_lock() else { return Vec::new(); };
        if slots.is_empty()
            || (!pressure && slots.last().is_some_and(|s| s.at.elapsed() < LIFETIME))
        {
            return Vec::new();
        }
        let old = std::mem::take(&mut *slots);
        drop(slots);
        old.into_iter().map(|s| s.pages).collect()
    }
}
