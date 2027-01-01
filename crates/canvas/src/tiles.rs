//! Sparse, persistent rows of tiles. A snapshot costs one Arc increment per layer.
//! No map lookups are needed within a raster span.
use crate::{Color, Coord};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub const SIDE: usize = 128;
pub const EDGE: u32 = SIDE as u32;
pub const PIXELS: usize = SIDE * SIDE;
pub const BYTES: usize = PIXELS * size_of::<Color>();
pub const CLEAR: Color = [0; 4];
static EMPTY: [Color; SIDE] = [CLEAR; SIDE];

mod raw;
use raw::RawPage;
mod quantize;
#[cfg(test)]
mod directory_bench;
mod rows;
use rows::Storage;

pub struct Tile {
    storage: Storage,
    opaque: std::sync::OnceLock<bool>,
}
impl Default for Tile {
    fn default() -> Self {
        Self::new(Storage::Raw(vec![CLEAR; PIXELS].into_boxed_slice().into()))
    }
}
impl Tile {
    fn new(storage: Storage) -> Self {
        Self { storage, opaque: Default::default() }
    }

    fn blank_ink(value: Color, transient: bool) -> Option<Self> {
        Some(Self::new(Storage::Raw(RawPage::blank(value, transient)?)))
    }

    #[inline]
    fn ink_mut(tile: &mut Arc<Self>) -> Option<&mut [Color]> {
        Self::working_copy(tile, false)
    }

    /// Keep the old page (and any visible prefix) intact until the
    /// replacement is complete. Arc::make_mut alone clones infallibly.
    #[inline]
    fn working_copy(tile: &mut Arc<Self>, transient: bool) -> Option<&mut [Color]> {
        if Arc::strong_count(tile) > 1 || !matches!(tile.storage, Storage::Raw(_)) {
            let data = RawPage::copy(tile, transient)?;
            *tile = Arc::new(Self::new(Storage::Raw(data)));
        }
        Some(Arc::make_mut(tile).writable())
    }

    pub fn from_pixels(pixels: Vec<Color>) -> Option<Self> {
        (pixels.len() == PIXELS).then(|| Self::new(Storage::Raw(pixels.into_boxed_slice().into())))
    }
}

type Band = BTreeMap<u32, Arc<Tile>>;
#[derive(Default, Clone)]
pub struct Tiles(Arc<BTreeMap<u32, Arc<Band>>>);
/// A weak cache identity never pins a page or permits pointer-reuse hits.
/// Arc::make_mut detaches outstanding weak identities even for a sole owner.
#[derive(Clone, Debug)]
pub struct TilesToken(std::sync::Weak<BTreeMap<u32, Arc<Band>>>);
impl TilesToken {
    pub fn matches(&self, tiles: &Tiles) -> bool {
        self.0.as_ptr() == Arc::as_ptr(&tiles.0)
    }
}

pub fn coord(x: u32, y: u32) -> Coord {
    [x / EDGE, y / EDGE]
}
pub fn offset(x: u32, y: u32) -> usize {
    ((y % EDGE) * EDGE + x % EDGE) as usize
}

