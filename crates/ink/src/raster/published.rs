//! A visible prefix and the next dab share the same immutable straight
//! pigment and (when present) pressure ceiling. No projected color is
//! inverted, and a later dab never samples its own displayed projection.
use super::{Color, Page, Raster, SIDE, Surface, mul, over_span};
use crate::StrokeMemory;
use std::mem::{size_of, size_of_val};
use std::sync::Arc;

#[cfg(test)]
mod tests;

const _: () = assert!(SIDE == 32);
const GRID: u32 = 4;
pub(super) const EDGE: u32 = GRID * SIDE as u32;

// Keep only the pressure plane alive across frames. Pointing back to a
// Channels would pin the old pigment as long as the ceiling stayed fixed.
// Boxed arrays keep both Page's optional plane and the Arc payload small.
type Words = Box<[u16; SIDE * SIDE]>;
type Shared = Arc<Words>;
const SHARED_BYTES: usize = size_of::<Words>() + 2 * size_of::<usize>();

#[derive(Clone)]
pub(super) enum Peaks {
    Owned(Words),
    Shared(Shared),
}

impl std::ops::Deref for Peaks {
    type Target = [u16];
    #[inline]
    fn deref(&self) -> &[u16] {
        match self {
            Self::Owned(v) => &v[..],
            Self::Shared(v) => &v[..],
        }
    }
}

#[cfg_attr(feature = "heap-trace", track_caller)]
fn duplicate<T: Copy>(mem: &StrokeMemory, src: &[T]) -> Option<Box<[T]>> {
    #[cfg(test)]
    if !mem.refused() && !tests::allow_copy(size_of_val(src)) {
        mem.refuse();
        return None;
    }
    mem.copy_words(src)
}

impl Peaks {
    fn publish(self) -> Shared {
        match self {
            Self::Owned(words) => Arc::new(words),
            Self::Shared(words) => words,
        }
    }

    // Charge the full plane to every snapshot independently of its current
    // reference count. Dropping a reader never changes another owner's bill.
    pub(super) fn bytes(&self) -> usize {
        size_of_val(&self[..]) + if matches!(self, Self::Shared(_)) { SHARED_BYTES } else { 0 }
    }

    #[inline]
    pub(super) fn update(&mut self, mem: &StrokeMemory, at: usize, src: &[u16]) -> Option<()> {
        let dst = at..at + src.len();
        match self {
            Self::Owned(v) => v[dst].copy_from_slice(src),
            Self::Shared(v) => {
                // A changed color or contact pressure need not raise the
                // accumulated ceiling. Compare exact A16 words before COW.
                if &v[dst.clone()] == src { return Some(()); }
                if let Some(words) = Arc::get_mut(v) {
                    words[dst].copy_from_slice(src);
                } else {
                    let mut words: Words = duplicate(mem, &v[..])?.try_into().ok()?;
                    words[dst].copy_from_slice(src);
                    *self = Self::Owned(words);
                }
            }
        }
        Some(())
    }

    // An individual dab may follow a published batch. Keep the ordinary
    // unshared path a simple max, and use the same COW check on fallback.
    #[inline]
    pub(super) fn raise(&mut self, mem: &StrokeMemory, index: usize, value: u16) -> Option<(u16, bool)> {
        let old = match self {
            Self::Owned(v) => {
                let old = v[index];
                v[index] = old.max(value);
                old
            }
            Self::Shared(v) => {
                let old = v[index];
                if value > old { self.update(mem, index, &[value])?; }
                old
            }
        };
        Some((old.max(value), value > old))
    }
}

struct Channels {
    colors: Box<[Color]>,
    peaks: Option<Shared>,
    cap: u16,
}

/// One immutable 32 by 32 tile of exact pigment for a live display.
#[derive(Clone)]
pub struct CoatBlock(Arc<Channels>);

impl std::fmt::Debug for CoatBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoatBlock").field("bytes", &self.bytes()).finish_non_exhaustive()
    }
}

