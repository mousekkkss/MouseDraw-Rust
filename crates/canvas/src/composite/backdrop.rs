//! A few exact RGBA16 sibling composites below the edited clipping stack.
//! Only used for repeated local CPU display updates. Never attached to a
//! document, its history, the saved preview or an exported image.
use super::*;
use crate::{effect, tiles::TilesToken, vector_mask};
use std::sync::{Arc, Weak};

struct Input {
    id: LayerId,
    pixels: TilesToken,
    mask: Option<TilesToken>,
    vector: Option<(TilesToken, u16)>,
    adjustment: Option<Weak<mousedraw_tone::Program>>,
    blend: Blend,
    opacity: [u16; 4],
    flags: [bool; 3],
}

fn opacity(l: &Layer) -> [u16; 4] {
    [l.opacity, l.fill_opacity, l.mask_default, l.mask_density]
}

fn flags(l: &Layer) -> [bool; 3] { [l.visible, l.clip, l.mask_enabled] }

impl Input {
    fn capture(doc: &Document, l: &Layer) -> Self {
        Self {
            id: l.id,
            pixels: l.pixels.token(),
            mask: l.mask.as_ref().map(|m| m.token()),
            vector: vector_mask::for_layer(doc, l).map(|(m, a)| (m.token(), a)),
            adjustment: effect::compiled(l).as_ref().map(Arc::downgrade),
            blend: l.blend,
            opacity: opacity(l),
            flags: flags(l),
        }
    }

    fn matches(&self, doc: &Document, l: &Layer) -> bool {
        self.id == l.id && self.blend == l.blend && self.flags == flags(l)
            && self.opacity == opacity(l) && self.pixels.matches(&l.pixels)
            && match (&self.mask, &l.mask) {
                (Some(token), Some(m)) => token.matches(m),
                (None, None) => true,
                _ => false,
            }
            && match (&self.vector, vector_mask::for_layer(doc, l)) {
                (Some((token, a)), Some((m, b))) => *a == b && token.matches(m),
                (None, None) => true,
                _ => false,
            }
            && match (&self.adjustment, effect::compiled(l)) {
                (Some(old), Some(program)) => old.as_ptr() == Arc::as_ptr(&program),
                (None, None) => true,
                _ => false,
            }
    }
}

const MAX: usize = 4;

/// One identity list for the entire prefix. No strong references to source
/// layers, programs, masks or tiles. A background edit drops all entries.
pub struct DisplayBackdrop {
    inputs: Vec<Input>,
    pages: Vec<(Coord, Vec<Color>)>,
    limit: usize,
}

impl Default for DisplayBackdrop {
    fn default() -> Self { Self { inputs: Vec::new(), pages: Vec::new(), limit: 2 } }
}

impl DisplayBackdrop {
    pub fn clear(&mut self) {
        self.inputs = Vec::new();
        self.pages = Vec::new();
    }

    /// Zero under memory pressure, otherwise at most four 128 KiB pages.
    pub fn set_limit(&mut self, pages: usize) {
        self.limit = pages.min(MAX);
        if self.limit == 0 { self.clear(); }
        else { self.pages.truncate(self.limit); }
    }

    // A clip cannot inherit through the cut. Replay the complete active
    // chain, all upper raster/adjustment siblings, then the current paper.
    fn split(&self, doc: &Document, key: Coord) -> Option<usize> {
        if self.limit == 0 || doc.layers.len() < 7 || doc.layers.len() > crate::MAX_LAYERS
            || doc.tile_size(key) != [EDGE; 2] { return None; }
        let mut i = doc.layers.iter().position(|l| l.id == doc.active)?;
        while i > 0 && doc.layers[i].clip { i -= 1; }
        if i < 6 || doc.layers.iter().any(|l| l.group || l.parent.is_some())
            || crate::style::present(doc) || doc.layers[..i].iter().any(|l| l.mask_halo() > 0)
        { return None; }
        // Avoid copying a page for predominantly empty stacks or for an
        // upper opaque cover that the regular flattener can copy directly.
        if doc.layers[..i].iter().filter(|l| l.visible && l.opacity != 0 &&
            l.fill_opacity != 0 && l.pixels.tile(key).is_some()).nth(5).is_none()
            || doc.layers[i..].iter().any(|l| !l.clip && l.visible && l.blend == Blend::Normal
                && l.opacity == u16::MAX && l.fill_opacity == u16::MAX
                && l.pixels.tile(key).is_some_and(|t| t.is_opaque()))
        { return None; }
        Some(i)
    }

