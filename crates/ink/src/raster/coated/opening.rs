//! An optional display-only recipe for the very first mark. No later
//! contact ever samples it to recover the worker's pigment registers.
use super::*;
use crate::head::{OpeningHead, Rectangle};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

// A hint only. A batch that missed the signal still reads the exact
// immutable image. Count recipes, never individual tiles or reads.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub(in crate::raster) struct Opening {
    head: OpeningHead,
    dab: Dab,
    bounds: [u32; 4],
    clip: Option<Rectangle>,
    cap: u16,
}

impl Drop for Opening {
    fn drop(&mut self) { ACTIVE.fetch_sub(1, Ordering::Relaxed); }
}

impl Opening {
    pub(in crate::raster) fn active() -> bool { ACTIVE.load(Ordering::Relaxed) != 0 }

    pub(super) fn capture(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4], cap: u16)
        -> Option<Arc<Self>>
    {
        if dab.break_before || dab.radius < 512. || b.dual.is_some() || b.sequence.is_some() {
            return None;
        }
        let opening = Self {
            head: OpeningHead::capture(b, head)?, dab, bounds, clip: head.rectangle(), cap,
        };
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(opening))
    }

    pub(in crate::raster) fn bytes(&self) -> usize {
        size_of::<Self>() + 2 * size_of::<usize>() + self.head.bytes()
    }

    pub(in crate::raster) fn compose(
        &self, key: [u16; 2], mut at: usize, mut dst: &mut [Color],
    ) {
        assert!(at <= SIDE * SIDE && dst.len() <= SIDE * SIDE - at);
        let [ox, oy] = key.map(|v| u32::from(v) * SIDE as u32);
        let [l, top, r, bottom] = self.bounds;
        let head = self.head.bind();
        let sheet = head.texture().expect("fixed material");
        while !dst.is_empty() {
            let count = dst.len().min(SIDE - at % SIDE);
            let x = ox + (at % SIDE) as u32;
            let y = oy + (at / SIDE) as u32;
            if top <= y && y < bottom {
                let (a, b) = self.clip.as_ref().map_or((l, r), |v| v.clip(y, l, r));
                let left = x.max(a);
                let right = (x + count as u32).min(b);
                if left < right {
                    let start = (left - x) as usize;
                    let n = (right - left) as usize;
                    let mut line = Line {
                        paint: [[0; 4]; SIDE], peak: [0; SIDE],
                        touched: [false; SIDE], sheet: [1.; SIDE],
                    };
                    // The direct factor is exactly the uncached stationary
                    // sample. A reader never prepares a mutable repeat table.
                    for (i, value) in line.sheet[..n].iter_mut().enumerate() {
                        *value = sheet.factor((left + i as u32) as f32 + 0.5, y as f32 + 0.5);
                    }
                    let row = head.image_row(y).expect("captured rectangular head");
                    let run = Run { stamp: Stamp::Image(row), dab: &self.dab, left, right };
                    line.merge::<true, true, true>(&[run], left, n, true, false);
                    for (i, base) in dst[start..start+n].iter_mut().enumerate() {
                        let p = line.paint[i];
                        *base = over_span(*base, p, mul(p[3], mul(self.cap, line.peak[i])));
                    }
                }
            }
            at += count;
            dst = &mut dst[count..];
        }
    }
}