impl Tiles {
    pub fn token(&self) -> TilesToken {
        TilesToken(Arc::downgrade(&self.0))
    }
    pub fn len(&self) -> usize {
        self.0.values().map(|b| b.len()).sum()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn tile(&self, [x, y]: Coord) -> Option<&Arc<Tile>> {
        self.0.get(&y)?.get(&x)
    }
    /// Inclusive, sparse rectangular query. Empty rows and off-screen
    /// columns do not require a probe for each possible coordinate.
    pub fn window(
        &self,
        [x0, y0]: Coord,
        [x1, y1]: Coord,
    ) -> impl Iterator<Item = (Coord, &Arc<Tile>)> + '_ {
        self.0.range(y0..=y1.max(y0)).flat_map(move |(&y, row)| {
            row.range(x0..=x1.max(x0))
                .filter(move |_| x1 >= x0 && y1 >= y0)
                .map(move |(&x, t)| ([x, y], t))
        })
    }
    pub fn within(&self, columns: u32, rows: u32) -> bool {
        self.0.last_key_value().is_none_or(|(&y, _)| y < rows)
            && self
                .0
                .values()
                .all(|row| row.last_key_value().is_none_or(|(&x, _)| x < columns))
    }
    pub fn iter(&self) -> impl Iterator<Item = (Coord, &Arc<Tile>)> + '_ {
        self.0
            .iter()
            .flat_map(|(&y, row)| row.iter().map(move |(&x, p)| ([x, y], p)))
    }
    pub fn set(&mut self, [x, y]: Coord, tile: Option<Arc<Tile>>) {
        let rows = Arc::make_mut(&mut self.0);
        if let Some(t) = tile {
            Arc::make_mut(rows.entry(y).or_default()).insert(x, t);
        } else if let Some(b) = rows.get_mut(&y) {
            Arc::make_mut(b).remove(&x);
            if b.is_empty() {
                rows.remove(&y);
            }
        }
    }
    pub fn prune(&mut self, dirty: &BTreeSet<Coord>) {
        for &key in dirty {
            if self.tile(key).is_some_and(|p| p.is_empty()) {
                self.set(key, None);
            }
        }
    }
    pub fn pixel(&self, x: u32, y: u32) -> Color {
        self.pixel_or(x, y, CLEAR)
    }
    /// Sample a sparse plane with a non-transparent default (e.g. a mask)
    /// without expanding a row-packed page.
    #[inline]
    pub fn pixel_or(&self, x: u32, y: u32, blank: Color) -> Color {
        self.tile(coord(x, y))
            .map_or(blank, |t| t.pixel(offset(x, y)))
    }
    /// Like row(), but a cold page stays compact. The returned borrow
    /// may refer either to the immutable page or to the supplied row.
    #[inline]
    pub fn scan_row<'a>(&'a self, x:u32, y:u32, width:u32,
                        scratch:&'a mut [Color;SIDE]) -> &'a [Color] {
        let n=span(x,width);
        self.tile(coord(x,y)).map_or(&EMPTY[..n], |t|t.scan(offset(x,y),&mut scratch[..n]))
    }

    pub fn row(&self, x: u32, y: u32, width: u32) -> &[Color] {
        let n = span(x, width);
        let i = offset(x, y);
        self.tile(coord(x, y))
            .map_or(&EMPTY[..n], |t| t.span(i, n))
    }
    pub fn row_mut(&mut self, x: u32, y: u32, width: u32) -> &mut [Color] {
        self.row_mut_with(x, y, width, CLEAR)
    }
    #[inline]
    pub(crate) fn ink_row(&mut self, x: u32, y: u32, width: u32, blank: Color) -> Option<&mut [Color]> {
        self.transient_row(x, y, width, blank, false)
    }
    pub(crate) fn transient_row(&mut self, x: u32, y: u32, width: u32, blank: Color,
                                transient: bool) -> Option<&mut [Color]> {
        use std::collections::btree_map::Entry;
        let [cx, cy] = coord(x, y);
        let band = Arc::make_mut(&mut self.0).entry(cy).or_default();
        let tile = match Arc::make_mut(band).entry(cx) {
            Entry::Occupied(p) => p.into_mut(),
            Entry::Vacant(p) => {
                let data = RawPage::blank(blank, transient)?;
                p.insert(Arc::new(Tile::new(Storage::Raw(data))))
            }
        };
        let i = offset(x, y);
        Some(&mut Tile::working_copy(tile, transient)?[i..i + span(x, width)])
    }

    pub fn row_mut_with(&mut self, x: u32, y: u32, width: u32, blank: Color) -> &mut [Color] {
        let n = span(x, width);
        let i = offset(x, y);
        let [cx, cy] = coord(x, y);
        let band = Arc::make_mut(&mut self.0).entry(cy).or_default();
        let tile = Arc::make_mut(band).entry(cx).or_insert_with(|| {
            Arc::new(Tile::new(Storage::Raw(vec![blank; PIXELS].into_boxed_slice().into())))
        });
        &mut Arc::make_mut(tile).writable()[i..i + n]
    }
    pub fn iter_rect(
        &self,
        lo: Coord,
        hi: Coord,
    ) -> impl Iterator<Item = (Coord, &Arc<Tile>)> + '_ {
        let x1 = lo[0].max(hi[0]);
        let y1 = lo[1].max(hi[1]);
        self.0
            .range(lo[1]..y1)
            .flat_map(move |(&y, row)| row.range(lo[0]..x1).map(move |(&x, p)| ([x, y], p)))
    }
    pub fn blit(&mut self, origin: [u32; 2], size: [u32; 2], pixels: &[Color], width: u32) {
        let [x, y] = origin;
        let [w, h] = size;
        assert!(x <= width && w <= width - x && h.checked_add(y).is_some());
        assert_eq!(pixels.len(), w as usize * h as usize);
        for j in 0..h {
            let mut i = 0;
            while i < w {
                let n = span(x + i, x + w);
                let src = (w as usize * j as usize) + i as usize;
                let part = &pixels[src..src + n];
                if self.tile(coord(x + i, y + j)).is_some() || part.iter().any(|p| *p != CLEAR) {
                    self.row_mut(x + i, y + j, width)[..n].copy_from_slice(part);
                }
                i += n as u32;
            }
        }
    }
}
pub fn span(x: u32, width: u32) -> usize {
    (EDGE - x % EDGE).min(width.saturating_sub(x)) as usize
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshots_copy_only_written_tile() {
        let mut tiles = Tiles::default();
        tiles.row_mut(2, 4, 16384)[0] = [123, 0, 0, 0];
        tiles.row_mut(128, 4, 16384)[0] = [1; 4];
        let old = tiles.clone();
        tiles.row_mut(2, 4, 16384)[0] = CLEAR;
        assert!(Arc::ptr_eq(
            old.tile([1, 0]).unwrap(),
            tiles.tile([1, 0]).unwrap()
        ));
        assert_eq!(old.pixel(2, 4), [123, 0, 0, 0]);
        tiles.prune(&BTreeSet::from([[0, 0]]));
        assert_eq!(tiles.len(), 1);
        assert_eq!(old.len(), 2);
    }
    #[test]
    fn edge_blit_and_empty() {
        let mut p = Tiles::default();
        p.blit(
            [127, 127],
            [2, 2],
            &[CLEAR, CLEAR, [65280, 10, 11, 0], [7; 4]],
            129,
        );
        assert_eq!(p.len(), 2);
        assert_eq!(p.row(128, 128, 129), &[[7; 4]]);
        assert_eq!(p.pixel(127, 128), [65280, 10, 11, 0]);
    }
}