    /// Result is the exact full tile with paper, including on a miss.
    pub fn flatten(&mut self, doc: &Document, key: Coord) -> Vec<Color> {
        let Some(cut) = self.split(doc, key) else { return flatten_tile(doc, key, true); };
        let (lower, upper) = doc.layers.split_at(cut);
        if self.inputs.len() != cut
            || !self.inputs.iter().zip(lower).all(|(old,l)| old.matches(doc, l))
        {
            self.pages.clear();
            self.inputs.clear();
            if self.inputs.try_reserve_exact(cut).is_err() { return flatten_tile(doc, key, true); }
            self.inputs.extend(lower.iter().map(|l| Input::capture(doc, l)));
        }
        let region = Region { doc, key, start: 0 };
        let mut out = vec![CLEAR; PIXELS];
        if let Some(i) = self.pages.iter().position(|(k,_)| *k == key) {
            out.copy_from_slice(&self.pages[i].1);
            self.pages[..=i].rotate_right(1);
        } else {
            region.stack(&mut out, None, 0, &mut Coverage::new(), lower.iter());
            let mut buf = if self.pages.len() == self.limit {
                self.pages.pop().unwrap().1
            } else { Vec::new() };
            buf.clear();
            if self.pages.try_reserve(1).is_ok() && buf.try_reserve_exact(PIXELS).is_ok() {
                buf.extend_from_slice(&out);
                self.pages.insert(0, (key, buf));
            }
        }
        region.stack(&mut out, None, 0, &mut Coverage::new(), upper.iter());
        region.paper(&mut out, true);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth, Selection, Tile, Tiles};

    fn stack() -> Document {
        let mut d = Document::new(544, 192, Depth::Sixteen).unwrap();
        d.layers.clear();
        for id in 1..=12 {
            let mut layer = Layer::empty(id, "row");
            let colors = (0..PIXELS).map(|p| {
                let a = (p * 3079 + 3107 * id as usize) as u16;
                [!a, a, a.rotate_left(3), a.rotate_left(7)]
            }).collect();
            let tile = Arc::new(Tile::from_pixels(colors).unwrap());
            for i in 0..4 { layer.pixels.set([i, 0], Some(tile.clone())); }
            if id % 3 == 1 { layer.blend = Blend::Multiply; }
            layer.clip = matches!(id, 3 | 4 | 10 | 11);
            layer.opacity = 55123;
            d.layers.push(layer);
        }
        d.active = 11;
        d
    }

    fn verify(cache: &mut DisplayBackdrop, d: &Document, key: Coord) {
        let fresh = flatten_tile(d, key, true);
        let actual = cache.flatten(d, key);
        assert!(actual == fresh, "{key:?} layer {}", d.active);
    }

    #[test]
    fn prefix_never_splits_clip_and_is_sensitive_to_every_lower_plane() {
        let mut d = stack();
        let mut c = DisplayBackdrop::default();
        let key = [0,0];
        verify(&mut c, &d, key);
        assert_eq!(c.inputs.len(), 8);
        assert_eq!(c.pages.len(), 1);
        let lower = c.pages[0].1.clone();
        d.layers[8].pixels.row_mut(7, 9, d.width)[0] = [633, 777, 30000, 0];
        d.layers[9].opacity = 117;
        d.paper = Some([2973, 63227, 1, 11517]);
        verify(&mut c, &d, key);
        assert!(lower == c.pages[0].1);
        for i in 0..13 {
            let l = &mut d.layers[6];
            match i {
                0 => l.pixels.row_mut(17, 111, d.width)[0] = [399; 4],
                1 => l.blend = Blend::Normal,
                2 => l.fill_opacity = 49763,
                3 => { l.mask = Some(Tiles::default()); l.mask_default = 3210; }
                4 => l.mask.as_mut().unwrap().row_mut(33, 58, d.width)[0] = [0,0,0,62001],
                5 => l.mask_density = 23576,
                6 => l.mask_enabled = false,
                7 => l.clip = true,
                8 => l.visible = false,
                9 => {
                    l.visible = true;
                    let m = Selection::new(d.dimensions(), 24312);
                    vector_mask::set(&mut d, 7, Some(&m)).unwrap();
                }
                10 => d.planes.get_mut(&vector_mask::key(7)).unwrap()
                    .row_mut(11, 5, d.width)[0] = [0,0,0,55601],
                11 => effect::set_adjustment(l, &mousedraw_tone::Adjustment::new(83, [0;3], [255;3]).unwrap()).unwrap(),
                _ => d.layers.swap(3, 5),
            }
            verify(&mut c, &d, key);
            verify(&mut c, &d, key);
        }
    }

    #[test]
    fn pressure_releases_cached_pages_and_complex_edges_bypass_reuse() {
        let mut c = DisplayBackdrop::default();
        let mut d = stack();
        for i in [0,1,0,2,3] { verify(&mut c, &d, [i,0]); }
        assert_eq!(c.pages.len(), 2);
        c.set_limit(1);
        assert_eq!(c.pages[0].0, [3, 0]);
        assert_eq!(c.pages.len(), 1);
        c.set_limit(0);
        verify(&mut c, &d, [0,0]);
        assert!(c.pages.is_empty() && c.inputs.is_empty());
        c.set_limit(3);
        verify(&mut c, &d, [4,0]);
        assert!(c.pages.is_empty());
        d.layers[2].mask = Some(Tiles::default());
        d.layers[2].set_mask_feather(4.).unwrap();
        assert!(c.split(&d, [0,0]).is_none());
        verify(&mut c, &d, [0,0]);
        d.layers[2].mask = None;
        d.layers[5].group = true;
        assert!(c.split(&d, [0,0]).is_none());
    }
}
