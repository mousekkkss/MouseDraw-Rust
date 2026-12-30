//! Row kernels for soft and textured round brushes with partial opacity.
//! Selection, alpha locks, non-linear paint, material depth and varying
//! opacity ceilings continue through the general path.
use super::{Deposit, Epoch, Key, Page, Raster, SIDE};
use crate::Color;
use crate::color::{mul, over_span};
use crate::head::{CircleRow, Paper};
use std::collections::HashMap;

pub(super) struct Span<'a> {
    pub row: &'a CircleRow<'a>,
    pub x: u32,
    pub y: u32,
    pub pixels: &'a [Color],
    pub ink: Color,
    pub cap: u16,
}

// A brush keeps its projection and texture level for the entire stroke.
// The strength can change at every contact. Retain the raw f32 sample,
// never the pressure-dependent multiplier or a reduced-precision mask.
// Direct mapping bounds storage to about 4 MiB even on a long cross-page
// stroke. Collisions replace an entry without affecting later lookups.
const TILES: usize = 32;
struct Tile {
    key: Key,
    ready: u32,
    rows: [[f32; SIDE]; SIDE],
}

#[derive(Default)]
pub(super) struct Samples {
    table: Vec<Option<Box<Tile>>>,
}

impl Samples {
    /// A terminal run cannot reuse new samples. Look up confirmed rows
    /// without evicting another tile or allocating on a miss.
    pub(super) fn cached_row(&self, key: Key, y: u32) -> Option<&[f32; SIDE]> {
        let slot = key.0 as usize % TILES + TILES * (key.1 as usize % TILES);
        let tile = self.table.get(slot)?.as_ref()?;
        let iy = y as usize % SIDE;
        (tile.key == key && tile.ready & (1 << iy) != 0).then(|| &tile.rows[iy])
    }

    #[cfg(test)]
    pub(super) fn ready_rows(&self) -> usize {
        self.table.iter().flatten().map(|t| t.ready.count_ones() as usize).sum()
    }

    pub(super) fn row(&mut self, paper: &Paper<'_>, key: Key, y: u32) -> &[f32; SIDE] {
        if self.table.is_empty() {
            self.table.resize_with(TILES * TILES, || None);
        }
        let slot = key.0 as usize % TILES + TILES * (key.1 as usize % TILES);
        let tile = self.table[slot].get_or_insert_with(|| {
            Box::new(Tile { key, ready: 0, rows: [[0.; SIDE]; SIDE] })
        });
        if tile.key != key {
            tile.key = key;
            tile.ready = 0;
        }
        let iy = y as usize % SIDE;
        let row = &mut tile.rows[iy];
        if tile.ready & (1 << iy) == 0 {
            let py = y as f32 + 0.5;
            let x = key.0 * SIDE as u32;
            for (i, sample) in row.iter_mut().enumerate() {
                *sample = paper.sample((x + i as u32) as f32 + 0.5, py);
            }
            tile.ready |= 1 << iy;
        }
        row
    }
}

impl Raster {
    pub(super) fn capped_row(
        &mut self,
        span: Span<'_>,
        texture: Option<&Paper<'_>>,
        cache: bool,
        fine: bool,
    ) -> (usize, usize) {
        let row = span.row;
        if fine {
            self.contacts(span, texture, cache, |px, factor| row.density(px, factor))
        } else {
            self.contacts(span, texture, cache, |px, factor| row.textured(px, factor))
        }
    }

