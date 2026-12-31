//! Fixed-colour strokes with an immutable baseline need just the A16
//! coverage per pixel. The editor already owns the original RGBA16.
//! Continuous pens take a maximum. Dry round contacts build up density
//! in order, even when individual samples and folded packets alternate.
use super::{Color, HashMap, Head, Key, Raster, SIDE, Surface, erase, mul, over_span, unit};
use crate::head::CircleRow;
use std::collections::hash_map::Entry;

#[derive(Default)]
pub(super) struct Coverage(HashMap<Key, Box<[u16]>>);

pub(super) struct Span<'a> {
    pub x: u32,
    pub y: u32,
    pub pixels: &'a [Color],
    pub base: &'a [Color],
    pub mask: Option<&'a [u16]>,
    pub ink: Color,
    pub erase: bool,
    pub cap: u16,
}

impl Coverage {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn load(&self, mut x: u32, y: u32, mut line: &mut [u16]) {
        while !line.is_empty() {
            let key = (x / SIDE as u32, y / SIDE as u32);
            let col = x as usize % SIDE;
            let n = line.len().min(SIDE - col);
            if let Some(page) = self.0.get(&key) {
                let offset = y as usize % SIDE * SIDE + col;
                line[..n].copy_from_slice(&page[offset..offset + n]);
            }
            x += n as u32;
            line = &mut line[n..];
        }
    }

    pub(super) fn union(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        head: &Head<'_>,
        interior: Option<(u32, u32)>,
    ) -> (usize, usize) {
        let (x, y) = (row.x, row.y);
        let (lo, hi) = interior.unwrap_or_default();
        self.apply(out, row, false, |i, _| {
            let px = x + i as u32;
            if (lo..hi).contains(&px) {
                u16::MAX
            } else {
                unit(head.coverage(px as f32 + 0.5, y as f32 + 0.5))
            }
        })
    }

    pub(super) fn round(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        arc: &CircleRow<'_>,
        fine: bool,
    ) -> (usize, usize) {
        let x = row.x as f32;
        let n = row.pixels.len();
        // One editor tile row. Other surfaces may return longer slices.
        const TILE_ROW: usize = 128;
        if fine && n <= TILE_ROW && arc.soft_span(n) {
            let mut line = [0; TILE_ROW];
            let line = &mut line[..n];
            self.load(row.x, row.y, line);
            super::packet::soft_row(arc, row.x, line);
            return self.apply(out, row, false, |i, _| line[i]);
        }
        if fine {
            self.apply(out, row, false, |i, a| {
                let density = arc.density(x + i as f32 + 0.5, 1.);
                (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16
            })
        } else {
            self.apply(out, row, false, |i, a| {
                a + mul(u16::MAX - a, arc.textured(x + i as f32 + 0.5, 1.))
            })
        }
    }

    fn apply(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        terminal: bool,
        coverage: impl Fn(usize, u16) -> u16,
    ) -> (usize, usize) {
        let mut first = row.pixels.len();
        let mut end = 0;
        out.clear();
        out.extend_from_slice(row.pixels);
        let mut start = 0;
        while start < out.len() {
            let x = row.x as usize + start;
            let stop = out.len().min(start + SIDE - x % SIDE);
            let offset = (row.y as usize % SIDE) * SIDE + x % SIDE;
            let key = ((x / SIDE) as u32, row.y / SIDE as u32);
            // Defer allocating a page until a nonzero selected sample.
            // Terminal packets can read a prefix but have no future reader.
            let (mut slot, mut page) = match self.0.entry(key) {
                Entry::Vacant(slot) => (Some(slot), None),
                Entry::Occupied(slot) => (None, Some(slot.into_mut())),
            };
            for (j, pixel) in out[start..stop].iter_mut().enumerate() {
                let i = start + j;
                if row.erase && pixel[3] == 0 {
                    continue;
                }
                let limit = row.mask.map_or(row.cap, |mask| mul(row.cap, mask[i]));
                if limit == 0 {
                    continue;
                }
                let previous = page.as_ref().map_or(0, |p| p[offset + j]);
                if previous == u16::MAX {
                    continue;
                }
                let amount = coverage(i, previous);
                if previous >= amount {
                    continue;
                }
                if !terminal {
                    let data = page.get_or_insert_with(|| {
                        slot.take()
                            .unwrap()
                            .insert(vec![0; SIDE * SIDE].into_boxed_slice())
                    });
                    data[offset + j] = amount;
                }
                let weight = mul(amount, limit);
                let target = if row.erase {
                    erase(row.base[i], weight)
                } else {
                    over_span(row.base[i], row.ink, weight)
                };
                if target != *pixel {
                    *pixel = target;
                    first = first.min(i);
                    end = i + 1;
                }
            }
            start = stop;
        }
        (first, end)
    }
}

impl Raster {
    pub(super) fn present_coverage(
        &mut self,
        surface: &mut impl Surface,
        ink: Color,
        cap: u16,
        [mut x, y]: [u32; 2],
        mut line: &[u16],
        terminal: bool,
    ) {
        while !line.is_empty() {
            let pixels = surface.row(x, y);
            let mask = surface.mask(x, y);
            let base = surface
                .baseline_row(x, y)
                .expect("immutable pickup requires a baseline");
            let mut n = pixels.len().min(base.len()).min(line.len());
            if let Some(m) = mask {
                n = n.min(m.len());
            }
            assert!(n > 0, "empty brush baseline");
            let span = Span {
                x,
                y,
                pixels: &pixels[..n],
                base,
                mask,
                ink,
                erase: false,
                cap,
            };
            let (first, end) = self
                .coverage
                .apply(&mut self.changes, span, terminal, |i, _| line[i]);
            self.flush(surface, x, y, first, end);
            line = &line[n..];
            x += n as u32;
        }
    }
}

#[cfg(test)]
impl Raster {
    pub(crate) fn coverage_bytes(&self) -> (usize, usize) {
        let full = self.pages.values().map(super::Page::bytes).sum();
        let compact = self
            .coverage
            .0
            .values()
            .map(|p| std::mem::size_of_val(p.as_ref()))
            .sum();
        (full, compact)
    }
}
