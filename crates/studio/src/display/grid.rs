//! A 1:64 display border touches three times as many source pixels as
//! the tile itself. Keep the exact reduced centers of *cold visible*
//! neighbours for one frame. No backdrop or proof transform is baked in.
//! Edits, returning from another document or changing scale cannot reuse
//! these centers after the immutable borrow ends.
use super::*;

mod patch;

pub(super) struct Frame<'a> {
    doc: &'a Document,
    level: u32,
    slots: HashMap<Coord, Option<Box<[Color]>>>,
}

impl<'a> Frame<'a> {
    pub(super) fn new(doc: &'a Document, level: u32, cold: impl Iterator<Item=Coord>) -> Self {
        let mut slots = HashMap::new();
        if (2..=6).contains(&level) {
            // Include map and allocation overhead. A larger view still
            // computes the far ring with the existing row reader.
            let side = SIDE >> level;
            let limit = (768 << 10) / (128 + side * side * size_of::<Color>());
            for key in cold.take(limit) { slots.insert(key, None); }
            if slots.len() < 2 { slots.clear(); }
        }
        Self { doc, level, slots }
    }

    pub(super) fn image(&mut self, key: Coord, level: u32, lut: Option<&Lut>, matte: Option<LayerMatte>) -> ColorImage {
        let doc = self.doc;
        if level < 2 || level != self.level || !self.slots.contains_key(&key) {
            return texture(doc, key, level, lut, matte);
        }
        let block = 1usize << level;
        let n = SIDE / block;
        let side = n + 2;
        let [ox, oy] = key.map(|v| v * EDGE);
        let color = texel(doc, [ox, oy], level, lut, matte);
        let mut result = ColorImage::new([side, side], Color32::TRANSPARENT);
        let mut rows = CompositeRows::new(doc);
        for (sy, dy, h) in [(-1, 0, 1), (0, 1, n), (1, n+1, 1)] {
            for (sx, dx, w) in [(-1, 0, 1), (0, 1, n), (1, n+1, 1)] {
                let mut set = |x: usize, y: usize, p: Color| {
                    result.pixels[(dy+y)*side+dx+x] = color(p, dx+x, dy+y);
                };
                if let Some(x) = key[0].checked_add_signed(sx)
                    && let Some(y) = key[1].checked_add_signed(sy)
                    && let Some(slot) = self.slots.get_mut(&[x,y])
                {
                    let pixels = slot.get_or_insert_with(|| center(doc, [x,y], block));
                    let start = if sy < 0 { (n-1)*n } else { 0 } + if sx < 0 { n-1 } else { 0 };
                    for j in 0..h {
                        for i in 0..w { set(i, j, pixels[start+j*n+i]); }
                    }
                } else {
                    let x = i64::from(ox) + (dx as i64 - 1) * block as i64;
                    let y = i64::from(oy) + (dy as i64 - 1) * block as i64;
                    edge(doc, &mut rows, [x,y], [w,h], block, set);
                }
            }
        }
        result
    }
}

#[inline]
fn add(sum: &mut [u64;4], pixels: &[Color]) {
    for p in pixels {
        let alpha = u64::from(p[3]);
        for j in 0..3 { sum[j] += u64::from(p[j]) * alpha; }
        sum[3] += alpha;
    }
}

#[inline]
fn finish(sum: [u64;4], block: usize) -> Color {
    let count = (block*block) as u64;
    let a = sum[3].max(1);
    let f = |i:usize| ((sum[i]+a/2)/a) as u16;
    [f(0), f(1), f(2), ((sum[3]+count/2)/count) as u16]
}

fn center(doc: &Document, key: Coord, block: usize) -> Box<[Color]> {
    reduce(doc, key, block, flatten_tile(doc, key, true))
}

fn reduce(doc: &Document, key: Coord, block: usize, mut data: Vec<Color>) -> Box<[Color]> {
    let [w,h] = doc.tile_size(key).map(|v|v as usize);
    if w != SIDE {
        for row in data.chunks_exact_mut(SIDE).take(h) {
            let last = row[w-1];
            row[w..].fill(last);
        }
    }
    if block == 1 {
        for y in h..SIDE {
            data.copy_within((h-1)*SIDE..h*SIDE, y*SIDE);
        }
        return data.into_boxed_slice();
    }
    let n = SIDE/block;
    let mut out = Vec::with_capacity(n*n);
    for y in 0..n {
        let mut sums = [[0u64;4]; SIDE/2];
        for dy in 0..block {
            let i = (y*block+dy).min(h-1)*SIDE;
            for (sum, pixels) in sums.iter_mut().zip(data[i..i+SIDE].chunks_exact(block)) {
                add(sum, pixels);
            }
        }
        out.extend(sums[..n].iter().map(|s|finish(*s,block)));
    }
    out.into_boxed_slice()
}

// A warm, absent or off-screen neighbour has no center here. Request just
// the adjoining strip. At a page boundary the nearest source pixel repeats,
// which is not the same as repeating an entire reduced texel.
fn edge(doc: &Document, rows: &mut CompositeRows<'_>, [x,y]: [i64;2], [w,h]: [usize;2],
        block: usize, mut set: impl FnMut(usize,usize,Color)) {
    let at = x.clamp(0, i64::from(doc.width-1)) as u32;
    let width = w*block;
    let valid = if x < 0 { 1 } else { width.min((doc.width-at) as usize) };
    let mut line = [[0;4];SIDE];
    let mut prior = None;
    for j in 0..h {
        let mut sums = [[0u64;4];SIDE/4];
        for dy in 0..block {
            let py = (y+(j*block+dy) as i64).clamp(0, i64::from(doc.height-1)) as u32;
            if prior != Some(py) {
                rows.sample(at, py, true, &mut line[..valid]);
                let last = line[valid-1];
                line[valid..width].fill(last);
                prior = Some(py);
            }
            for (sum, pixels) in sums.iter_mut().zip(line[..width].chunks_exact(block)) {
                add(sum, pixels);
            }
        }
        for (i, &sum) in sums[..w].iter().enumerate() { set(i, j, finish(sum, block)); }
    }
}

#[test]
fn exact_border_at_clipped_edges_with_holes_and_independent_mattes() {
    use mousedraw_canvas::{Depth, Tile};
    use std::sync::Arc;
    let mut doc = Document::new(257, 173, Depth::Sixteen).unwrap();
    doc.paper = None;
    let keys = [[1,1],[1,0],[0,1],[2,1],[0,0],[2,0]];
    for [x,y] in keys {
        if x == 0 && y == 1 { continue; }
        let data = (0..SIDE*SIDE).map(|i| {
            if x*EDGE+i as u32%EDGE>=257 || y*EDGE+i as u32/EDGE>=173 { return [0;4]; }
            let k = (i as u16).wrapping_mul(11731) ^ (x*79+y*623) as u16;
            [k, k.rotate_left(7), !k, k.rotate_left(3)]
        }).collect();
        doc.active_mut().pixels.set([x,y], Some(Arc::new(Tile::from_pixels(data).unwrap())));
    }
    for level in 2..=6 {
        for count in [2, 4, 6] {
            let mut frame = Frame::new(&doc, level, keys.iter().copied().take(count));
            for matte in [None, Some(LayerMatte { fade: 32, touch: false })] {
                for k in keys {
                    let check = texture(&doc, k, level, None, matte);
                    let got = frame.image(k, level, None, matte);
                    assert_eq!(got.pixels, check.pixels, "key {k:?} level {level} count {count}");
                }
            }
        }
    }
}
