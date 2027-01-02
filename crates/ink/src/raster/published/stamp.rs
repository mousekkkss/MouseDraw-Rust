//! Under address-space pressure a newly covered 32x32 block of the
//! first motion stamp can be described by its exact source and phase.
//! A deferred first contact may become a two-dab block only when its
//! source is the very same opening. All other overlaps retain real ink.
//! An overlapping edit expands the *unprojected* words once. A terminal
//! read can use one row at a time without allocating a plane.
use super::*;

#[derive(Clone)]
pub(in crate::raster) enum Stored {
    Pixels(Frozen),
    Mono(Frozen<Mono>),
    Compact(Compact),
    Stamp { source: Arc<Opening>, key: [u16; 2] },
}

impl Stored {
    pub(in crate::raster) fn bytes(&self) -> usize {
        match self {
            Self::Pixels(block) => block.bytes(),
            Self::Mono(block) => block.bytes(),
            // The writer owns the original paper just as for a stamp.
            Self::Compact(block) => block.bytes(),
            // The bitmap and paper are shared with the ongoing pen.
            // Count the recipe itself conservatively for each handle.
            Self::Stamp { .. } => size_of::<Opening>() + 2 * size_of::<usize>(),
        }
    }

    pub(super) fn display(&self) -> Option<CoatBlock> {
        let Self::Stamp { source, key } = self else { return None; };
        Some(CoatBlock(DisplayBlock::First {
            key: *key, registers: Weak::new(), opening: source.clone(),
        }))
    }

    pub(super) fn expand(&self, mem: &StrokeMemory) -> Option<Page> {
        if let Self::Compact(block) = self { return block.expand(mem); }
        let Self::Stamp { source, key } = self else { unreachable!() };
        if let Some(tint) = source.mask_tint() {
            let mut page = Page::allocate(false, true, Some(tint), mem)?;
            source.fill_mask(*key, &mut page.mono.as_mut()?.alpha);
            return Some(page);
        }
        let mut page = Page::allocate(true, true, None, mem)?;
        let Some(Peaks::Owned(words)) = &mut page.peaks else { unreachable!() };
        source.registers(*key, 0, &mut page.pigment, &mut words[..]);
        Some(page)
    }
}

// A wide dry RGB motion can add half the original footprint in one
// pressure change. Each additional 32x32 page would carry 8 KiB of
// pigment and 2 KiB of peaks. Leave a sixth of the probe for directory
// growth and the next destination band. This only selects equivalent
// representations, and is bounded independently of the document size.
fn motion_probe(pages: usize, wide: bool) -> usize {
    let (bytes, max) = if wide { (6, 48) } else { (4, 16) };
    pages.saturating_mul(SIDE * SIDE * bytes).clamp(4 << 20, max << 20)
}

// A retained motion frame can force the next non-terminal deposit to
// copy both the original footprint and its growth. Leave the same growth
// allowance for another move. This is a zero-touch address probe only.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn retained_probe(pages: usize) -> usize {
    let block = SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
    pages.saturating_mul(block).saturating_add(2 * motion_probe(pages, false)).min(48 << 20)
}

