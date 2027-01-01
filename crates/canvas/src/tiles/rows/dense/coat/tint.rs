//! A shared single-pigment prefix can otherwise turn a 32/64 KiB
//! working plane into a 128 KiB RGBA page at lift. Use the previous
//! format only to propose a layout. Verify *all* resulting pixels,
//! including holes in the last packet and hidden transparent colours.
use super::*;

enum Layout {
    Alpha,
    Pair(duo::Order, [u16; 2]),
}

impl Layout {
    fn for_base(base: Option<&Tile>, ink: [u16; 3]) -> Option<Self> {
        let Some(base) = base else { return Some(Self::Alpha); };
        let Storage::Dense(page) = base.storage()? else { return None; };
        if page.opaque.is_some() { return None; }
        let guard = page.encoded.try_read().ok()?;
        match guard.as_ref()? {
            Samples::Alpha(t, _) if t.clear_zero => {
                if t.rgb == ink { return Some(Self::Alpha); }
                let (order, fixed) = duo::Order::glaze(t.rgb, ink)?;
                Some(Self::Pair(order, fixed))
            }
            Samples::Pair(order, fixed, _) => {
                let lane = order.channel()?;
                (order.pixel(*fixed, [ink[lane], 1])[..3] == ink)
                    .then_some(Self::Pair(*order, *fixed))
            }
            _ => None,
        }
    }
}

impl Tile {
    // A completed band can read the raw destination directly. A prefix
    // missed by that band needs just one scanline, even under a tight cap.
    fn collect_ink<T: bytemuck::Pod>(
        &self, pack: impl Fn(Color) -> (T, bool),
    ) -> Option<RawPage<T>> {
        let raw = match self.storage()? {
            Storage::Raw(raw) => Some(raw),
            _ => None,
        };
        let mut words = RawPage::<T>::zeroed(true)?;
        let mut row = [CLEAR; SIDE];
        let mut any = false;
        for (y, dst) in words.chunks_exact_mut(SIDE).enumerate() {
            let start = y * SIDE;
            let src = if let Some(data) = raw {
                &data[start..start + SIDE]
            } else {
                Self::copy_region_or_clear(Some(self), start, &mut row);
                &row[..]
            };
            let mut valid = true;
            for (q, &p) in dst.iter_mut().zip(src) {
                let (word, exact) = pack(p);
                *q = word;
                valid &= exact;
                any |= p[3] != 0;
            }
            if !valid { return None; }
        }
        // An empty page must remain available for ordinary pruning.
        any.then_some(words)
    }

    fn fit_ink(&self, base: Option<&Tile>, rgb: [u16; 3]) -> Option<Samples> {
        match Layout::for_base(base, rgb)? {
            Layout::Alpha => {
                let words = self.collect_ink(|p| {
                    (p[3], ((p[3] != 0) & (p[..3] == rgb)) | (p == CLEAR))
                })?;
                Some(Samples::Alpha(Tint { rgb, clear_zero: true }, words))
            }
            Layout::Pair(order, fixed) => {
                let pack = |lane: usize, i: usize, j: usize| self.collect_ink(|p| {
                    let same = [p[i], p[j]] == fixed;
                    ([p[lane], p[3]], ((p[3] != 0) & same) | (p == CLEAR))
                });
                let words = match order.channel()? {
                    0 => pack(0, 1, 2),
                    1 => pack(1, 0, 2),
                    _ => pack(2, 0, 1),
                }?;
                Some(Samples::Pair(order, fixed, words))
            }
        }
    }

    pub(in crate::tiles) fn pack_finished_ink(&mut self, base: Option<&Tile>, ink: [u16; 3]) {
        if !matches!(self.storage(), Some(Storage::Raw(_))) { return; }
        if let Some(data) = self.fit_ink(base, ink)
            && let Some(page) = Dense::pigment(data, None)
        {
            *self = Tile::new(Storage::Dense(page));
        }
    }

    // A held display may still be exact in a smaller layout after both
    // the full RGBA reservation and the fragmented writer have declined.
    // Patch an independent page. Do not change the published coat or its
    // reader count on any of the failure paths.
    #[cold]
    pub(in crate::tiles::rows::dense) fn patch_live_ink(
        &self, at: usize, src: &[Color], rgb: [u16; 3], exact: bool,
    ) -> Option<Self> {
        let base = self.inspect_coat(|coat| coat.base.clone())?;
        let mut data = self.fit_ink(base.as_deref(), rgb)?;
        let span = at..at + src.len();
        match &mut data {
            Samples::Alpha(t, words) if exact && t.rgb == rgb && t.clear_zero => {
                for (a, p) in words[span].iter_mut().zip(src) { *a = p[3]; }
            }
            Samples::Pair(order, fixed, words) if order.accepts(*fixed, src) => {
                let lane = order.channel()?;
                for (pair, p) in words[span].iter_mut().zip(src) { *pair = [p[lane], p[3]]; }
            }
            _ => return None,
        }
        Some(Tile::new(Storage::Dense(Dense::pigment(data, None)?)))
    }

    pub(super) fn seal_ink_coat(&self, ink: [u16; 3]) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        // Do not nest base metadata inspection under the coat lock.
        let Some(base) = self.inspect_coat(|coat| coat.base.clone()) else { return false; };
        let Some(data) = self.fit_ink(base.as_deref(), ink) else { return false; };
        let mut state = page.encoded.write().unwrap_or_else(|e| e.into_inner());
        if page.full.get().is_some() { return true; }
        if !matches!(&*state, Some(Samples::Coat(_))) { return false; }
        let old = state.replace(data);
        drop(state);
        drop(old);
        true
    }
}

#[cfg(test)]
mod tests;
