//! A dormant tab may enqueue several neighbouring edits. Capture only
//! immutable handles here. The worker materializes one directory at a time.
use super::*;

impl Editor {
    /// Return the oldest resident entry and up to three following entries
    /// sharing the same plane directory. A full edit is always a singleton.
    /// The returned iterator remains valid after a branch or tab switch.
    pub fn hibernation_snapshots(&self)
        -> Option<impl ExactSizeIterator<Item = (HistoryId, ColdSnapshot)> + use<>>
    {
        let first = self.cold_snapshot(0)?;
        let mut slots = [const { None }; 4];
        let mut len = 1;
        if let ColdSnapshot(Resident::Plane(start)) = &first.1 {
            for entry in self.cold_entries(0).skip(1).take(slots.len() - 1) {
                let Some(Resident::Plane(plane)) = &entry.doc else { break; };
                if !std::sync::Arc::ptr_eq(&start.base, &plane.base) { break; }
                slots[len] = Some((entry.key, ColdSnapshot(Resident::Plane(plane.clone()))));
                len += 1;
            }
        }
        slots[0] = Some(first);
        Some(slots.into_iter().take(len).map(|slot| slot.expect("filled history slot")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn sleep_handles_share_only_their_original_directory_and_follow_redo_order() {
        let mut doc = Document::new(8192, 8192, Depth::Sixteen).unwrap();
        doc.assets.insert("content".into(), vec![0, 3, 55].into());
        doc.active_mut().mask = Some(Tiles::default());
        let mut editor = Editor::new(doc);
        assert!(editor.hibernation_snapshots().is_none());
        for level in 1..=7 {
            if level == 6 { assert!(editor.edit_mask(true)); }
            let mut tile = Tiles::default();
            tile.row_mut(4, 2, 8192)[0] = [0, 0, 0, level];
            editor.edit_plane("paint", tile, BTreeSet::from([[0, 0]])).unwrap();
        }
        let references = || Arc::strong_count(&editor.doc().assets["content"]);
        let before = references();
        let first = editor.hibernation_snapshots().unwrap();
        assert_eq!(first.len(), 4);
        assert_eq!(references(), before);
        for (value, (key, held)) in first.enumerate() {
            let copy = held.try_into_document().unwrap();
            assert!(!copy.edit_mask);
            assert_eq!(copy.current_plane().pixel(4, 2)[3], value as u16);
            assert!(editor.park(key));
        }
        // The next two edits address a different mask plane.
        assert_eq!(editor.hibernation_snapshots().unwrap().len(), 1);
        let stale = editor.hibernation_snapshots().unwrap().next().unwrap();
        for _ in 0..3 { assert!(editor.undo()); }
        assert!(!editor.park(stale.0));
        assert_eq!(stale.1.try_into_document().unwrap().current_plane().pixel(4, 2)[3], 4);
        // A branch crossing a target change may exchange a plane for a
        // full document. Never assume that already parked entries are live.
        let expected = editor.cold_candidate(0).unwrap();
        let (id, deferred) = editor.hibernation_snapshots().unwrap().next().unwrap();
        let restored = deferred.try_into_document().unwrap();
        assert_eq!(id, expected.0);
        assert!(restored.current_plane().same(expected.1.current_plane()));
        assert_eq!(restored.edit_mask, expected.1.edit_mask);
        assert_eq!(editor.parked().count(), 4);
    }
}
