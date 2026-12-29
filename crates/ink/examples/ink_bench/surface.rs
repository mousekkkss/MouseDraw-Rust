//! A sparse RGBA16 surface backed by a repeated synthetic substrate. Only
//! touched 128 × 128 pages become private. No GUI, canvas or file code runs.

use mousedraw_ink::{Color, Surface};
use std::ops::Range;

const EDGE: usize = 128;
type Page = Box<[Color]>;

pub fn substrate() -> Page {
    (0..EDGE * EDGE)
        .map(|index| {
            let x = (index % EDGE) as u32;
            let y = (index / EDGE) as u32;
            [
                (71 + x * 745 + y * 91) as u16,
                (43 + y * 619 + x * 171) as u16,
                (17 + x * 191 + y * 313) as u16,
                (0x2401 + ((x * 317 + y * 139) % 0xdbfe)) as u16,
            ]
        })
        .collect()
}

pub struct Field<'a> {
    size: [u32; 2],
    columns: usize,
    base: &'a [Color],
    pages: Vec<Option<Page>>,
    span: usize,
    allocated: usize,
    high: usize,
}

impl<'a> Field<'a> {
    pub fn new(size: [u32; 2], base: &'a [Color], reference: bool) -> Self {
        let [cols, rows] = size.map(|n| (n as usize).div_ceil(EDGE));
        Self {
            size,
            columns: cols,
            base,
            pages: vec![None; cols * rows],
            span: if reference { 37 } else { EDGE },
            allocated: 0,
            high: 0,
        }
    }

    #[inline]
    fn locate(&self, x: u32, y: u32) -> (usize, Range<usize>) {
        let (x, y) = (x as usize, y as usize);
        let column = x % EDGE;
        let page = (y / EDGE) * self.columns + x / EDGE;
        let offset = (y % EDGE) * EDGE + column;
        let width = (self.size[0] as usize - x)
            .min(EDGE - column)
            .min(self.span - x % self.span);
        (page, offset..offset + width)
    }

    /// Exact, full-channel comparison. A page absent on both sides is the
    /// same immutable substrate by construction. The digest is informational.
    pub fn compare(&self, reference: &Self) -> (usize, usize) {
        assert_eq!(self.size, reference.size);
        assert!(std::ptr::eq(self.base, reference.base));
        let mut compared = 0;
        let mut mismatches = 0;
        for (page, (actual, expected)) in self.pages.iter().zip(&reference.pages).enumerate() {
            if actual.is_none() && expected.is_none() {
                continue;
            }
            let a = actual.as_deref().unwrap_or(self.base);
            let b = expected.as_deref().unwrap_or(reference.base);
            compared += a.len();
            if a != b {
                for (i, (l, r)) in a.iter().zip(b).enumerate() {
                    if l != r {
                        if mismatches == 0 {
                            let x = page % self.columns * EDGE + i % EDGE;
                            let y = page / self.columns * EDGE + i / EDGE;
                            eprintln!("first RGBA16 mismatch at ({x},{y}) {l:?} vs {r:?}");
                        }
                        mismatches += 1;
                    }
                }
            }
        }
        (compared, mismatches)
    }

    pub fn written(&self) -> (usize, String) {
        let mut count = 0;
        let mut digest = 0xcbf2_9ce4_8422_2325_u64;
        for (index, page) in self.pages.iter().enumerate() {
            let Some(page) = page else { continue };
            for (offset, (&pixel, &prev)) in page.iter().zip(self.base).enumerate() {
                if pixel == prev {
                    continue;
                }
                count += 1;
                let [r, g, b, a] = pixel.map(u64::from);
                let value = r | (g << 16) | (b << 32) | (a << 48);
                let position = (index * EDGE * EDGE + offset) as u64;
                digest = (digest ^ position).wrapping_mul(0x100_0000_01b3);
                digest = (digest ^ value).wrapping_mul(0x100_0000_01b3);
            }
        }
        assert!(count > 0, "a blank output cannot pass the pixel comparison");
        (count, format!("{digest:016x}"))
    }

    pub fn page_high_bytes(&self) -> usize {
        self.high * EDGE * EDGE * size_of::<Color>()
    }
}

impl Surface for Field<'_> {
    fn size(&self) -> [u32; 2] {
        self.size
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        let (key, range) = self.locate(x, y);
        &self.pages[key].as_deref().unwrap_or(self.base)[range]
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let (key, range) = self.locate(x, y);
        if self.pages[key].is_none() {
            self.pages[key] = Some(self.base.into());
            self.allocated += 1;
            self.high = self.high.max(self.allocated);
        }
        &mut self.pages[key].as_deref_mut().unwrap()[range]
    }
    fn has_baseline(&self) -> bool {
        true
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(&self.base[self.locate(x, y).1])
    }
    fn reset_to_baseline(&mut self) {
        self.pages.fill_with(|| None);
        self.allocated = 0;
    }
}