#[cfg(test)]
std::thread_local! {
    pub(super) static RETAINED_ROOM: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[test]
fn wide_motion_covers_the_growth_of_the_verified_first_move() {
    // 7424 down, 11214 after the next dab in the 8K 4096px fixture.
    let growth = (11214 - 7424) * SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
    assert!((16 << 20) < growth && motion_probe(7424, true) > growth);
    assert_eq!(motion_probe(7424, false), 16 << 20);
    assert_eq!(motion_probe(1911, false), 1911 * 4096);
    assert_eq!(motion_probe(256, true), 4 << 20);
    assert_eq!(motion_probe(usize::MAX, true), 48 << 20);
}

#[test]
fn retained_motion_probe_counts_the_full_color_and_ceiling_copy() {
    let initial = 1911;
    let moved = 2430;
    let bytes = SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
    let growth = (moved - initial) * bytes;
    assert!(growth <= motion_probe(initial, false));
    assert!(motion_probe(initial, false) < moved * bytes);
    assert!(retained_probe(initial) >= growth + moved * bytes);
    assert_eq!(retained_probe(usize::MAX), 48 << 20);
}

impl Page {
    pub(super) fn from_stamp(source: &Arc<Opening>, key: [u16; 2]) -> Self {
        Self {
            data: Box::default(),
            frozen: Some(Stored::Stamp { key, source: source.clone() }),
            pigment: Pigment::default(), peaks: None, mono: None,
        }
    }
}

// One wide, non-aligned impression can cover one extra block at the
// right. Probe the entire next band before starting it, plus directory,
// display and pressure-plane headroom. Mapping never touches the pages.
fn band_probe(left: u32, right: u32) -> usize {
    let cols = right.div_ceil(SIDE as u32).saturating_sub(left / SIDE as u32);
    let bytes = SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
    let band = cols.min(8192 / SIDE as u32 + 1) as usize * GRID as usize * bytes;
    band + (4 << 20)
}

// If the first band barely fits, a partially stored deposit disables
// the shared description on the third mark. Its detached display can
// then hold a full set of colour and peak registers during the seal.
// On the very first probe only, also leave space for the next band.
// Use the exact whole-stamp path if there is no such window.
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn opening_probe(left: u32, right: u32, first: bool) -> usize {
    let band = band_probe(left, right);
    if first { band + (band - (4 << 20)) } else { band }
}

#[test]
fn opening_reserves_two_bands_only_before_the_first_materialized_register() {
    for (left, right) in [(0, 1), (7, 32), (31, 33), (1, 4097), (0, u32::MAX)] {
        let band = band_probe(left, right);
        let start = opening_probe(left, right, true);
        assert_eq!(start, 2 * band - (4 << 20));
        assert!(start > band && start < 25 << 20);
        assert_eq!(opening_probe(left, right, false), band);
    }
}

#[test]
fn first_band_probe_counts_both_partial_columns_and_exact_boundaries() {
    let page = 32 * 32 * 10;
    assert_eq!(band_probe(0, 4096), (4 << 20) + 128 * 4 * page);
    assert_eq!(band_probe(1, 4097), (4 << 20) + 129 * 4 * page);
    assert_eq!(band_probe(31, 33), (4 << 20) + 2 * 4 * page);
    assert_eq!(band_probe(32, 64), (4 << 20) + 4 * page);
    assert_eq!(band_probe(3, u32::MAX), (4 << 20) + 257 * 4 * page);
}

// The smallest working target used by a pressured worker. This is
// an advisory bound on pigment and pressure registers only, independent
// of the layer, history and the allocator. Once a suffix is deferred the
// page count deliberately overestimates at first motion.
fn over_opening_budget(pages: usize, next: usize) -> bool {
    const BLOCK: usize = SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
    pages.saturating_mul(BLOCK).saturating_add(next) > 48 << 20
}

#[test]
fn pressure_hint_reserves_bands_and_the_next_motion_without_address_exhaustion() {
    let band = band_probe(0, 4096);
    assert!(!over_opening_budget(3072, band));
    assert!(over_opening_budget(4096, band));
    assert!(over_opening_budget(7424, motion_probe(7424, true)));
    assert!(!over_opening_budget(1024, motion_probe(1024, true)));
    assert!(!over_opening_budget(0, 48 << 20));
    assert!(over_opening_budget(0, (48 << 20) + 1));
    assert!(over_opening_budget(usize::MAX, 1));
}

// Before the very first allocation count full 32-pixel blocks with
// the same clipping and global phase as the writer. Under a real RAM
// limit a mixed register/recipe prefix can lose the ability to extend
// on the next motion. Never discard a page already materialized.
fn wide_over_budget([left, top, right, bottom]: [u32; 4]) -> bool {
    let blocks = |lo, hi: u32| hi.div_ceil(SIDE as u32).saturating_sub(lo / SIDE as u32) as usize;
    let count = blocks(left, right).saturating_mul(blocks(top, bottom));
    over_opening_budget(count, 0)
}

#[test]
fn charge_complete_rgb_blocks_only_above_the_existing_budget() {
    // 4915 full blocks fit, 4916 do not. Partial borders still occupy
    // full blocks, including the two corners of a shifted rectangle.
    assert!(!wide_over_budget([0, 0, 4096, 1216]));
    assert!(wide_over_budget([1, 1, 4097, 1217]));
    assert!(!wide_over_budget([0, 0, 16384, 256]));
    assert!(wide_over_budget([1, 1, 4097, 1280]));
    assert!(wide_over_budget([0, 0, u32::MAX, u32::MAX]));
    assert!(!wide_over_budget([0, 4096, 4096, 4096]));
}

impl Raster {
    pub(in crate::raster) fn defer_wide_opening(&self, bounds: [u32; 4]) -> bool {
        self.budget_opening && self.pages.is_empty() && wide_over_budget(bounds)
    }

    /// For a medium RGB tip check before the first allocation, then at
    /// the usual 1024-block boundary. A wide RGB
    /// impression can itself outgrow the remaining address space. Visit
    /// complete band boundaries until the first refusal. All later blocks
    /// then share this same, exact source, including overlap at first motion.
    pub(in crate::raster) fn opening_pressure(
        &self, _y: u32, _wide: Option<(u32, u32)>, _first_rgb: bool,
    ) -> Option<bool> {
        #[cfg(test)]
        {
            if super::tests::DEFER_FIRST.get() { return Some(true); }
            let after = super::tests::DEFER_AFTER_Y.get();
            if after != u32::MAX { return (_y >= after).then_some(true); }
        }
        if self.budget_opening && let Some((left, right)) = _wide {
            if over_opening_budget(self.pages.len(), band_probe(left, right)) {
                return Some(true);
            }
            // Keep consulting the physical target at following bands
            // on platforms without a virtual address probe.
            #[cfg(not(any(target_os = "linux", target_os = "android")))]
            return None;
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            if let Some((left, right)) = _wide {
                let bytes = opening_probe(left, right, _first_rgb && self.pages.is_empty());
                if memmap2::MmapMut::map_anon(bytes).is_ok() {
                    return None;
                }
                #[cfg(feature = "heap-trace")]
                {
                    use std::io::Write;
                    let _ = writeln!(std::io::stderr().lock(),
                        "lean_step opening_band materialized={}", self.pages.len());
                }
                return Some(true);
            }
            // When even the initial 4 MiB window is unavailable, a
            // partially materialized first frame can leave no room for
            // detaching the next two motion frames. Keep all raw marks
            // implicit while the source, bounds and pressure cap agree.
            if _first_rgb {
                return memmap2::MmapMut::map_anon(4 << 20).is_err().then_some(true);
            }
            if self.pages.len() < 1024 { return None; }
            Some(memmap2::MmapMut::map_anon(4 << 20).is_err())
        }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { Some(false) }
    }

    /// One non-resident probe per eligible motion. It cannot observe
    /// application memory and never retains or touches the reservation.
    pub(in crate::raster) fn tight_motion(&self, _wide: bool) -> bool {
        #[cfg(test)]
        if super::tests::DEFER_MOTION.get() { return true; }
        if _wide && self.budget_opening
            && over_opening_budget(self.pages.len(), motion_probe(self.pages.len(), true))
        { return true; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.pages.len() >= 256 && self.memory.direct_pages() {
            let spare = motion_probe(self.pages.len(), _wide);
            return memmap2::MmapMut::map_anon(spare).is_err();
        }
        false
    }

    // A small motion stamp can still add hundreds of new 10 KiB
    // registers. Keep the first impression materialized. When less than
    // one small growth window fits, only newly covered blocks can borrow
    // the already validated recipe. Never force a writer to drop a page.
    pub(in crate::raster) fn tight_display_growth(&self) -> bool {
        if self.pages.len() < 256 { return false; }
        #[cfg(test)]
        if super::tests::DEFER_MOTION.get() { return true; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { memmap2::MmapMut::map_anon(4 << 20).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { false }
    }

    // Called once, only after a real first mark and a successful ordinary
    // motion probe. Keep the writer's registers fully materialized.
    pub(in crate::raster) fn tight_retained_motion(&self) -> bool {
        #[cfg(test)]
        if let Some(room) = RETAINED_ROOM.get() {
            return room < retained_probe(self.pages.len());
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.pages.len() >= 256 && self.memory.direct_pages() {
            return memmap2::MmapMut::map_anon(retained_probe(self.pages.len())).is_err();
        }
        false
    }

    // Never touch or retain a reservation. A clipped 4096px bitmap
    // needs up to two independent A16 planes plus their directories.
    // Only choose the implicit plane when the ordinary footprint is
    // likely to collide with the pending undo writer.
    pub(in crate::raster) fn tight_mask(&self, surface: &impl Surface, width: u32, height: u32) -> bool {
        #[cfg(test)]
        if super::tests::DEFER_MOTION.get() { return true; }
        let bytes = (u64::from(width) * u64::from(height) * 4).clamp(4 << 20, 48 << 20);
        surface.tight_multiply(bytes as usize)
    }

    // A single directory can hit its 7,168-entry growth boundary after a
    // partially materialized band, with several MiB free in smaller holes.
    // Split the directory only, before the first block acquires an owner.
    pub(in crate::raster) fn prepare_opening_directory(&mut self, size: f32, w: u32, h: u32) {
        if size >= 4096. && u64::from(w) * u64::from(h) >= 2048 * 2048 && self.pages.is_empty() {
            self.pages.partition();
        }
    }

    /// Strictly uniform source and origin, including blocks outside
    /// this packet. Mixed, mutable and even partially promoted planes
    /// must continue to read and update their own registers.
    pub(in crate::raster) fn wholly_deferred(&self, prior: &Arc<Opening>) -> bool {
        !self.pages.is_empty() && self.pages.iter().all(|(&(x, y), page)| {
            matches!(&page.frozen, Some(Stored::Stamp { source, key: [u, v] })
                if Arc::ptr_eq(prior, source) && u32::from(*u) == x && u32::from(*v) == y)
        })
    }

    // Existing mixed bands, entered only via an exact opening started
    // on an empty raster. Real RGB blocks must stay real: they are never
    // replaced or skipped by defer_stamp, recorded_span or carry_deferred.
    // Only the implicit tail advances as a shared prefix. Reject mutable
    // pages, masks, stale coordinates, cap changes and unrelated sources.
    pub(in crate::raster) fn carries_opening(&self, prior: &Arc<Opening>, cap: u16) -> bool {
        let mut implicit = false;
        for (&(x, y), page) in self.pages.iter() {
            match &page.frozen {
                Some(Stored::Stamp { source, key: [u, v] })
                    if Arc::ptr_eq(prior, source) && u32::from(*u) == x && u32::from(*v) == y =>
                {
                    implicit = true;
                }
                Some(Stored::Pixels(p)) if p.0.cap == cap && p.0.peaks.is_some() => {}
                _ => return false,
            }
        }
        implicit
    }

    /// Every deposited block already holds the new source. The remaining
    /// writer blocks had zero hits from this packet, so appending it is
    /// exact there too. Older display tables keep their original Arcs.
    pub(in crate::raster) fn carry_deferred(&mut self, prior: &Arc<Opening>, next: &Arc<Opening>) {
        for map in self.pages.maps_mut() {
            for page in map.values_mut() {
                if let Some(Stored::Stamp { source, .. }) = &mut page.frozen
                    && Arc::ptr_eq(source, prior)
                {
                    *source = next.clone();
                }
            }
        }
    }

    /// A terminal scanline may cross several 32x32 blocks. Reuse the
    /// immutable recipe only when its identity and *all* its coordinates
    /// agree. A missing or promoted block uses the per-block reader.
    #[inline]
    pub(in crate::raster) fn terminal_source(&self, x: u32, y: u32, n: usize) -> Option<&Opening> {
        let col = x / SIDE as u32;
        let row = y / SIDE as u32;
        let end = (x + n as u32 - 1) / SIDE as u32;
        let source = |i| {
            let Stored::Stamp { source, key: [u, v] } = self.pages.get(&(i, row))?.frozen.as_ref()?
                else { return None; };
            (u32::from(*u) == i && u32::from(*v) == row).then_some(source)
        };
        let first = source(col)?;
        for i in col + 1..=end {
            if !Arc::ptr_eq(first, source(i)?) { return None; }
        }
        Some(first.as_ref())
    }

    /// The descriptor describes the *whole* 32x32 block. Once this exact
    /// impression has covered every intersecting block, later rows would
    /// only recompute registers that defer_stamp immediately discards.
    /// Never accept a merely equal brush, the first mark alone on a second
    /// pass, an old coordinate, a hole or a real pigment buffer.
    #[inline]
    pub(in crate::raster) fn recorded_span(
        &self, x: u32, y: u32, n: usize, current: &Arc<Opening>, both: Option<&Arc<Opening>>,
    ) -> bool {
        let col = x / SIDE as u32;
        let row = y / SIDE as u32;
        let end = (x + n as u32 - 1) / SIDE as u32;
        (col..=end).all(|i| {
            let Some(Stored::Stamp { source, key: [u, v] }) = self.pages.get(&(i, row))
                .and_then(|p| p.frozen.as_ref()) else { return false; };
            u32::from(*u) == i && u32::from(*v) == row
                && (Arc::ptr_eq(source, current) || both.is_some_and(|old| Arc::ptr_eq(source, old)))
        })
    }

    /// Once recorded, all later lines of this same stamp are already
    /// implicit, including holes, clipping and sub-word opacity peaks.
    #[cfg(test)]
    pub(in crate::raster) fn defer_new(
        &mut self, at: (u32, u32), source: &Arc<Opening>,
    ) -> bool {
        self.defer_stamp(at, source, None)
    }

    #[cold]
    pub(in crate::raster) fn defer_stamp(
        &mut self, at: (u32, u32), source: &Arc<Opening>,
        pair: Option<(&Arc<Opening>, &Arc<Opening>)>,
    ) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(at.0), u16::try_from(at.1)) else { return false; };
        if self.memory.refused() { return true; }
        let Some(page) = Page::slot(&mut self.pages, at, &self.memory,
            || Some(Page::from_stamp(source, [x,y]))) else { return true; };
        let Some(Stored::Stamp { source: old, .. }) = &mut page.frozen else { return false; };
        if Arc::ptr_eq(source, old) { return true; }
        let Some((first, both)) = pair else { return false; };
        if Arc::ptr_eq(first, old) { *old = both.clone(); }
        Arc::ptr_eq(both, old)
    }
}
