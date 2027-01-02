//! A loaded selection often uses a handful of immutable A16 pages across
//! thousands of coordinates. Neither lookup table survives a single pass.
use super::*;

const SLOTS: usize = 4;

impl FrozenDocument {
    pub(super) fn selection_candidate(&self, doc: &Document) -> Option<SelectionToken> {
        let mask = doc.selection.as_ref()?;
        let count = self.0.pages.0.selection.len();
        // O(1) on the caller. Bound the later worker comparison while a
        // weak root is upgraded to at most one 16K × 16K selection directory.
        (matches!(count, 1..=16_384)
            && mask.size() == self.0.metadata.dimensions()
            && Some(mask.base()) == self.0.selection
            && mask.shared_pages().size_hint().1 == Some(count))
            .then(|| mask.token())
    }
}

struct Alias<'a> {
    source: &'a Arc<SelectionPage>,
    key: Key,
    index: usize,
}

impl Writer<'_> {
    pub(super) fn selection(&mut self, selection: &Selection) -> Result<(), String> {
        let mut recent: [Option<Alias<'_>>; SLOTS] = [const { None }; SLOTS];
        let mut next = 0;
        for (coord, page) in selection.shared_pages() {
            self.step()?;
            // The input map owns every occurrence for this entire write.
            // A sole reference can never appear at another coordinate.
            let shared = Arc::strong_count(page) > 1;
            let block = if shared && let Some(hit) = recent.iter().flatten()
                .find(|old| Arc::ptr_eq(old.source, page))
            {
                self.directory.selection[hit.index].1.clone()
            } else {
                let key = writer_result!(self, "scratch_selection",
                    self.capture("selection_retry", |codec| {
                        #[cfg(test)]
                        tests::selection::capture();
                        codec.mask(page.values())
                    }))?;
                let stored = self.stage(key, Resident::Selection(Arc::downgrade(page)))?;
                // Preserve the newest-candidate rule on a key collision.
                // A key can invalidate an alias but can never prove one.
                for slot in &mut recent {
                    if let Some(old) = slot && old.key == key
                        && !self.directory.selection[old.index].1.same_record(&stored)
                    {
                        *slot = None;
                    }
                }
                if shared {
                    recent[next] = Some(Alias { source: page, key, index: self.directory.selection.len() });
                    next = (next + 1) % SLOTS;
                }
                stored
            };
            // Keep the ordinary logical charge, scan limit and slot failure.
            // Writer::finish still syncs and verifies every appended record.
            self.page(coord, &block, &[])?;
            writer_result!(self, "selection_slot",
                WriteIndex::slot(&mut self.index, &mut self.directory.selection))?;
            self.directory.selection.push((coord, block));
        }
        Ok(())
    }
}

impl Archive {
    pub(super) fn read_selection(
        &self, context: &Context, size: Coord, base: u16,
    ) -> Result<Selection, String> {
        let mut selection = Selection::new(size, base);
        let mut codec = buffers::Workspace::take(self.0.pool.clone());
        let mut recent: [Option<(&Stored, Arc<SelectionPage>)>; SLOTS] = [const { None }; SLOTS];
        let mut next = 0;
        for (coord, block) in &self.0.selection {
            context.checkpoint()?;
            if block.header.key.kind != Kind::Selection {
                return Err(BAD.into());
            }
            if !self.0.repeated {
                selection.set_shared_page(*coord, block.selection(&mut codec)?)?;
                continue;
            }
            if let Some((_, page)) = recent.iter().flatten().find(|(old, _)| old.same_record(block)) {
                selection.set_shared_page(*coord, Arc::clone(page))?;
                continue;
            }
            // Even a live weak witness must go through Stored::load on the
            // first use of this segment and slot in each new request.
            let page = block.selection(&mut codec)?;
            let before = selection.bytes();
            selection.set_shared_page(*coord, Arc::clone(&page))?;
            if selection.bytes() > before {
                // Only keep handles to pages already owned by the output.
                // Explicit all-default pages are normalized away as usual.
                recent[next] = Some((block, page));
                next = (next + 1) % SLOTS;
            }
        }
        Ok(selection)
    }
}
