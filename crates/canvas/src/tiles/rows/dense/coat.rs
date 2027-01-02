//! A live colour pass already owns its 32x32 colour/coverage blocks.
//! Reference those immutable blocks until release, then resolve each
//! dirty page separately and drop its references before the next one.
use super::*;
use mousedraw_ink::CoatBlock;
mod tint;

const BLOCK: usize = 32;
const ACROSS: usize = SIDE / BLOCK;
const COUNT: usize = ACROSS * ACROSS;
const _: () = assert!(SIDE == 4 * BLOCK);

pub(super) struct Coat {
    base: Option<Arc<Tile>>,
    blocks: Box<[Option<CoatBlock>; COUNT]>,
}

impl Coat {
    pub(super) fn bytes(&self) -> usize {
        // The base may also have an undo owner. Charge it here in full
        // so dropping that owner cannot hide retained pixel memory.
        let base = self.base.as_ref().map_or(0, |p| p.buffer_bytes());
        base + std::mem::size_of_val(&*self.blocks) + CoatBlock::table_bytes(&self.blocks)
    }

    #[inline]
    fn address(at: usize) -> (usize, usize) {
        let (x, y) = (at % SIDE, at / SIDE);
        (y / BLOCK * ACROSS + x / BLOCK, y % BLOCK * BLOCK + x % BLOCK)
    }

    #[inline]
    pub(super) fn pixel(&self, at: usize) -> Color {
        let base = self.base.as_ref().map_or(CLEAR, |p| p.pixel(at));
        let (slot, local) = Self::address(at);
        self.blocks[slot].as_ref().map_or(base, |b| b.pixel(local, base))
    }
}

impl Tile {
    /// Decode an interval directly into the destination. It can span
    /// multiple rows of the old preview, even while a reader promotes it.
    #[inline]
    pub(in crate::tiles) fn copy_region_or_clear(
        source: Option<&Self>, mut at: usize, mut out: &mut [Color],
    ) {
        if let Some(p) = source.and_then(Tile::loaded) { return p.copy(at, out); }
        match source.and_then(Tile::storage) {
            None => out.fill(CLEAR),
            Some(Storage::Solid(p)) => out.fill(p.value),
            Some(Storage::Raw(raw)) => out.copy_from_slice(&raw[at..at + out.len()]),
            Some(Storage::Dense(page)) => page.copy(at, out),
            Some(Storage::Ramp(p)) => p.copy(at, out),
            Some(Storage::Rows(rows)) => {
                while !out.is_empty() {
                    let x = at % SIDE;
                    let n = out.len().min(SIDE - x);
                    out[..n].copy_from_slice(&rows.row(at / SIDE)[x..x + n]);
                    at += n;
                    out = &mut out[n..];
                }
            }
        }
    }
}

impl Coat {
    pub(super) fn fill(&self, mut at: usize, mut out: &mut [Color]) {
        assert!(at <= PIXELS && out.len() <= PIXELS - at);
        if out.len() == 1 { out[0] = self.pixel(at); return; }
        Tile::copy_region_or_clear(self.base.as_deref(), at, out);
        while !out.is_empty() {
            let (slot, local) = Self::address(at);
            let n = if let Some(block) = &self.blocks[slot] {
                let width = out.len().min(SIDE - at % SIDE);
                let end = slot - slot % ACROSS + ACROSS;
                block.compose_run(local, &self.blocks[slot + 1..end], &mut out[..width])
            } else {
                out.len().min(BLOCK - at % BLOCK)
            };
            at += n;
            out = &mut out[n..];
        }
    }

    pub(super) fn alpha(&self, mut at: usize, out: &mut [u16]) {
        let mut row = [CLEAR; SIDE];
        for dst in out.chunks_mut(SIDE) {
            self.fill(at, &mut row[..dst.len()]);
            for (a, p) in dst.iter_mut().zip(&row) { *a = p[3]; }
            at += dst.len();
        }
    }

    // Called under the coat's read lock. Never acquire another dense
    // lock to prove base coverage: use only a stored or cached result.
    // The other base formats read immutable words or inline metadata.
    fn opaque_base(&self) -> bool {
        let Some(base) = &self.base else { return false; };
        if let Body::Ordinary(cache, Storage::Dense(page)) = &base.body {
            return page.opaque.unwrap_or_else(|| cache.load(std::sync::atomic::Ordering::Relaxed) == 2);
        }
        base.is_opaque()
    }

