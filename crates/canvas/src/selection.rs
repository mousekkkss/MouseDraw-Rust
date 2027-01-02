//! A sparse, copy-on-write A16 selection. A full selection and its inverse
//! require no allocated pages. Missing pages inherit the background coverage.
use crate::{Coord, EDGE, Layer, PIXELS, SIDE, Tiles, tiles};
use std::{collections::BTreeMap, sync::Arc};
// Keep the samples outside the Arc allocation. A weak handle in the scratch
// directory must not keep 32 KiB of coverage allocated after the last edit
// using it has been parked.
#[derive(Clone)]
pub struct SelectionPage(Box<[u16]>);

impl SelectionPage {
    pub fn new(values: Vec<u16>) -> Result<Self, String> {
        if values.len() != PIXELS {
            return Err("选区图块无效".into());
        }
        Ok(Self(values.into_boxed_slice()))
    }

    pub fn values(&self) -> &[u16] {
        &self.0
    }

    /// One immutable inverse per recently used input page. Borrow keys
    /// from this traversal so neither address reuse nor a later mutation
    /// can produce a hit. Equal samples in separate allocations stay separate.
    pub fn inverter<'a>() -> impl FnMut(&'a Arc<Self>) -> Arc<Self> {
        let mut recent: [Option<(&'a Arc<Self>, Arc<Self>)>; 16] = [const { None }; 16];
        let mut next = 0;
        move |page: &'a Arc<Self>| {
            // All occurrences in the immutable directory remain alive.
            let shared = Arc::strong_count(page) > 1;
            if shared && let Some((_, output)) = recent.iter().flatten()
                .find(|(source, _)| Arc::ptr_eq(source, page))
            {
                return Arc::clone(output);
            }
            let output = Arc::new(Self(page.values().iter().map(|&a| !a).collect()));
            if shared {
                recent[next] = Some((page, Arc::clone(&output)));
                next = (next + 1) % recent.len();
            }
            output
        }
    }
}

