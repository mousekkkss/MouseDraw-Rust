//! A visible prefix and the next dab share the same immutable straight
//! pigment and (when present) pressure ceiling. No projected color is
//! inverted, and a later dab never samples its own displayed projection.
use super::{Color, Page, Raster, SIDE, Surface, mul, over_span};
use crate::StrokeMemory;
use std::sync::Arc;

const _: () = assert!(SIDE == 32);
const GRID: u32 = 4;
pub(super) const EDGE: u32 = GRID * SIDE as u32;

struct Channels {
    colors: Box<[Color]>,
    peaks: Option<Box<[u16]>>,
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
        Some(Self(Arc::new(Channels { colors, peaks, cap })))
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Channels>() + 2 * std::mem::size_of::<usize>()
            + std::mem::size_of_val(&self.0.colors[..])
            + self.0.peaks.as_deref().map_or(0, std::mem::size_of_val)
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
            (&block.0.colors, block.0.peaks.as_deref())
        } else {
            (&self.pigment, self.peaks.as_deref())
        }
    }

    // A retained frame needs an independent plane. Otherwise we can
    // simply resume writing the original buffer. A refusal is sticky.
    #[cold]
    pub(super) fn thaw(&mut self, mem: &StrokeMemory) -> Option<()> {
        let frozen = self.frozen.take().expect("published block");
        match Arc::try_unwrap(frozen.0) {
            Ok(channels) => {
                self.pigment = channels.colors;
                self.peaks = channels.peaks;
            }
            Err(old) => {
                let Some(mut colors) = mem.words([0; 4], SIDE * SIDE) else {
                    self.frozen = Some(CoatBlock(old));
                    return None;
                };
                colors.copy_from_slice(&old.colors);
                let peaks = if let Some(src) = &old.peaks {
                    let Some(mut next) = mem.words(0, SIDE * SIDE) else {
                        self.frozen = Some(CoatBlock(old));
                        return None;
                    };
                    next.copy_from_slice(src);
                    Some(next)
                } else { None };
                self.pigment = colors;
                self.peaks = peaks;
            }
        }
        Some(())
    }

    fn freeze(&mut self, mem: &StrokeMemory, cap: u16) -> Option<CoatBlock> {
        if let Some(v) = &self.frozen {
            debug_assert_eq!(v.0.cap, cap);
            return Some(v.clone());
        }
        if !self.data.is_empty() || !self.expand_pigment(mem) { return None; }
        let block = CoatBlock::new(std::mem::take(&mut self.pigment), self.peaks.take(), cap)?;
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