    pub(super) fn opaque(&self) -> bool {
        // Every block uses normal source-over. Opaque stays opaque,
        // but a non-opaque base may have had its last hole filled.
        self.opaque_base() || self.all(|p| p[3] == u16::MAX)
    }

    pub(super) fn all(&self, mut test: impl FnMut(&Color) -> bool) -> bool {
        let mut row = [CLEAR; SIDE];
        (0..SIDE).all(|y| {
            self.fill(y * SIDE, &mut row);
            row.iter().all(&mut test)
        })
    }
}

impl Tile {
    /// Check once per upload batch. Normal painting does not need to
    /// inspect individual tables, acquire read locks or reserve leases.
    #[doc(hidden)]
    #[inline]
    pub fn any_opening() -> bool { CoatBlock::any_opening() }

    fn inspect_coat<T>(&self, read: impl FnOnce(&Coat) -> T) -> Option<T> {
        let Storage::Dense(page) = self.storage()? else { return None; };
        if page.opaque.is_some() || page.full.get().is_some() { return None; }
        // A promotion or a pen-up handoff can own the write lock.
        // Inspection is optional, and must not delay either operation.
        let guard = page.encoded.try_read().ok()?;
        let Some(Samples::Coat(coat)) = &*guard else { return None; };
        Some(read(coat))
    }

    /// Borrow live registers only up to the caller's preallocated
    /// limit. No allocation, callback or lock crosses a page boundary.
    #[doc(hidden)]
    pub fn lease_opening(&self, leases: &mut Vec<CoatBlock>, limit: usize) {
        let stop = limit.min(leases.capacity());
        if leases.len() >= stop { return; }
        let _ = self.inspect_coat(|coat| {
            for block in coat.blocks.iter().flatten() {
                if let Some(lease) = block.lease_opening() {
                    leases.push(lease);
                    if leases.len() == stop { break; }
                }
            }
        });
    }

    /// Prefer a complete new upload to reconstructing a retired stamp
    /// just to compute an optional dirty rectangle.
    #[doc(hidden)]
    pub fn expired_opening(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        if page.opaque.is_some() || page.full.get().is_some() { return false; }
        let Ok(guard) = page.encoded.try_read() else { return false; };
        match &*guard {
            Some(Samples::First(..)) => true,
            Some(Samples::Coat(coat)) => coat.blocks.iter().flatten().any(CoatBlock::expired_opening),
            _ => false,
        }
    }

    // Retiring an unchanged interior at lift does not have to detach
    // a display snapshot. Install the same projection using the existing
    // read-only promotion contract. Drop the old blocks outside the lock.
    // Short/partial edges still go through the independent sparse packer.
    fn seal_visible_coat(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        if page.opaque.is_some() { return false; }
        if !self.inspect_coat(|coat| {
            coat.blocks.iter().flatten().nth(12).is_some()
        }).unwrap_or(false) {
            return false;
        }
        // Both reserving and reading the complete old image happen
        // without a write lock. A concurrent legacy reader may win.
        let Some(raw) = RawPage::copy(self, true) else { return false; };
        let mut state = page.encoded.write().unwrap_or_else(|e| e.into_inner());
        if page.full.get().is_some() { return true; }
        if !matches!(&*state, Some(Samples::Coat(_))) { return false; }
        if page.full.set(raw).is_err() { return false; }
        let old = state.take();
        drop(state);
        drop(old);
        true
    }

    pub(in crate::tiles) fn has_coat(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        page.opaque.is_none() && matches!(
            &*page.encoded.read().unwrap_or_else(|e| e.into_inner()), Some(Samples::Coat(_)))
    }
}

impl Tiles {
    /// A tap has no later deposition that could reuse these buffers.
    /// Transfer the writer's existing references into the current table
    /// before it disappears. A retained snapshot of this tile benefits
    /// too. A concurrent promotion either sees the same colors or has
    /// already replaced the table with its exact plain pixel page.
    pub(crate) fn hold_opening(&self, dirty: &BTreeSet<Coord>) {
        for &key in dirty {
            let Some(Storage::Dense(page)) = self.tile(key).and_then(|tile| tile.storage())
                else { continue; };
            if page.opaque.is_some() || page.full.get().is_some() { continue; }
            let mut data = page.encoded.write().unwrap_or_else(|e| e.into_inner());
            if let Some(Samples::Coat(coat)) = &mut *data {
                for block in coat.blocks.iter_mut().flatten() { block.hold_opening(); }
            }
        }
    }