impl CoatBlock {
    #[doc(hidden)]
    pub fn new(colors: Box<[Color]>, peaks: Option<Box<[u16]>>, cap: u16) -> Option<Self> {
        if colors.len() != SIDE * SIDE || peaks.as_ref().is_some_and(|p| p.len() != SIDE * SIDE) {
            return None;
        }
        let peaks = match peaks {
            Some(v) => Some(Arc::new(v.try_into().ok()?)),
            None => None,
        };
        Some(Self(Arc::new(Channels { colors, peaks, cap })))
    }

    pub fn bytes(&self) -> usize {
        size_of::<Channels>() + 2 * size_of::<usize>()
            + size_of_val(&self.0.colors[..])
            + self.0.peaks.as_ref().map_or(0, |v| size_of_val(&v[..]) + SHARED_BYTES)
    }

    #[inline]
    pub fn pixel(&self, index: usize, base: Color) -> Color {
        let color = self.0.colors[index];
        let cap = self.0.cap;
        let ceiling = self.0.peaks.as_ref().map_or(cap, |p| mul(cap, p[index]));
        over_span(base, color, mul(color[3], ceiling))
    }

    /// Project on the caller's original row. The order of the two A16
    /// multiplications is significant near rounding boundaries.
    pub fn compose(&self, at: usize, line: &mut [Color]) {
        let cap = self.0.cap;
        let end = at + line.len();
        let colors = &self.0.colors[at..end];
        if let Some(peaks) = &self.0.peaks {
            for ((base, &color), &peak) in line.iter_mut().zip(colors).zip(&peaks[at..end]) {
                *base = over_span(*base, color, mul(color[3], mul(cap, peak)));
            }
        } else {
            for (base, &color) in line.iter_mut().zip(colors) {
                *base = over_span(*base, color, mul(color[3], cap));
            }
        }
    }
}

impl Page {
    #[inline]
    pub(super) fn channels(&self) -> (&[Color], Option<&[u16]>) {
        if let Some(block) = &self.frozen {
            (&block.0.colors, block.0.peaks.as_ref().map(|v| &v[..]))
        } else {
            (&self.pigment, self.peaks.as_deref())
        }
    }

    // A retained frame needs independent pigment. Its ceiling remains
    // shared until an actual word changes. A refusal is sticky.
    #[cold]
    pub(super) fn thaw(&mut self, mem: &StrokeMemory) -> Option<()> {
        if mem.refused() { return None; }
        let frozen = self.frozen.take().expect("published block");
        match Arc::try_unwrap(frozen.0) {
            Ok(channels) => {
                self.pigment = channels.colors;
                self.peaks = channels.peaks.map(Peaks::Shared);
            }
            Err(old) => {
                let Some(colors) = duplicate(mem, &old.colors) else {
                    self.frozen = Some(CoatBlock(old));
                    return None;
                };
                self.pigment = colors;
                self.peaks = old.peaks.clone().map(Peaks::Shared);
            }
        }
        Some(())
    }

    fn freeze(&mut self, mem: &StrokeMemory, cap: u16) -> Option<CoatBlock> {
        if mem.refused() { return None; }
        if let Some(v) = &self.frozen {
            debug_assert_eq!(v.0.cap, cap);
            return Some(v.clone());
        }
        if !self.data.is_empty() || !self.expand_pigment(mem) { return None; }
        if self.pigment.len() != SIDE * SIDE { return None; }
        let block = CoatBlock(Arc::new(Channels {
            colors: std::mem::take(&mut self.pigment),
            peaks: self.peaks.take().map(Peaks::publish),
            cap,
        }));
        self.frozen = Some(block.clone());
        Some(block)
    }
}

impl Raster {
    // A tile must always be complete, even if a prior read promoted it
    // to ordinary pixels or its last edit was a one-dab fallback.
    pub(super) fn publish(&mut self, surface: &mut impl Surface, tx: u32, ty: u32, cap: u16) -> bool {
        if self.memory.refused() { return false; }
        let mut blocks = [const { None }; 16];
        for (i, slot) in blocks.iter_mut().enumerate() {
            let key = (tx * GRID + i as u32 % GRID, ty * GRID + i as u32 / GRID);
            if let Some(page) = self.pages.get_mut(&key) {
                let Some(block) = page.freeze(&self.memory, cap) else { return false; };
                *slot = Some(block);
            }
        }
        surface.publish_coat([tx, ty], blocks)
    }
}
