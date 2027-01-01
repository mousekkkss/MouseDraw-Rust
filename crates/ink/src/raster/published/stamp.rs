//! Under address-space pressure a newly covered 32x32 block of the
//! first motion stamp can be described by its exact source and phase.
//! No previously accumulated block is eligible, even if visually blank.
//! An overlapping edit expands the *unprojected* words once. A terminal
//! read can use one row at a time without allocating a plane.
use super::*;
use std::collections::hash_map::Entry;

#[derive(Clone)]
pub(in crate::raster) enum Stored {
    Pixels(Frozen),
    Stamp { source: Arc<Opening>, key: [u16; 2] },
}

impl Stored {
    pub(in crate::raster) fn bytes(&self) -> usize {
        match self {
            Self::Pixels(block) => block.bytes(),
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
        let mut page = Page::allocate(true, true, None, mem)?;
        let Some(Peaks::Owned(words)) = &mut page.peaks else { unreachable!() };
        source.registers(*key, 0, &mut page.pigment, &mut words[..]);
        Some(page)
    }
}

impl Raster {
    /// One non-resident probe per eligible stroke. It cannot observe
    /// application memory and never retains or touches the reservation.
    pub(in crate::raster) fn tight_motion(&self) -> bool {
        #[cfg(test)]
        if super::tests::DEFER_MOTION.get() { return true; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if self.pages.len() >= 256 && self.memory.direct_pages() {
            let spare = self.pages.len().saturating_mul(SIDE * SIDE * 4).clamp(4 << 20, 16 << 20);
            return memmap2::MmapMut::map_anon(spare).is_err();
        }
        false
    }

    /// Once recorded, all later lines of this same stamp are already
    /// implicit, including holes, clipping and sub-word opacity peaks.
    #[cold]
    pub(in crate::raster) fn defer_new(
        &mut self, at: (u32, u32), source: &Arc<Opening>,
    ) -> bool {
        let (Ok(x), Ok(y)) = (u16::try_from(at.0), u16::try_from(at.1)) else { return false; };
        if self.memory.refused() || !self.memory.room(&mut self.pages) { return true; }
        match self.pages.entry(at) {
            Entry::Occupied(v) => matches!(&v.get().frozen,
                Some(Stored::Stamp { source: old, .. }) if Arc::ptr_eq(source, old)),
            Entry::Vacant(v) => {
                v.insert(Page {
                    data: Box::default(),
                    frozen: Some(Stored::Stamp { key: [x,y], source: source.clone() }),
                    pigment: Pigment::default(), peaks: None, mono: None,
                });
                true
            }
        }
    }
}
