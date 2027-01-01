//! Optional hints for expensive cold redos. Never retain either image
//! in a FrozenDocument. Each record still contains and verifies the full
//! independent RGBA payload. The neighbouring view can disappear or
//! change without invalidating an archive.
use super::*;

pub(super) struct Hints {
    pub(super) plane: usize,
    layer: u64,
    pages: Vec<(Coord, [u16; 3])>,
}

impl Hints {
    pub(super) fn capture(doc: &Document) -> Option<Self> {
        if doc.edit_mask || doc.depth != mousedraw_canvas::Depth::Sixteen { return None; }
        Self::for_plane(doc, &doc.active_layer().pixels)
    }

    pub(super) fn for_plane(doc: &Document, active: &Tiles) -> Option<Self> {
        if doc.edit_mask || doc.depth != mousedraw_canvas::Depth::Sixteen { return None; }
        if active.len() < 256 { return None; }
        let mut pages = Vec::new();
        for (key, page) in active.iter() {
            let Some(rgb) = page.multiply_tint() else { continue; };
            // Each hint describes a page already charged as a full
            // destination. Do not enlarge an allocation charged at less.
            if page_charge(page) != mousedraw_canvas::tiles::BYTES { continue; }
            if pages.len() == 4096 { break; }
            pages.try_reserve(1).ok()?;
            pages.push((key, rgb));
        }
        if pages.is_empty() { return None; }
        let slot = &doc.active_layer().pixels;
        let plane = planes(doc).position(|tiles| std::ptr::eq(tiles, slot))?;
        Some(Self { plane, layer: doc.active, pages })
    }

    pub(super) fn borrow(&self, current: &Document) -> Option<Tiles> {
        let layer = current.layer(self.layer)?;
        Some(layer.pixels.clone())
    }

    pub(super) fn projection<'a>(&self, key: Coord, base: &'a Tiles) -> Option<(&'a Arc<Tile>, [u16; 3])> {
        let i = self.pages.binary_search_by_key(&(key[1], key[0]), |(k, _)| (k[1], k[0])).ok()?;
        Some((base.tile(key)?, self.pages[i].1))
    }
}

#[cfg(test)]
mod tests;
