//! Border texels for a panned or rotated display often request the same
//! narrow strip 128 times. Prepare only the relevant siblings once. The
//! immutable borrow ends with the texture, so no invalidation or copies.
use super::{Coord, Document, Layer, Color, Coverage, spans, mul};

/// Bounded, edit-scoped row reader. At most a 3 × 3 tile neighbourhood.
pub struct CompositeRows<'a> {
    doc: &'a Document,
    flat: bool,
    plans: Vec<(Coord, Vec<&'a Layer>)>,
    replace: usize,
}

impl<'a> CompositeRows<'a> {
    pub fn new(doc: &'a Document) -> Self {
        let flat = doc.layers.iter().all(|l| !l.group && l.parent.is_none())
            && !crate::style::present(doc);
        Self { doc, flat, plans: Vec::new(), replace: 0 }
    }

    fn plan(&mut self, key: Coord) -> &[&'a Layer] {
        if let Some(i) = self.plans.iter().position(|(k, _)| *k == key) {
            return &self.plans[i].1;
        }
        let i = if self.plans.len() < 9 {
            self.plans.push((key, Vec::new()));
            self.plans.len() - 1
        } else {
            let i = self.replace;
            self.replace = (i + 1) % 9;
            self.plans[i].0 = key;
            self.plans[i].1.clear();
            i
        };
        // A missing/hidden base must also suppress *all* its clipped
        // siblings, never reattach them to a lower, unrelated raster.
        let mut base = false;
        for l in &self.doc.layers {
            if !l.clip { base = false; }
            if (l.clip && !base) || !l.visible || mul(l.opacity, l.fill_opacity) == 0 {
                continue;
            }
            if l.pixels.tile(key).is_none() && crate::effect::compiled(l).is_none() {
                continue;
            }
            self.plans[i].1.push(l);
            base = true;
        }
        &self.plans[i].1
    }

    pub fn sample(&mut self, x: u32, y: u32, with_paper: bool, out: &mut [Color]) {
        let doc = self.doc;
        spans(doc, x, y, out, |region, line| {
            if !self.flat {
                region.visit(line, with_paper);
                return;
            }
            let layers = self.plan(region.key);
            if !layers.is_empty() {
                region.stack(line, None, 0, &mut Coverage::new(), layers.iter().copied());
            }
            region.paper(line, with_paper);
        });
    }
}
