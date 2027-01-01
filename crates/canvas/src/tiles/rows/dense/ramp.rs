//! Short gradients own no separate segment buffer. Immutable readers can
//! use the verified coefficients even while a persistent view is built.
//! Longer gradients remain in Dense so promotion can release their data.
use super::*;

pub(in crate::tiles) struct Ramp {
    pub(super) lines: runs::Ramps,
    pub(in crate::tiles::rows) full: OnceLock<RawPage>,
    pub(in crate::tiles::rows) source: Option<std::sync::Weak<Tile>>,
    pub(in crate::tiles::rows) opaque: bool,
}

impl Ramp {
    pub(super) fn new(lines: runs::Ramps, opaque: bool) -> Self {
        debug_assert!(lines.is_inline());
        Self { lines, full: OnceLock::new(), source: None, opaque }
    }

    // The inline coefficients remain part of the box after promotion.
    // Count this box once and charge a full view only when published.
    pub(in crate::tiles::rows) fn bytes(&self) -> usize {
        size_of::<Self>() + self.full.get().map_or(0, |p| BYTES + p.metadata_bytes())
    }

    #[inline]
    pub(in crate::tiles::rows) fn pixel(&self, index: usize) -> Color {
        assert!(index < PIXELS);
        if let Some(full) = self.full.get() { return full[index]; }
        self.lines.pixel(index / SIDE, index % SIDE)
    }

    #[inline]
    pub(super) fn copy(&self, start: usize, dst: &mut [Color]) {
        if let Some(full) = self.full.get() {
            dst.copy_from_slice(&full[start..start + dst.len()]);
        } else {
            self.lines.fill(start, dst);
        }
    }

    fn decode(&self, pixels: std::ops::Range<usize>) -> Vec<Color> {
        let mut data = vec![CLEAR; pixels.len()];
        self.lines.fill(pixels.start, &mut data);
        data
    }

    pub(in crate::tiles::rows) fn read(&self, pixels: std::ops::Range<usize>) -> Cow<'_, [Color]> {
        match self.full.get() {
            Some(full) => Cow::Borrowed(&full[pixels]),
            None => Cow::Owned(self.decode(pixels)),
        }
    }

    pub(in crate::tiles::rows) fn expand(&self) -> RawPage {
        self.decode(0..PIXELS).into_boxed_slice().into()
    }
}

#[cfg(test)]
mod tests;
