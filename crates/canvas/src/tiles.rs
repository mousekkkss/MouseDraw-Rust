//! Sparse, persistent rows of tiles. A snapshot costs one Arc increment per layer.
//! No map lookups are needed within a raster span.
use crate::{Color, Coord};
use std::{
    collections::BTreeSet,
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
use rows::{Body, Storage};
pub use rows::ColdBatch;
mod coat_tail;
pub(crate) use coat_tail::CoatTail;

// A raw working page can use the last heap slot needed by its owner or
// a detached band. Test the owner's size class immediately before Arc::new
// on the writer thread. Like the existing multiply preflight, this detects
// exhaustion, not a reservation against a concurrent allocator.
#[cfg(test)]
thread_local! {
    static DENY_INK_OWNER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[inline]
fn checked_owner<T>(value: T) -> Option<Arc<T>> {
    const { assert!(align_of::<T>() <= align_of::<usize>()); }
    let words = 2 + size_of::<T>().div_ceil(size_of::<usize>());
    #[cfg(test)]
    let words = DENY_INK_OWNER.with(|cell| {
        let Some(n) = cell.get() else { return words; };
        cell.set(n.checked_sub(1));
        if n == 0 { usize::MAX } else { words }
    });
    let mut header = Vec::<usize>::new();
    header.try_reserve_exact(words).ok()?;
    std::hint::black_box(header.as_ptr());
    drop(header);
    Some(Arc::new(value))
}

pub struct Tile {
    body: Body,
}
impl Default for Tile {
    fn default() -> Self {
        Self::new(Storage::Raw(vec![CLEAR; PIXELS].into_boxed_slice().into()))
    }
}
impl Tile {
    fn new(storage: Storage) -> Self {
        Self { body: Body::Ordinary(Default::default(), storage) }
    }

    #[inline]
    fn storage(&self) -> Option<&Storage> {
        if let Body::Ordinary(_, storage) = &self.body { Some(storage) } else { None }
    }

    #[inline]
    fn storage_mut(&mut self) -> Option<&mut Storage> {
        if let Body::Ordinary(proof, storage) = &mut self.body {
            // Every mutable view invalidates the immutable coverage proof.
            *proof.get_mut() = 0;
            Some(storage)
        } else { None }
    }

    fn blank_ink(value: Color, transient: bool, start: usize) -> Option<Self> {
        if let Some(data) = RawPage::blank(value, transient) {
            return Some(Self::new(Storage::Raw(data)));
        }
        Self::blank_strips(value, start)
    }

    /// Try the ordinary heap/mapping policies once per detachment. A
    /// fragmented writer keeps its layout across rows and at pen-up.
    #[inline]
    fn prepare_raw(tile: &mut Arc<Self>, transient: bool) -> bool {
        if matches!(tile.storage(), Some(Storage::Raw(_))) && Arc::strong_count(tile) == 1
            && Arc::weak_count(tile) == 0
        {
            return true;
        }
        if tile.has_ink_strips() { return false; }
        if transient {
            // An ordinary RGB tip can follow a multiply as well. Release
            // the old weights before asking for the first writable copy.
            tile.settle_previous_multiply();
        }
        let Some(data) = RawPage::copy(tile, transient) else { return false; };
        let Some(next) = checked_owner(Self::new(Storage::Raw(data))) else { return false; };
        *tile = next;
        true
    }

    #[inline]
    fn working_span(tile: &mut Arc<Self>, transient: bool, start: usize, n: usize) -> Option<&mut [Color]> {
        Self::working_with(tile, transient, start, n, &mut None)
    }

    #[inline]
    fn working_with<'a>(tile: &'a mut Arc<Self>, transient: bool, start: usize, n: usize,
                        reclaim: &mut Option<&dyn Fn() -> bool>) -> Option<&'a mut [Color]> {
        debug_assert!(start < PIXELS && n <= SIDE - start % SIDE);
        if Self::prepare_raw(tile, transient) {
            return Some(&mut Arc::get_mut(tile)?.writable()[start..start + n]);
        }
        Self::strip_span(tile, start, n, reclaim)
    }

    pub fn from_pixels(pixels: Vec<Color>) -> Option<Self> {
        (pixels.len() == PIXELS).then(|| Self::new(Storage::Raw(pixels.into_boxed_slice().into())))
    }
}