    /// Once a replacement is certain, release only the display's
    /// private block references. The raster still owns every register.
    /// A retained frame, undo token or concurrent reader keeps its
    /// original data, and the writer will copy affected blocks instead.
    pub(crate) fn retire_private_coat(&mut self, [cx, cy]: Coord) {
        let Some(page) = Arc::get_mut(&mut self.0)
            .and_then(|d| d.get_mut(&cy))
            .and_then(|r| r.unique_page(cx))
            .and_then(Arc::get_mut) else { return; };
        let Some(Storage::Dense(dense)) = page.storage_mut() else { return; };
        if dense.opaque.is_some() { return; }
        let Some(Samples::Coat(coat)) =
            dense.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
        else { return; };
        coat.blocks.fill(None);
    }

    /// A complete block table supersedes the preceding preview for this
    /// key. Missing blocks always come from the pre-stroke baseline.
    pub(crate) fn publish_coat(
        &mut self, baseline: &Self, key: Coord, blocks: [Option<CoatBlock>; COUNT],
    ) -> bool {
        let base = baseline.tile(key);
        // No page may reference a chain of previous coats. A promoted
        // page has already dropped its dependencies and can be reused.
        if base.is_some_and(|p| p.has_coat()) || blocks.iter().all(Option::is_none) {
            return false;
        }
        let mut table = Vec::new();
        if table.try_reserve_exact(COUNT).is_err() { return false; }
        table.extend(blocks);
        let Ok(blocks) = table.into_boxed_slice().try_into() else { return false; };
        let data = Coat { base: base.cloned(), blocks };
        let Some(page) = Dense::pigment(Samples::Coat(data), None) else { return false; };
        let Some(next) = crate::tiles::checked_owner(Tile::new(Storage::Dense(page))) else { return false; };
        let mut replacement = Some(next);
        let Some(slot) = self.page_or_new(key[0], key[1], || replacement.take()) else {
            return false;
        };
        if let Some(next) = replacement { *slot = next; }
        true
    }

    /// Keep any display snapshot alive. A failed decode leaves that
    /// page untouched; the stroke transaction can revert the entire
    /// plane before publishing history. Earlier pages are pixel-identical.
    #[cfg(test)]
    pub(crate) fn resolve_coats(&mut self, dirty: &BTreeSet<Coord>, full_depth: Option<Coord>) -> bool {
        self.resolve_display(dirty, full_depth, None)
    }

    pub(crate) fn resolve_display(&mut self, dirty: &BTreeSet<Coord>, full_depth: Option<Coord>,
                                   ink: Option<[u16; 3]>) -> bool {
        // Only newly resolved, complete RGBA16 tiles missed the final
        // band pass. Bound extra encoding work to 4 MiB of candidates,
        // including unsuccessful attempts. Never revisit the plane.
        let bounds = full_depth.filter(|_| dirty.len() >= sparse::MIN_DIRTY)
            .map(|[w, h]| [w / EDGE, h / EDGE]);
        let tint = full_depth.and(ink);
        let mut remaining = (4 << 20) / BYTES;
        for &key in dirty {
            let Some(holder) = self.tile(key) else { continue; };
            let complete = bounds.is_some_and(|[w, h]| key[0] < w && key[1] < h);
            if complete || tint.is_some() {
                if !holder.has_coat() { continue; }
                #[cfg(test)]
                tests::after_lift_probe(holder);
                if tint.is_some_and(|rgb| holder.seal_ink_coat(rgb)) { continue; }
                if complete && holder.seal_visible_coat() { continue; }
            }
            // A failed opportunistic inspection can also mean a concurrent
            // promotion or seal. Recheck the variant before detaching any
            // directory. This replaces prepare_raw's generic strips check:
            // only a still-live coat needs a new destination here.
            if !holder.has_coat() { continue; }
            let Some(page) = self.page_or_new(key[0], key[1], || None) else { return false; };
            let raw = RawPage::copy(page, true);
            // A reader may have published the very same words while we
            // copied. Keep its identity and release any redundant buffer.
            if page.contiguous_pixels().is_some() { continue; }
            if let Some(data) = raw {
                let Some(next) = crate::tiles::checked_owner(Tile::new(Storage::Raw(data))) else { return false; };
                *page = next;
                if remaining != 0 && complete && sparse::seal_private_edge(page)
                {
                    remaining -= 1;
                }
            } else if Tile::prepare_strips(page, |_| Some(())).is_none() && page.has_coat() {
                return false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
