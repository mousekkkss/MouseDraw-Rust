//! Large full-precision working pages can outlive a raster worker's packet.
//! Prefer anonymous, reclaimable pages for a constrained writer. There is
//! no file handle or persistence path, and allocation failure still permits
//! the ordinary heap fallback. No changes to serialized tile data.
use super::*;
use memmap2::MmapMut;
use std::ops::{Deref, DerefMut};

pub(super) enum RawPage {
    Heap(Box<[Color]>),
    Anonymous(MmapMut),
}

impl From<Box<[Color]>> for RawPage {
    fn from(data: Box<[Color]>) -> Self { Self::Heap(data) }
}

impl RawPage {
    fn anonymous() -> Option<Self> {
        let map = MmapMut::map_anon(BYTES).ok()?;
        // Catch alignment or layout differences before publishing the map.
        if bytemuck::try_cast_slice::<u8, Color>(&map).ok()?.len() != PIXELS { return None; }
        Some(Self::Anonymous(map))
    }

    pub(super) fn blank(color: Color, transient: bool) -> Option<Self> {
        if transient && let Some(mut data) = Self::anonymous() {
            if color != CLEAR { data.fill(color); }
            return Some(data);
        }
        let mut data = Vec::new();
        data.try_reserve_exact(PIXELS).ok()?;
        data.resize(PIXELS, color);
        Some(data.into_boxed_slice().into())
    }

    pub(super) fn copy(tile: &Tile, transient: bool) -> Option<Self> {
        if transient && let Some(mut data) = Self::anonymous() {
            tile.copy_pixels(&mut data);
            return Some(data);
        }
        let mut data = Vec::new();
        data.try_reserve_exact(PIXELS).ok()?;
        if let Some(words) = tile.contiguous_pixels() {
            data.extend_from_slice(words);
        } else {
            data.resize(PIXELS, CLEAR);
            tile.copy_pixels(&mut data);
        }
        Some(data.into_boxed_slice().into())
    }
}

impl Deref for RawPage {
    type Target = [Color];
    #[inline]
    fn deref(&self) -> &[Color] {
        match self {
            Self::Heap(data) => data,
            Self::Anonymous(map) => bytemuck::cast_slice(map),
        }
    }
}

impl DerefMut for RawPage {
    #[inline]
    fn deref_mut(&mut self) -> &mut [Color] {
        match self {
            Self::Heap(data) => data,
            Self::Anonymous(map) => bytemuck::cast_slice_mut(map),
        }
    }
}

impl AsRef<[Color]> for RawPage {
    fn as_ref(&self) -> &[Color] { self }
}

impl PartialEq for RawPage {
    fn eq(&self, rhs: &Self) -> bool { **self == **rhs }
}

impl Tile {
    /// Only for scratch restore after compact encodings were tried. The
    /// caller can fall back to a heap page on unsupported systems.
    pub fn transient_copy(words: &[Color]) -> Option<Self> {
        if words.len() != PIXELS { return None; }
        let mut data = RawPage::anonymous()?;
        data.copy_from_slice(words);
        Some(Self::new(Storage::Raw(data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_pages_round_trip_and_never_modify_the_original_or_visible_copy() {
        let mut tiles = Tiles::default();
        let color = [300, 0, 391, 0];
        tiles.transient_row(0, 0, EDGE, color, true).unwrap()[0] = [1, 2, 3, 4];
        let visible = tiles.clone();
        tiles.transient_row(1, 6, EDGE, CLEAR, true).unwrap()[0] = [4, 3, 2, 1];
        assert_eq!(visible.pixel(1, 6), color);
        assert_eq!(tiles.pixel(0, 0), [1, 2, 3, 4]);
        let words = tiles.tile([0, 0]).unwrap();
        assert_eq!(words.buffer_bytes(), BYTES);
        assert_eq!(words.pixel(PIXELS - 1), color);
        let heap = Tile::from_pixels(words.pixels().to_vec()).unwrap();
        assert!(heap.same_pixels(words));
        assert!(Tile::transient_copy(&words.pixels()[1..]).is_none());
        if let Some(restored) = Tile::transient_copy(heap.pixels()) {
            assert!(restored.same_pixels(words));
            assert!(!restored.same_pixels(visible.tile([0, 0]).unwrap()));
        }
        let clear = RawPage::blank(CLEAR, true).unwrap();
        assert!(clear.iter().all(|&v| v == CLEAR));
    }
}
