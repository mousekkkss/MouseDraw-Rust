//! A valid resident image has one reduced border cell on each side. Its
//! centre depends only on its own source key for pointwise composition.
//! Share changed centres within this frame, never across edits or proofs.
use super::*;

impl Cached {
    pub(in super::super) fn mark(&mut self, dst: Coord, src: Coord, exact: bool) {
        if self.dirty && self.parts == 0 { return; }
        self.dirty = true;
        if !exact {
            self.parts = 0;
            return;
        }
        let column = src[0] + 1 - dst[0];
        let row = src[1] + 1 - dst[1];
        self.parts |= 1 << (row * 3 + column);
        if self.parts.count_ones() > 2 { self.parts = 0; }
    }
}

impl Frame<'_> {
    pub(in super::super) fn patch(
        &mut self, tile: &mut Cached, key: Coord, level: u32, lut: Option<&Lut>,
        matte: Option<LayerMatte>, background: &mut mousedraw_canvas::DisplayBackdrop,
    ) -> bool {
        if tile.parts == 0 || self.level != level || level > 6 { return false; }
        let doc = self.doc;
        let [ox, oy] = key.map(|v| v * EDGE);
        // At the outside of the document more than one part can sample
        // the same clamped source. Keep the full padded reader there.
        if ox == 0 || oy == 0 || ox + EDGE >= doc.width || oy + EDGE >= doc.height {
            return false;
        }
        let block = 1usize << level;
        let n = SIDE / block;
        let axis = |v: usize| match v {
            0 => (0, n - 1, 1),
            1 => (1, 0, n),
            _ => (n + 1, 0, 1),
        };
        let budget = (768 << 10) / (128 + n * n * size_of::<Color>());
        let source = |i: usize| [key[0] + (i % 3) as u32 - 1, key[1] + (i / 3) as u32 - 1];
        let parts = (0..9).filter(|&i| tile.parts & (1 << i) != 0);
        // Check all reservations before sending any part of this texture.
        for i in parts.clone() {
            let src = source(i);
            if self.slots.len() >= budget && !self.slots.contains_key(&src) { return false; }
            self.slots.entry(src).or_insert(None);
        }
        let color = texel(doc, [ox, oy], level, lut, matte);
        for i in parts {
            let src = source(i);
            let p = self.slots.get_mut(&src).unwrap().get_or_insert_with(|| {
                reduce(doc, src, block, background.flatten(doc, src))
            });
            let (dx, sx, w) = axis(i % 3);
            let (dy, sy, h) = axis(i / 3);
            let mut patch = ColorImage::new([w, h], Color32::TRANSPARENT);
            for y in 0..h {
                let row = (sy + y) * n + sx;
                for x in 0..w {
                    patch.pixels[y*w+x] = color(p[row+x], dx+x, dy+y);
                }
            }
            tile.image.set_partial([dx, dy], patch, TextureOptions::LINEAR);
        }
        true
    }
}
