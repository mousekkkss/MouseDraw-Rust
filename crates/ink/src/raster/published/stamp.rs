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
    Stamp { source: Arc<Opening>, key: [u16; 2] },
}

impl Stored {
    pub(in crate::raster) fn bytes(&self) -> usize {
        match self {
            Self::Pixels(block) => block.bytes(),
            Self::Mono(block) => block.bytes(),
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
#[cfg(any(test, target_os = "linux", target_os = "android"))]
fn motion_probe(pages: usize, wide: bool) -> usize {
    let (bytes, max) = if wide { (6, 48) } else { (4, 16) };
    pages.saturating_mul(SIDE * SIDE * bytes).clamp(4 << 20, max << 20)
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

impl Page {
    pub(super) fn from_stamp(source: &Arc<Opening>, key: [u16; 2]) -> Self {
        Self {
            data: Box::default(),
            frozen: Some(Stored::Stamp { key, source: source.clone() }),
            pigment: Pigment::default(), peaks: None, mono: None,
        }
    }
}

impl Raster {
    /// A medium RGB footprint can collide with the undo writer before
    /// even reaching motion. Retain a fast materialized prefix (~10 MiB).
    /// At the next complete tile band, probe room for a further 4 MiB
    /// once. Never touch or retain the probe. Wider tips already switch
    /// allocators during their first impression.
    pub(in crate::raster) fn opening_pressure(&self) -> Option<bool> {
        #[cfg(test)]
        if super::tests::DEFER_FIRST.get() { return Some(true); }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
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
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.pages.len() >= 256 && self.memory.direct_pages() {
            let spare = motion_probe(self.pages.len(), _wide);
            return memmap2::MmapMut::map_anon(spare).is_err();
        }
        false
    }

    // Never touch or retain a reservation. A clipped 4096px bitmap
    // needs up to two independent A16 planes plus their directories.
    // Only choose the implicit plane when the ordinary footprint is
    // likely to collide with the pending undo writer.
    pub(in crate::raster) fn tight_mask(&self, width: u32, height: u32) -> bool {
        #[cfg(test)]
        if super::tests::DEFER_MOTION.get() { return true; }
        let bytes = (u64::from(width) * u64::from(height) * 4).clamp(4 << 20, 48 << 20);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { memmap2::MmapMut::map_anon(bytes as usize).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { let _ = bytes; false }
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
