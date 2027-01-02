//! Last-resort brush storage. Allocate the directory and only the
//! non-uniform four-row groups, without an intermediate full tile.
use super::*;
use crate::tiles::quantize::quantize;

fn reserve(words: &mut Vec<Color>) -> Option<()> {
    #[cfg(test)]
    tests::slot()?;
    words.try_reserve_exact(LEN).ok()
}

fn materialize(value: Color) -> Option<Box<[Color; LEN]>> {
    let mut words = Vec::new();
    reserve(&mut words)?;
    words.resize(LEN, value);
    words.into_boxed_slice().try_into().ok()
}

impl Strips {
    fn directory() -> Option<Vec<Part>> {
        #[cfg(test)]
        tests::slot()?;
        let mut parts = Vec::new();
        parts.try_reserve_exact(COUNT).ok()?;
        Some(parts)
    }

    fn copy_for_write(source: &Tile) -> Option<Self> {
        let mut parts = Self::directory()?;
        let mut group = [CLEAR; LEN];
        let mut scratch = [CLEAR; SIDE];
        for at in (0..PIXELS).step_by(LEN) {
            // Packed rows only guarantee a borrow within a single row.
            // Never request a persistent borrow or promote the source.
            for (y, row) in group.chunks_exact_mut(SIDE).enumerate() {
                row.copy_from_slice(source.scan(at + y * SIDE, &mut scratch));
            }
            parts.push(Part::encode(&group, &mut reserve)?);
        }
        Some(Self(parts.into_boxed_slice()))
    }

    fn ensure(&mut self, start: usize) -> Option<()> {
        let part = &mut self.0[start / LEN];
        if let Part::Flat(c) = part { *part = Part::Raw(materialize(*c)?); }
        Some(())
    }

    pub(in crate::tiles::rows::dense) fn all(&self, mut test: impl FnMut(&Color) -> bool) -> bool {
        self.0.iter().all(|part| match part {
            Part::Flat(p) => test(p),
            Part::Raw(v) => v.iter().all(&mut test),
        })
    }

    fn finish(&mut self, w: usize, h: usize) -> Option<()> {
        // A non-byte flat group cut by a canvas edge needs both its
        // original padding and rounded pixels. Obtain all such blocks
        // before changing even one pixel or the resident byte count.
        let n = h.div_ceil(ROWS);
        let mut pending = [const { None }; COUNT];
        for (i, part) in self.0[..n].iter().enumerate() {
            if (w < SIDE || (i + 1) * ROWS > h) && let Part::Flat(c) = part {
                let mut rounded = *c;
                quantize(std::slice::from_mut(&mut rounded));
                if rounded != *c { pending[i] = Some(materialize(*c)?); }
            }
        }
        for (i, part) in self.0[..n].iter_mut().enumerate() {
            if let Some(words) = pending[i].take() { *part = Part::Raw(words); }
            match part {
                Part::Flat(c) => quantize(std::slice::from_mut(c)),
                Part::Raw(words) => {
                    let rows = ROWS.min(h - i * ROWS);
                    let visible = &mut words[..rows * SIDE];
                    if w == SIDE { quantize(visible); }
                    else { for row in visible.chunks_exact_mut(SIDE) { quantize(&mut row[..w]); } }
                }
            }
        }
        Some(())
    }
}

impl Dense {
    pub(in crate::tiles::rows) fn ink_empty(&self) -> bool {
        if self.opaque.is_some() { return false; }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(Samples::Coat(v)) => v.all(|c| *c == CLEAR),
            Some(Samples::Strips(parts)) => parts.all(|c| *c == CLEAR),
            None => self.full.get().unwrap().iter().all(|p| *p == CLEAR),
            _ => false,
        }
    }
}

impl Tile {
    fn from_ink_strips(parts: Strips) -> Option<Self> {
        Some(Self::new(Storage::Dense(Dense::pigment(Samples::Strips(parts), None)?)))
    }

    #[cold]
    pub(in crate::tiles) fn blank_strips(value: Color, start: usize) -> Option<Self> {
        let mut parts = Strips::directory()?;
        parts.resize_with(COUNT, || Part::Flat(value));
        let mut strips = Strips(parts.into_boxed_slice());
        strips.ensure(start)?;
        Self::from_ink_strips(strips)
    }

    pub(in crate::tiles) fn has_ink_strips(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        page.opaque.is_none() && matches!(
            &*page.encoded.read().unwrap_or_else(|e| e.into_inner()), Some(Samples::Strips(_)))
    }

    fn editable_strips(&mut self) -> Option<&mut Strips> {
        let Some(Storage::Dense(page)) = self.storage_mut() else { return None; };
        let page = &mut **page;
        if page.opaque.is_some() { return None; }
        let Some(Samples::Strips(parts)) = page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
            else { return None; };
        debug_assert!(page.full.get().is_none() && page.source.is_none());
        Some(parts)
    }

    pub(in crate::tiles::rows::dense) fn prepare_strips(
        tile: &mut Arc<Self>, prepare: impl FnOnce(&mut Strips) -> Option<()>,
    ) -> Option<()> {
        if let Some(current) = Arc::get_mut(tile) && let Some(parts) = current.editable_strips() {
            prepare(parts)?;
        } else {
            // Readers, weak archive tokens and cold pages retain their
            // original identity until a complete replacement is ready.
            let mut next = Strips::copy_for_write(tile)?;
            prepare(&mut next)?;
            *tile = crate::tiles::checked_owner(Self::from_ink_strips(next)?)?;
        }
        Some(())
    }

    #[cold]
    pub(in crate::tiles) fn strip_span<'a>(tile: &'a mut Arc<Self>, start: usize, n: usize,
                                           reclaim: &mut Option<&dyn Fn() -> bool>) -> Option<&'a mut [Color]> {
        if Self::prepare_strips(tile, |v| v.ensure(start)).is_none() {
            if !reclaim.take().is_some_and(|ready| ready()) { return None; }
            // Both the full page and the narrow blocks failed. The
            // directory and its reader remain intact. Retry exactly once.
            return Self::working_with(tile, true, start, n, &mut None);
        }
        let parts = Arc::get_mut(tile)?.editable_strips()?;
        let Part::Raw(words) = &mut parts.0[start / LEN] else { unreachable!() };
        Some(&mut words[start % LEN..][..n])
    }

    #[cold]
    pub(in crate::tiles) fn finish_strips(tile: &mut Arc<Self>, w: usize, h: usize) -> Option<()> {
        Self::prepare_strips(tile, |v| v.finish(w, h))
    }
}

#[cfg(test)]
mod tests;