type Page = Arc<SelectionPage>;
#[derive(Clone, Debug)]
pub struct SelectionToken {
    size: Coord,
    base: u16,
    pages: std::sync::Weak<BTreeMap<Coord, Page>>,
}
impl SelectionToken {
    pub fn matches(&self, s: &Selection) -> bool {
        self.size == s.size && self.base == s.base() && self.pages.as_ptr() == Arc::as_ptr(&s.pages)
    }
}
#[derive(Clone)]
pub struct Selection {
    size: Coord,
    base: Arc<[u16; SIDE]>,
    pages: Arc<BTreeMap<Coord, Page>>,
}
impl Selection {
    pub fn token(&self) -> SelectionToken {
        SelectionToken {
            size: self.size,
            base: self.base(),
            pages: Arc::downgrade(&self.pages),
        }
    }
    pub fn new(size: Coord, base: u16) -> Self {
        Self {
            size,
            base: Arc::new([base; SIDE]),
            pages: Arc::default(),
        }
    }
    pub fn size(&self) -> Coord {
        self.size
    }
    pub fn base(&self) -> u16 {
        self.base[0]
    }
    pub fn bytes(&self) -> usize {
        self.pages.len() * PIXELS * 2
    }
    pub fn same(&self, other: &Self) -> bool {
        self.size == other.size
            && self.base() == other.base()
            && Arc::ptr_eq(&self.pages, &other.pages)
    }
    /// Restore a saved directory identity after reconstructing and validating
    /// all coverage. Never replace a decoded page with a different allocation,
    /// even if the samples compare equal. Call on the history worker.
    pub fn reuse_identical_directory(&mut self, token: &SelectionToken) -> bool {
        if self.size != token.size || self.base() != token.base {
            return false;
        }
        let Some(prior) = token.pages.upgrade() else { return false; };
        if prior.len() != self.pages.len()
            || prior.iter().zip(self.pages.iter()).any(|((a, left), (b, right))| {
                a != b || !Arc::ptr_eq(left, right)
            })
        {
            return false;
        }
        self.pages = prior;
        true
    }
    pub fn row(&self, x: u32, y: u32) -> &[u16] {
        if x >= self.size[0] || y >= self.size[1] {
            return &[];
        }
        let n = tiles::span(x, self.size[0]);
        let i = tiles::offset(x, y);
        self.pages
            .get(&tiles::coord(x, y))
            .map_or(&self.base[..n], |p| &p.0[i..i + n])
    }
    pub fn row_mut(&mut self, x: u32, y: u32) -> &mut [u16] {
        if x >= self.size[0] || y >= self.size[1] {
            return &mut [];
        }
        let i = tiles::offset(x, y);
        let n = tiles::span(x, self.size[0]);
        let fill = self.base();
        let p = Arc::make_mut(&mut self.pages)
            .entry(tiles::coord(x, y))
            .or_insert_with(|| Arc::new(SelectionPage(vec![fill; PIXELS].into_boxed_slice())));
        &mut Arc::make_mut(p).0[i..i + n]
    }
    pub fn value(&self, x: u32, y: u32) -> u16 {
        self.row(x, y).first().copied().unwrap_or(0)
    }
    pub fn iter(&self) -> impl Iterator<Item = (Coord, &[u16])> {
        self.shared_pages().map(|(k, p)| (k, p.values()))
    }
    /// Immutable handles for sharing live coverage across scratch restores.
    pub fn shared_pages(&self) -> impl Iterator<Item = (Coord, &Arc<SelectionPage>)> {
        self.pages.iter().map(|(k, p)| (*k, p))
    }
    pub fn page(&self, key: Coord) -> Option<&[u16]> {
        self.pages.get(&key).map(|t| t.values())
    }
    pub fn set_page(&mut self, key: Coord, values: Vec<u16>) -> Result<(), String> {
        self.set_shared_page(key, Arc::new(SelectionPage::new(values)?))
    }
    pub fn set_shared_page(&mut self, key: Coord, page: Arc<SelectionPage>) -> Result<(), String> {
        if key[0] >= self.size[0].div_ceil(EDGE) || key[1] >= self.size[1].div_ceil(EDGE) {
            return Err("选区图块无效".into());
        }
        if page.values().iter().all(|&a| a == self.base()) {
            Arc::make_mut(&mut self.pages).remove(&key);
        } else {
            Arc::make_mut(&mut self.pages).insert(key, page);
        }
        Ok(())
    }
    pub fn invert(&mut self) {
        let fill = !self.base();
        self.base = Arc::new([fill; SIDE]);
        if Arc::strong_count(&self.pages) > 1 {
            // The editor retains the old directory for undo. Construct its
            // inverse from immutable handles without detaching every alias.
            // Keep even explicit background pages on this in-place API.
            let mut pages = BTreeMap::new();
            {
                let mut invert = SelectionPage::inverter();
                for (&key, page) in self.pages.iter() {
                    pages.insert(key, invert(page));
                }
            }
            self.pages = Arc::new(pages);
            return;
        }
        for page in Arc::make_mut(&mut self.pages).values_mut() {
            for alpha in &mut Arc::make_mut(page).0 {
                *alpha = !*alpha;
            }
        }
    }
    pub fn trim(&mut self) {
        let fill = self.base();
        Arc::make_mut(&mut self.pages).retain(|_, p| p.values().iter().any(|&a| a != fill));
    }
    pub fn from_alpha(size: Coord, source: &Tiles, base: u16) -> Self {
        let mut out = Self::new(size, base);
        for (k, t) in source.iter() {
            let _ = out.set_page(k, t.read_pixels().iter().map(|p| p[3]).collect());
        }
        out
    }
    pub fn rectangle(size: Coord, start: Coord, end: Coord) -> Self {
        let mut out = Self::new(size, 0);
        if start == [0, 0] && end == size {
            return Self::new(size, u16::MAX);
        }
        let right = end[0].min(size[0]);
        for y in start[1]..end[1].min(size[1]) {
            let mut x = start[0];
            while x < right {
                let n = tiles::span(x, right);
                out.row_mut(x, y)[..n].fill(u16::MAX);
                x += n as u32;
            }
        }
        out
    }
    pub fn bounds(&self) -> Option<[u32; 4]> {
        let mut min = self.size;
        let mut max = [0, 0];
        if self.base() > 0 && self.pages.is_empty() {
            return Some([0, 0, self.size[0], self.size[1]]);
        }
        let mut visit = |[cx, cy]: Coord, page: Option<&[u16]>| {
            let x = cx * EDGE;
            let y = cy * EDGE;
            let w = (self.size[0] - x).min(EDGE);
            let h = (self.size[1] - y).min(EDGE);
            if x >= min[0] && y >= min[1] && x + w <= max[0] && y + h <= max[1] {
                return;
            }
            if let Some(values) = page {
                for j in 0..h {
                    let offset = j as usize * SIDE;
                    let row = &values[offset..offset + w as usize];
                    if let Some(l) = row.iter().position(|a| *a > 0) {
                        let r = row.iter().rposition(|a| *a > 0).unwrap();
                        min[0] = min[0].min(x + l as u32);
                        max[0] = max[0].max(x + r as u32 + 1);
                        min[1] = min[1].min(y + j);
                        max[1] = max[1].max(y + j + 1);
                    }
                }
            } else {
                min[0] = min[0].min(x);
                max[0] = max[0].max(x + w);
                min[1] = min[1].min(y);
                max[1] = max[1].max(y + h);
            }
        };
        if self.base() == 0 {
            for (key, page) in self.iter() {
                visit(key, Some(page));
            }
        } else {
            for y in 0..self.size[1].div_ceil(EDGE) {
                for x in 0..self.size[0].div_ceil(EDGE) {
                    visit([x, y], self.page([x, y]));
                }
            }
        }
        (min[0] < max[0] && min[1] < max[1]).then_some([min[0], min[1], max[0], max[1]])
    }
    pub fn install_mask(&self, layer: &mut Layer) {
        let mut mask = Tiles::default();
        for (key, alpha) in self.iter() {
            let values = alpha.iter().map(|&a| [0, 0, 0, a]).collect();
            mask.set(key, crate::Tile::from_pixels(values).map(Arc::new));
        }
        layer.mask = Some(mask);
        layer.mask_default = self.base();
        layer.mask_enabled = true;
        layer.mask_density = u16::MAX;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inverse_and_edge_transitions_stay_sparse() {
        let mut s = Selection::rectangle([16384; 2], [127, 127], [130, 129]);
        let other = s.clone();
        assert_eq!(s.bounds(), Some([127, 127, 130, 129]));
        assert_eq!(s.bytes(), 4 * PIXELS * 2);
        s.invert();
        assert_eq!(s.value(127, 127), 0);
        assert_eq!(s.value(0, 0), 65535);
        assert_eq!(s.bounds(), Some([0, 0, 16384, 16384]));
        assert_eq!(other.value(127, 127), 65535);
        assert_eq!(
            Selection::rectangle([65536; 2], [0, 0], [65536; 2]).bytes(),
            0
        );
    }
}
