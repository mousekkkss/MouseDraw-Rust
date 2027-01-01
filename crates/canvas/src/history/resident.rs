//! Many consecutive strokes change exactly one COW plane. Share the layer
//! directory, extension maps and selection for that run. An empty target in
//! the directory keeps its first pixels from being pinned after eviction.
//! Every history value is still independently restorable, including after
//! arbitrary jumps, branching and parking the neighbours on disk.
use super::*;
use std::sync::{Arc, Weak};
mod copy;

#[derive(Clone)]
pub(super) struct Plane {
    pub(super) base: Arc<Document>,
    pub(super) pixels: Tiles,
}

impl Plane {
    pub(super) fn document(&self) -> Document {
        let mut doc = (*self.base).clone();
        *target(&mut doc) = self.pixels.clone();
        doc
    }

    pub(super) fn revert(self, doc: &mut Document) {
        debug_assert_eq!((doc.active, doc.edit_mask), (self.base.active, self.base.edit_mask));
        *target(doc) = self.pixels;
    }
}

fn same_target(a: &Document, b: &Document) -> bool {
    a.active == b.active && a.edit_mask == b.edit_mask
}

fn target(doc: &mut Document) -> &mut Tiles {
    let mask = doc.edit_mask;
    doc.active_mut().plane_mut(mask)
}

#[derive(Clone)]
pub(super) enum Resident {
    // The spill task keeps its own immutable owner. A full layer tree
    // need only be materialized on the worker, or on a concurrent edit.
    Full(Arc<Document>),
    Plane(Plane),
}

impl Resident {
    pub(super) fn full(doc: Document) -> Self {
        Self::Full(Arc::new(doc))
    }

    pub(super) fn document(&self) -> Document {
        match self {
            Self::Full(d) => (**d).clone(),
            Self::Plane(p) => p.document(),
        }
    }

    pub(super) fn into_document(self) -> Document {
        match self {
            Self::Full(d) => Arc::unwrap_or_clone(d),
            Self::Plane(p) => {
                let mut doc = Arc::unwrap_or_clone(p.base);
                *target(&mut doc) = p.pixels;
                doc
            }
        }
    }
}

impl Editor {
    /// Offer the original plane to a storage worker once per live stroke.
    /// Both thresholds count tiles. Only the two immutable roots are cloned,
    /// even if a different prefix is already visible. Older resident entries
    /// and a pending redo always take precedence.
    ///
    /// A verified receipt still needs a successful `park(id)` after commit.
    /// It is safe to drop an unneeded offer. The regular post-commit snapshot
    /// remains available if no receipt is adopted.
    pub fn prepare_live_snapshot(&mut self, min_pages: usize, min_dirty: usize)
        -> Option<(HistoryId, ColdSnapshot)>
    {
        let live = self.live.as_mut()?;
        if live.archive_id.is_some() || live.raster_only || live.restore.is_some()
            || live.before.base.edit_mask || !same_target(&live.before.base, &self.doc)
            || live.before.pixels.len() < min_pages || live.dirty.len() < min_dirty
            || self.memory.refused() || !self.redo.is_empty() || self.used != 0
            // A resident entry can have zero charged tiles.
            || self.undo.iter().rev().any(|entry| entry.doc.is_some())
        {
            return None;
        }
        let id = HistoryId::fresh();
        live.archive_id = Some(id);
        Some((id, ColdSnapshot(Resident::Plane(live.before.clone()))))
    }

    /// Hold an early receipt only while this very contact is uncommitted.
    /// Once false, park by ID or discard the receipt if the entry is gone.
    pub fn preparing(&self, id: HistoryId) -> bool {
        self.live.as_ref().is_some_and(|live| live.archive_id == Some(id))
    }

    /// Only a plane change can keep this reference. Switching layer, mask,
    /// selection, directory, session or any arbitrary edit invalidates it.
    /// The editor never owns a directory after the last resident is parked.
    pub(super) fn capture_plane(&mut self) -> Plane {
        let base = if let Some(base) = self.plane_base.upgrade()
            && same_target(&base, &self.doc)
        {
            base
        } else {
            let mut empty = self.doc.clone();
            *target(&mut empty) = Tiles::default();
            let base = Arc::new(empty);
            self.plane_base = Arc::downgrade(&base);
            base
        };
        Plane { base, pixels: self.doc.current_plane().clone() }
    }

    pub(super) fn replace_resident(&mut self, stored: &mut Resident) {
        match stored {
            Resident::Full(d) => {
                // Usually unique. If the spill worker is still reading the
                // old state, its receipt must keep exactly that state.
                std::mem::swap(&mut self.doc, Arc::make_mut(d));
                self.plane_base = Weak::new();
            }
            Resident::Plane(p)
                if self.plane_base.as_ptr() == Arc::as_ptr(&p.base)
                    && same_target(&p.base, &self.doc) => {
                std::mem::swap(target(&mut self.doc), &mut p.pixels);
            }
            Resident::Plane(p) => {
                // The current state need not have the same active layer or
                // metadata, even if both transitions were labelled "stroke".
                let replacement = p.document();
                self.plane_base = Arc::downgrade(&p.base);
                *stored = Resident::full(std::mem::replace(&mut self.doc, replacement));
            }
        }
    }
}

#[cfg(test)]
mod tests;
