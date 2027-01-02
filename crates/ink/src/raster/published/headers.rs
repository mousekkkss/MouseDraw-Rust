//! A pigment buffer may fit while a subsequent small reference-counted
//! header does not. Near the address limit, try the same allocation sizes
//! on the same thread before publishing a tile. This is an early warning,
//! not an atomic allocation guarantee: std's Arc::new can race other users.
use super::*;

type Guard = (Vec<usize>, Vec<usize>);

pub(super) fn slot(bytes: usize, words: &mut Vec<usize>) -> bool {
    #[cfg(test)]
    if let Some(n) = tests::DENY_HEADER.get() {
        tests::DENY_HEADER.set(n.checked_sub(1));
        if n == 0 { return false; }
    }
    words.try_reserve_exact(bytes.div_ceil(size_of::<usize>())).is_ok()
}

impl Page {
    fn headers(&self, guard: &mut Guard) -> bool {
        if self.frozen.is_some() { return true; }
        let size = if self.mono.is_some() {
            size_of::<Channels<Mono>>() + 2 * size_of::<usize>()
        } else { CHANNEL_BYTES };
        slot(size, &mut guard.0) && (!matches!(self.peaks, Some(Peaks::Owned(_)))
            || slot(SHARED_BYTES, &mut guard.1))
    }

    /// Prove every raw word, including invisible RGB and independent
    /// pressure. The current display alone cannot establish equivalence.
    fn matches_opening(&self, head: &Opening, key: [u16; 2]) -> bool {
        if self.mono.is_some() || !self.data.is_empty() || self.pigment.len() != SIDE * SIDE {
            return false;
        }
        let Some(peaks) = &self.peaks else { return false; };
        for at in (0..SIDE * SIDE).step_by(SIDE) {
            let mut ink = [[0; 4]; SIDE];
            let mut peak = [0; SIDE];
            head.registers(key, at, &mut ink, &mut peak);
            if ink != self.pigment[at..at + SIDE] || peak != peaks[at..at + SIDE] { return false; }
        }
        true
    }
}

impl Raster {
    // Probe at the end of a changed 128-row band, after all contributions
    // to it are known. No syscall per pixel or per 32-pixel page.
    pub(in crate::raster) fn tight_publication(&self) -> bool {
        #[cfg(test)]
        if tests::DENY_HEADER.get().is_some() { return true; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { self.pages.len() >= 256 && memmap2::MmapMut::map_anon(256 << 10).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { false }
    }

    #[cold]
    #[inline(never)]
    pub(in crate::raster) fn guarded_publish(
        &mut self, surface: &mut impl Surface, tx: u32, ty: u32, cap: u16,
        opening: Option<&Arc<Opening>>, view: Option<&Arc<Opening>>,
    ) -> bool {
        if self.memory.refused() { return false; }
        let key = |i: usize| (tx * GRID + i as u32 % GRID, ty * GRID + i as u32 / GRID);
        let mut guards: [Guard; 16] = Default::default();
        let ready = guards.iter_mut().enumerate().all(|(i, guard)| {
            self.pages.get(&key(i)).is_none_or(|page| page.headers(guard))
        });
        if ready {
            // Release only this page's blocks, immediately before freezing it.
            // A view can avoid pinning a live register, but can never
            // replace it if allocation of its own header was refused.
            return self.publish_with(surface, tx, ty, cap, opening.or(view), |i| {
                drop(std::mem::take(&mut guards[i]));
            });
        }
        drop(guards);
        let Some(head) = opening.filter(|o| o.represents_rgb(cap)) else { return false; };
        for i in 0..16 {
            let at = key(i);
            let Some(page) = self.pages.get_mut(&at) else { continue; };
            if page.frozen.is_some() { continue; }
            let (Ok(x), Ok(y)) = (u16::try_from(at.0), u16::try_from(at.1)) else { return false; };
            if !page.matches_opening(head, [x, y]) { return false; }
            *page = Page::from_stamp(head, [x, y]);
        }
        self.publish(surface, tx, ty, cap, opening)
    }
}
