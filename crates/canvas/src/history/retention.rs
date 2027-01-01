//! The normal byte count is an inexpensive upper estimate for queuing
//! spills. Recheck compact pixel buffers only before that estimate would
//! actually discard history. This path never changes a user step limit.
use super::*;

impl Editor {
    /// Keep uncompressed accounting for the background scheduler. During a
    /// slow write, a run of tightly packed changes can still fit in memory.
    /// Ordinary RAM-only editors keep the original limit contract.
    pub fn set_spillable_history_limit(&mut self, bytes: usize, steps: usize) {
        let steps = steps.max(1);
        if self.spillable && self.steps == steps && self.budget == bytes { return; }
        self.spillable = true;
        self.budget = bytes;
        self.steps = steps;
        self.trim();
    }

    pub(super) fn fits_compact_history(&self) -> bool {
        let mut remaining = self.budget;
        // Bound the exceptional work even for a directory with thousands
        // of small layers. Count aliases repeatedly and do not allocate an
        // identity map or promote any cold tile to a full RGBA page.
        let mut probes = 65_536usize;
        for e in self.undo.iter().chain(&self.redo) {
            let Some(snapshot) = &e.doc else { continue; };
            let mut cost = 0usize;
            if !matches!(&e.change, Change::Tiles(_)) {
                cost = e.cost;
            } else {
                let mut plane = |pixels: &Tiles| {
                    for (_, page) in pixels.iter() {
                        if cost >= e.cost || probes == 0 { cost = e.cost; return false; }
                        probes -= 1;
                        let bytes = page.buffer_bytes().saturating_add(512).min(tiles::BYTES);
                        cost = cost.saturating_add(bytes);
                    }
                    true
                };
                match snapshot {
                    Resident::Plane(p) => { plane(&p.pixels); }
                    Resident::Full(d) => {
                        // The active layer may have changed since this
                        // snapshot was made. Never guess which one it was.
                        for p in d.layers.iter().flat_map(|l|
                            std::iter::once(&l.pixels).chain(l.mask.iter()))
                            .chain(d.planes.values())
                        {
                            if !plane(p) { break; }
                        }
                        cost = cost.saturating_add(d.selection.as_ref().map_or(0, |s| s.bytes()));
                    }
                }
            }
            let Some(next) = remaining.checked_sub(cost.min(e.cost)) else { return false; };
            remaining = next;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Tile, EDGE, PIXELS};
    use std::sync::Arc;

    fn editor() -> Editor {
        Editor::new(Document::new(32 * EDGE, 20 * EDGE, Depth::Sixteen).unwrap())
    }

    fn update(e: &mut Editor, value: u16, compressed: bool) {
        let page = Tile::from_pixels(vec![[value, 3215, 178, 771]; PIXELS]).unwrap();
        let page = Arc::new(if compressed { page.compact_rows().unwrap() } else { page });
        let mut pixels = Tiles::default();
        let dirty = (0..640).map(|i| {
            let coord = [i % 32, i / 32];
            pixels.set(coord, Some(page.clone()));
            coord
        }).collect();
        e.edit_plane("wide", pixels, dirty).unwrap();
    }

    #[test]
    fn compact_history_survives_a_delayed_writer_and_uninterrupted_exchange() {
        for spillable in [false, true] {
            let mut e = editor();
            if spillable { e.set_spillable_history_limit(128 << 20, 8); }
            else { e.set_history_limit(128 << 20, 8); }
            update(&mut e, 1, true);
            let (id, original) = e.cold_candidate(0).unwrap();
            assert!(e.park(id));
            update(&mut e, 2, true);
            update(&mut e, 3, true);
            if !spillable {
                assert_eq!(e.history_cursor(), 1);
                continue;
            }
            assert_eq!(e.history_cursor(), 3);
            assert_eq!(e.history_bytes(), 160 << 20);
            assert!(e.undo() && e.undo());
            assert_eq!(e.waiting_for(false), Some(id));
            assert!(e.resume_history(false, id, original).unwrap());
            assert!(e.doc().current_plane().is_empty());
            for value in 1..=3 {
                assert!(e.redo());
                assert_eq!(e.doc().current_plane().pixel(8, 17)[0], value);
            }
            let mut saved = Vec::new();
            while let Some((id, snapshot)) = e.cold_candidate(0) {
                assert!(e.park(id));
                saved.push((id, snapshot));
            }
            assert_eq!(saved.len(), 3);
            for (id, snapshot) in saved.into_iter().rev() {
                assert!(e.resume_history(false, id, snapshot).unwrap());
            }
            assert!(e.doc().current_plane().is_empty());
            assert!(e.redo() && e.redo() && e.redo());
            assert_eq!(e.doc().current_plane().pixel(27, 23)[0], 3);
            e.set_spillable_history_limit(128 << 20, 2);
            assert_eq!(e.history_cursor(), 2);
            e.set_history_limit(128 << 20, 8);
            assert_eq!(e.history_cursor(), 1);
        }
    }

    #[test]
    fn a_full_uncompressed_chain_still_obeys_the_byte_limit() {
        let mut e = editor();
        e.set_spillable_history_limit(128 << 20, 8);
        for value in 1..=4 { update(&mut e, value, false); }
        assert_eq!(e.history_cursor(), 1);
        assert_eq!(e.history_bytes(), 80 << 20);
    }
}