    fn contacts<A: Alpha>(
        &mut self,
        span: Span<'_>,
        texture: Option<&Paper<'_>>,
        cache: bool,
        amount: impl Fn(f32, f32) -> A,
    ) -> (usize, usize) {
        let Span { pixels, x, y, ink, cap, .. } = span;
        // Copy once for the entire readable tile span. Density pages use
        // smaller blocks, but do not force new surface lookups / undo writes.
        self.changes.clear();
        self.changes.extend_from_slice(pixels);
        let mut changed = (pixels.len(), 0);
        let mut start = 0;
        while start < pixels.len() {
            let at = x + start as u32;
            let key = (at / SIDE as u32, y / SIDE as u32);
            let ix = at as usize % SIDE;
            let count = (SIDE - ix).min(pixels.len() - start);
            let range = start..start + count;
            let block = Block {
                pixels: &mut self.changes[range],
                ink,
                cap,
                key,
                offset: (y as usize % SIDE) * SIDE + ix,
                pages: &mut self.pages,
                epoch: self.epochs.last_mut(),
            };
            let bounds = if let Some(paper) = texture {
                if cache && x < 1 << 22 {
                    let samples = self.paper.row(paper, key, y);
                    block.blend(|i| {
                        let factor = paper.modulate(samples[ix + i]);
                        amount((at + i as u32) as f32 + 0.5, factor)
                    })
                } else {
                    let py = y as f32 + 0.5;
                    block.blend(|i| {
                        let px = x as f32 + (start + i) as f32 + 0.5;
                        amount(px, paper.modulate(paper.sample(px, py)))
                    })
                }
            } else {
                block.blend(|i| amount(x as f32 + (start + i) as f32 + 0.5, 1.))
            };
            if let Some((first, end)) = bounds {
                changed.0 = changed.0.min(start + first);
                changed.1 = start + end;
            }
            start += count;
        }
        changed
    }
}

struct Block<'a> {
    pixels: &'a mut [Color],
    ink: Color,
    cap: u16,
    key: Key,
    offset: usize,
    pages: &'a mut HashMap<Key, Page>,
    epoch: Option<&'a mut Epoch>,
}

trait Alpha: Copy {
    fn empty(self) -> bool;
    fn deposit(self, d: &mut Deposit, old: Color, ink: Color);
}

impl Alpha for u16 {
    #[inline]
    fn empty(self) -> bool { self == 0 }
    #[inline]
    fn deposit(self, d: &mut Deposit, old: Color, ink: Color) {
        if d.paint[3] == 0 {
            d.original = old;
            d.paint = ink;
            d.paint[3] = self;
        } else {
            d.add(old, ink, self);
        }
    }
}
impl Alpha for f64 {
    #[inline]
    fn empty(self) -> bool { self == 0. }
    #[inline]
    fn deposit(self, d: &mut Deposit, old: Color, ink: Color) {
        d.add_density(old, ink, self);
    }
}

impl Block<'_> {
    #[inline]
    fn blend<A: Alpha>(self, mut amount: impl FnMut(usize) -> A) -> Option<(usize, usize)> {
        // Edge spans with no coverage must remain allocation free.
        let mut first = 0;
        let mut alpha = loop {
            if first == self.pixels.len() {
                return None;
            }
            let a = amount(first);
            if !a.empty() {
                break a;
            }
            first += 1;
        };
        if let Some(epoch) = self.epoch {
            epoch.save_coverage(self.pages, self.key);
        }
        let page = self.pages.entry(self.key).or_insert_with(|| Page::new(false));
        let deposits = &mut page.data[self.offset..self.offset + self.pixels.len()];
        let mut begin = self.pixels.len();
        let mut end = 0;
        for (i, (pixel, d)) in self.pixels.iter_mut().zip(deposits).enumerate().skip(first) {
            if i != first {
                alpha = amount(i);
                if alpha.empty() {
                    continue;
                }
            }
            if d.paint[3] == u16::MAX && d.paint[..3] == self.ink[..3] {
                continue;
            }
            // Liquid colour and colour jitter may change between dabs.
            alpha.deposit(d, *pixel, self.ink);
            let color = over_span(d.original, d.paint, mul(d.paint[3], self.cap));
            if color != *pixel {
                *pixel = color;
                begin = begin.min(i);
                end = i + 1;
            }
        }
        (begin < end).then_some((begin, end))
    }
}
