//! A final colour pass visits each row from left to right. Keep the
//! last visible tile only for gaps, and give the caller unpainted
//! baseline pixels where it already has the complete pigment.
use super::*;

const COLUMNS: usize = 65;

struct Pending {
    key: Coord,
    old: Arc<Tile>,
    base: Option<Arc<Tile>>,
    cursor: usize,
}

impl Pending {
    #[inline]
    fn gap(&self, raw: &mut [Color], end: usize) {
        if self.cursor < end {
            Tile::copy_region_or_clear(Some(&self.old), self.cursor, &mut raw[self.cursor..end]);
        }
    }
}

/// The raster worker owns the destination exclusively between the first
/// accepted interval and finish(). Prior frame owners keep the old Arc.
#[derive(Default)]
pub(crate) struct CoatTail {
    slots: Vec<Option<Pending>>,
}

impl CoatTail {
    fn begin(&mut self, pixels: &mut Tiles, baseline: &Tiles, key: Coord, index: usize) -> Option<()> {
        if !pixels.tile(key)?.has_coat() { return None; }
        if self.slots.is_empty() {
            #[cfg(test)]
            if self.slots.capacity() < COLUMNS { Tile::reserve_test_slot()?; }
            self.slots.try_reserve_exact(COLUMNS).ok()?;
            self.slots.resize_with(COLUMNS, || None);
        }
        // No change to the plane or its identity on reservation failure.
        // Ordinary writing can still use the fragmented fallback.
        // Publishing a transient RGB prefix is cheap. Only resolve the
        // immutable preceding multiply when the final writer needs room.
        if let Some(input) = baseline.tile(key) { input.settle_previous_multiply(); }
        let data = RawPage::blank(CLEAR, true)?;
        let next = checked_owner(Tile::new(Storage::Raw(data)))?;
        let page = pixels.page_or_new(key[0], key[1], || None)?;
        let old = std::mem::replace(page, next);
        self.slots[index] = Some(Pending {
            key, old, base: baseline.tile(key).cloned(), cursor: 0,
        });
        Some(())
    }

    #[inline]
    fn writer(pixels: &mut Tiles, [cx, cy]: Coord) -> &mut [Color] {
        // begin() detached the directory and row and installed a new
        // unique page. Neither this lookup nor finish() may allocate.
        let tile = Arc::get_mut(&mut pixels.0)
            .and_then(|dir| dir.get_mut(&cy))
            .and_then(|row| row.unique_page(cx))
            .and_then(Arc::get_mut)
            .expect("exclusive final colour pass");
        let Some(Storage::Raw(raw)) = tile.storage_mut() else { unreachable!() };
        raw
    }

    /// Only for ordered intervals that will be completely overwritten.
    /// Finish this band before publishing, compacting or quantizing it.
    #[inline]
    pub(crate) fn project<'a>(
        &mut self, pixels: &'a mut Tiles, baseline: &Tiles, x: u32, y: u32, n: usize,
    ) -> Option<&'a mut [Color]> {
        let start = offset(x, y);
        if n == 0 || n > SIDE - start % SIDE { return None; }
        let key = coord(x, y);
        let index = key[0] as usize % COLUMNS;
        if self.slots.get(index).is_none_or(Option::is_none) {
            self.begin(pixels, baseline, key, index)?;
        }
        let pending = self.slots[index].as_mut()?;
        if pending.key != key { return None; }
        let raw = Self::writer(pixels, key);
        if start < pending.cursor {
            // A caller outside the ordered protocol can safely resume
            // ordinary editing after the outstanding tail is complete.
            pending.gap(raw, PIXELS);
            self.slots[index] = None;
            return None;
        }
        pending.gap(raw, start);
        pending.cursor = start + n;
        let span = &mut raw[start..pending.cursor];
        Tile::copy_region_or_clear(pending.base.as_deref(), start, span);
        Some(span)
    }

    pub(crate) fn finish(&mut self, pixels: &mut Tiles) {
        for pending in self.slots.drain(..).flatten() {
            if pending.cursor < PIXELS {
                pending.gap(Self::writer(pixels, pending.key), PIXELS);
            }
        }
    }
}

#[cfg(test)]
mod tests;