mod band;
use band::Directory;
#[derive(Default, Clone)]
pub struct Tiles(Arc<Directory>);
/// A weak cache identity never pins a page or permits pointer-reuse hits.
/// Arc::make_mut detaches outstanding weak identities even for a sole owner.
#[derive(Clone, Debug)]
pub struct TilesToken(std::sync::Weak<Directory>);
impl TilesToken {
    pub fn matches(&self, tiles: &Tiles) -> bool {
        self.0.as_ptr() == Arc::as_ptr(&tiles.0)
    }

    /// Compare the original directory allocations even after both have
    /// expired. Neither token keeps the directory or its pixels alive.
    pub fn same_origin(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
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
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn tile(&self, [x, y]: Coord) -> Option<&Arc<Tile>> {
        self.0.page(x, y)
    }
    /// Inclusive, sparse rectangular query. Empty rows and off-screen
    /// columns do not require a probe for each possible coordinate.
    pub fn window(
        &self,
        [x0, y0]: Coord,
        [x1, y1]: Coord,
    ) -> impl Iterator<Item = (Coord, &Arc<Tile>)> + '_ {
        use std::ops::Bound::{Excluded, Included};
        let end = if x1 >= x0 && y1 >= y0 { Included(y1) } else { Excluded(y0) };
        self.0.range((Included(y0), end)).flat_map(move |(&y, row)| {
            row.range(x0..=x1).map(move |(&x, t)| ([x, y], t))
        })
    }
    pub fn within(&self, columns: u32, rows: u32) -> bool {
        self.0.within(columns, rows)
    }
    pub fn iter(&self) -> impl Iterator<Item = (Coord, &Arc<Tile>)> + '_ {
        self.0
            .range(..)
            .flat_map(|(&y, row)| row.iter().map(move |(&x, p)| ([x, y], p)))
    }
    pub fn set(&mut self, [x, y]: Coord, tile: Option<Arc<Tile>>) {
        Arc::make_mut(&mut self.0).set(x, y, tile);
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
        self.transient_with(x, y, width, blank, transient, &mut None)
    }
    pub(crate) fn transient_with<'a>(&'a mut self, x: u32, y: u32, width: u32, blank: Color,
                                      transient: bool, reclaim: &mut Option<&dyn Fn() -> bool>)
                                      -> Option<&'a mut [Color]> {
        let [cx, cy] = coord(x, y);
        let i = offset(x, y);
        let tile = self.page_or_new(cx, cy, || {
            let make = || checked_owner(Tile::blank_ink(blank, transient, i)?);
            make().or_else(|| {
                if reclaim.take().is_some_and(|ready| ready()) { make() } else { None }
            })
        })?;
        Tile::working_with(tile, transient, i, span(x, width), reclaim)
    }

    pub fn row_mut_with(&mut self, x: u32, y: u32, width: u32, blank: Color) -> &mut [Color] {
        let n = span(x, width);
        let i = offset(x, y);
        let [cx, cy] = coord(x, y);
        let tile = self.page_or_new(cx, cy, || {
            Some(Arc::new(Tile::new(Storage::Raw(vec![blank; PIXELS].into_boxed_slice().into()))))
        }).expect("unconditional blank page");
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
    fn weak_origins_survive_expiry_but_never_cross_a_cow_edit() {
        let mut tiles = Tiles::default();
        tiles.row_mut(0, 0, 1)[0] = [17, 23, 39, 0];
        let left = tiles.token();
        let right = tiles.clone().token();
        let old_page = Arc::downgrade(tiles.tile([0, 0]).unwrap());
        assert!(left.same_origin(&right));
        tiles.row_mut(0, 0, 1)[0] = [17, 23, 39, 0];
        assert!(old_page.upgrade().is_none());
        let detached = tiles.token();
        assert!(!left.matches(&tiles));
        drop(tiles);
        assert!(left.same_origin(&right));
        assert!(!right.same_origin(&detached));
        assert!(!right.same_origin(&Tiles::default().token()));
    }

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
