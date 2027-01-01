//! The spatial index is short-lived. Keep one integer for a visible tile
//! when the rectangle is bounded. Huge sparse views and nested groups keep
//! a tree, so a tall empty document cannot reserve one slot per canvas cell.
use super::*;

#[derive(Default)]
pub(super) struct Stacks {
    pub(super) data: Vec<Stack>,
    index: Vec<u32>,
    sparse: BTreeMap<Coord, u32>,
    low: Coord,
    pitch: u32,
    hint: usize,
}

impl Stacks {
    pub(super) fn viewport(lo: Coord, hi: Coord) -> Self {
        let pitch = hi[0] - lo[0];
        let count = (pitch * (hi[1] - lo[1])) as usize;
        let mut index = Vec::new();
        if count <= 65536 && index.try_reserve_exact(count).is_ok() {
            index.resize(count, 0);
        }
        Self { low: lo, pitch, index, ..Default::default() }
    }

    pub(super) fn at(
        &mut self, coord: Coord, clip: bool, base: usize, max: u32,
        visible: impl FnOnce() -> bool,
    ) -> Result<Option<&mut Stack>, ()> {
        let cell = ((coord[1] - self.low[1]) * self.pitch + (coord[0] - self.low[0])) as usize;
        let existing = if self.index.is_empty() {
            self.sparse.get(&coord).copied().unwrap_or_default()
        } else { self.index[cell] };
        if existing != 0 {
            let stack = &mut self.data[existing as usize - 1];
            return Ok((!clip || stack.base == base).then_some(stack));
        }
        if clip || !visible() { return Ok(None); }
        if self.data.len() >= max as usize { return Err(()); }
        self.data.try_reserve(1).map_err(|_| ())?;
        let mut leaves = Vec::new();
        leaves.try_reserve_exact(self.hint).map_err(|_| ())?;
        self.data.push(Stack { coord, leaves, base, grouped: false });
        let slot = self.data.len() as u32;
        if self.index.is_empty() {
            self.sparse.insert(coord, slot);
        } else {
            self.index[cell] = slot;
        }
        Ok(self.data.last_mut())
    }

    /// Start at the last unconditional, fully opaque replacement of the
    /// entire rectangular query (including filtering halo). No clipping
    /// chain, adjustment, vector, or open group may act as such a barrier.
    pub(super) fn flat_start(&mut self, doc: &Document, low: Coord, high: Coord) -> usize {
        if self.index.is_empty() || doc.layers.len() < 2 { return 0; }
        let cells = self.index.len();
        let mut base = 0;
        let mut dense = 0;
        for (i, layer) in doc.layers.iter().enumerate().rev() {
            if !layer.visible || layer.opacity == 0 || layer.fill_opacity == 0
                || layer.pixels.is_empty() || layer.pixels.len() < cells { continue; }
            dense += 1;
            if i == 0 || layer.clip || layer.blend != Blend::Normal ||
                layer.opacity != u16::MAX || layer.fill_opacity != u16::MAX ||
                (layer.mask.is_some() && layer.mask_enabled && layer.mask_density > 0) ||
                mousedraw_canvas::vector_mask::for_layer(doc, layer).is_some() ||
                mousedraw_canvas::effect::compiled(layer).is_some()
            { continue; }
            // Nominal tile counts alone are insufficient for a panned view.
            let opaque = layer.pixels.iter_rect(low, high)
                .take_while(|(_, t)| t.is_opaque()).count();
            if opaque == cells {
                base = i;
                break;
            }
        }
        // A small hint also avoids the default four-Leaf allocation for
        // sparse sheets. Keep the worst-case speculation bounded even on a
        // cropped view with all the content outside the frame.
        let shape = doc.dimensions().map(|n| n.div_ceil(EDGE));
        let whole = low == [0, 0] && high == shape;
        self.hint = if whole {
            dense.min(MAX_SCENE_ENTRIES / cells).max(1)
        } else { 1 };
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth, Tiles, effect::OLD_ROW};

    #[test]
    fn covering_the_query_requires_every_texel_and_the_full_replacement_operation() {
        let mut d = Document::new(4 * EDGE, 3 * EDGE, Depth::Sixteen).unwrap();
        let page = Arc::new(Tile::from_pixels(vec![[65535; 4]; (EDGE * EDGE) as usize]).unwrap());
        let mut l = Layer::empty(2, "replacement");
        for y in 1..3 {
            for x in 0..3 { l.pixels.set([x, y], Some(page.clone())); }
        }
        d.layers.push(l);
        let low = [1, 1];
        let high = [3, 3];
        let start = |d: &Document| Stacks::viewport(low, high).flat_start(d, low, high);
        assert_eq!(start(&d), 1);
        for kind in 0..10 {
            let mut candidate = d.clone();
            let l = &mut candidate.layers[1];
            match kind {
                0 => { l.pixels.set([2, 1], None); }
                1 => l.pixels.row_mut(2 * EDGE - 1, EDGE, 4 * EDGE)[0][3] -= 1,
                2 => l.mask = Some(Tiles::default()),
                3 => l.visible = false,
                4 => l.clip = true,
                5 => l.opacity = 65534,
                6 => l.fill_opacity = 65534,
                7 => l.blend = Blend::Screen,
                8 => { l.metadata.insert(OLD_ROW.into(),
                    r#"{"adjustment":{"id":"invert","values":[]}}"#.into()); }
                _ => {
                    let sel = mousedraw_canvas::Selection::new(candidate.dimensions(), 41701);
                    mousedraw_canvas::vector_mask::set(&mut candidate, 2, Some(&sel)).unwrap();
                }
            }
            assert_eq!(start(&candidate), 0, "kind {kind}");
        }
        assert_eq!(start(&d), 1);
        assert!(Stacks::viewport([0, 0], [512, 512]).index.is_empty());
    }

    #[test]
    fn sparse_and_bounded_slots_agree_on_holes_and_mismatched_clip_bases() {
        for mut slots in [Stacks::default(), Stacks::viewport([7, 2], [127, 17])] {
            let c = [100, 16];
            assert!(slots.at(c, true, 4, 1, || true).unwrap().is_none());
            assert!(slots.at(c, false, 4, 1, || false).unwrap().is_none());
            assert!(slots.at(c, false, 4, 1, || true).unwrap().is_some());
            assert!(slots.at(c, true, 4, 1, || unreachable!()).unwrap().is_some());
            assert!(slots.at(c, true, 5, 1, || unreachable!()).unwrap().is_none());
            assert!(slots.at([7, 2], false, 4, 1, || true).is_err());
        }
    }
}
