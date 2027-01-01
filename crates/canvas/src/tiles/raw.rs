//! Large full-precision working pages can outlive a raster worker's packet.
//! Prefer anonymous, reclaimable pages for a constrained writer. There is
//! no file handle or persistence path, and allocation failure still permits
//! the ordinary heap fallback. No changes to serialized tile data.
use super::*;
use memmap2::MmapMut;
use std::ops::{Deref, DerefMut};

#[cfg(unix)]
#[derive(Default)]
struct MapWindow {
    bytes: usize,
    available: bool,
}

#[cfg(unix)]
impl MapWindow {
    // A long series of independent mappings can exhaust the address space
    // while the heap still has reusable pages. Check occasionally, without
    // touching or holding a reservation across an allocation. Prefer the
    // heap early enough to leave room for the next codec and directory.
    fn accepts(&mut self, n: usize, probe: impl FnOnce() -> bool) -> bool {
        if self.bytes < n {
            self.available = probe();
            self.bytes = 1 << 20;
        }
        self.bytes = self.bytes.saturating_sub(n);
        self.available
    }
}

#[cfg(unix)]
pub(super) fn mapping_space(n: usize) -> bool {
    use std::cell::Cell;
    thread_local! {
        static WINDOW: Cell<MapWindow> = const { Cell::new(MapWindow { bytes: 0, available: false }) };
    }
    WINDOW.with(|slot| {
        let mut window = slot.take();
        let available = window.accepts(n, || MmapMut::map_anon(4 << 20).is_ok());
        slot.set(window);
        available
    })
}

#[cfg(not(unix))]
pub(super) fn mapping_space(_: usize) -> bool { true }


// The ordinary probe reserves a generous window for encoders and
// directory allocations. A failed heap reservation can occur while
// smaller holes are still available in a fragmented address space.
// Keep a separate untouched window through the second attempt, then
// immediately return it to the OS. No file, I/O or persistent reserve.
#[cold]
pub(super) fn last_mapping(n: usize) -> Option<MmapMut> {
    #[cfg(unix)]
    {
        let window = MmapMut::map_anon(1 << 20).ok()?;
        let data = MmapMut::map_anon(n).ok()?;
        drop(window);
        Some(data)
    }
    #[cfg(not(unix))]
    { let _ = n; None }
}

pub(super) enum RawPage<T = Color> {
    // The page length is a type invariant. A fixed array does not carry
    // an additional word for its length on every cold or promoted tile.
    Heap(Box<[T; PIXELS]>),
    Anonymous(Box<[MmapMut; 1]>),
}

impl<T> From<Box<[T]>> for RawPage<T> {
    fn from(data: Box<[T]>) -> Self {
        let Ok(words) = data.try_into() else { panic!("expected exactly one tile"); };
        Self::Heap(words)
    }
}

impl<T: bytemuck::Pod> RawPage<T> {
    fn anonymous() -> Option<Self> {
        let size = PIXELS.checked_mul(size_of::<T>())?;
        if size == 0 || !mapping_space(size) { return None; }
        Self::mapped(MmapMut::map_anon(size).ok()?)
    }

    #[cold]
    fn last(transient: bool) -> Option<Self> {
        if !transient { return None; }
        Self::mapped(last_mapping(PIXELS.checked_mul(size_of::<T>())?)?)
    }

    fn mapped(map: MmapMut) -> Option<Self> {
        // Catch alignment or layout differences before publishing the map.
        if bytemuck::try_cast_slice::<u8, T>(&map).ok()?.len() != PIXELS { return None; }
        // Keep the mapping handle out of ordinary heap-backed pages.
        // Both allocations are fallible, including the handle itself.
        let mut handles = Vec::new();
        handles.try_reserve_exact(1).ok()?;
        handles.push(map);
        Some(Self::Anonymous(handles.into_boxed_slice().try_into().ok()?))
    }

    pub(super) fn metadata_bytes(&self) -> usize {
        if matches!(self, Self::Anonymous(_)) { size_of::<MmapMut>() } else { 0 }
    }

    // These planes change ownership from the pen worker to history and
    // may be released from another thread. Return their address space
    // promptly without forcing small brushes to use separate mappings.
    pub(super) fn zeroed(transient: bool) -> Option<Self> {
        if transient && let Some(data) = Self::anonymous() {
            return Some(data);
        }
        let mut data = Vec::new();
        if data.try_reserve_exact(PIXELS).is_err() { return Self::last(transient); }
        data.resize(PIXELS, T::zeroed());
        Some(data.into_boxed_slice().into())
    }
}

impl RawPage {
    pub(super) fn blank(color: Color, transient: bool) -> Option<Self> {
        #[cfg(test)]
        if Tile::reject_ink_plane() { return None; }
        if transient && let Some(mut data) = Self::anonymous() {
            if color != CLEAR { data.fill(color); }
            return Some(data);
        }
        let mut data = Vec::new();
        if data.try_reserve_exact(PIXELS).is_err() {
            let mut data = Self::last(transient)?;
            if color != CLEAR { data.fill(color); }
            return Some(data);
        }
        data.resize(PIXELS, color);
        Some(data.into_boxed_slice().into())
    }

    pub(super) fn copy(tile: &Tile, transient: bool) -> Option<Self> {
        #[cfg(test)]
        if Tile::reject_ink_plane() { return None; }
        if transient && let Some(mut data) = Self::anonymous() {
            tile.copy_pixels(&mut data);
            return Some(data);
        }
        let mut data = Vec::new();
        if data.try_reserve_exact(PIXELS).is_err() {
            let mut data = Self::last(transient)?;
            tile.copy_pixels(&mut data);
            return Some(data);
        }
        if let Some(words) = tile.contiguous_pixels() {
            data.extend_from_slice(words);
        } else {
            data.resize(PIXELS, CLEAR);
            tile.copy_pixels(&mut data);
        }
        Some(data.into_boxed_slice().into())
    }
}

impl<T: bytemuck::Pod> Deref for RawPage<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        match self {
            Self::Heap(data) => &data[..],
            Self::Anonymous(map) => bytemuck::cast_slice(&map[0]),
        }
    }
}

impl<T: bytemuck::Pod> DerefMut for RawPage<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        match self {
            Self::Heap(data) => &mut data[..],
            Self::Anonymous(map) => bytemuck::cast_slice_mut(&mut map[0]),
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
    /// A cold load that could obtain neither a preferred mapping nor a
    /// contiguous heap page may still fit in a smaller address window.
    pub(super) fn last_copy(words: &[Color]) -> Option<Self> {
        if words.len() != PIXELS { return None; }
        let mut data = RawPage::last(true)?;
        data.copy_from_slice(words);
        Some(Self::new(Storage::Raw(data)))
    }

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
    #[cfg(unix)]
    fn pressure_probe_is_bounded_and_reconsiders_the_allocator_after_a_burst() {
        let mut window = MapWindow::default();
        for ok in [true, false, true] {
            assert_eq!(window.accepts(BYTES, || ok), ok);
            for _ in 1..((1 << 20) / BYTES) {
                assert_eq!(window.accepts(BYTES, || unreachable!()), ok);
            }
        }
        assert_eq!(window.bytes, 0);
    }

    #[test]
    #[cfg(unix)]
    fn smaller_address_window_keeps_the_full_page_and_refuses_invalid_layouts() {
        let rgba: Vec<Color> = (0..PIXELS).map(|i| [i as u16, 0, 1117, (i % 997) as u16]).collect();
        let page = Tile::last_copy(&rgba).unwrap();
        assert_eq!(page.contiguous_pixels().unwrap(), &rgba);
        assert!(Tile::last_copy(&rgba[1..]).is_none());
        assert!(RawPage::<u16>::last(false).is_none());
        let alpha = RawPage::<u16>::last(true).unwrap();
        assert_eq!(alpha.len(), PIXELS);
        assert!(alpha.iter().all(|&v| v == 0));
        for n in [1, BYTES - 8, BYTES + 8] {
            assert!(RawPage::<Color>::mapped(MmapMut::map_anon(n).unwrap()).is_none());
        }
    }

    #[test]
    fn cold_pages_fit_the_original_slice_descriptor() {
        assert!(size_of::<RawPage>() <= size_of::<Box<[Color]>>());
        assert!(size_of::<RawPage<u16>>() <= size_of::<Box<[u16]>>());
        assert_eq!(RawPage::<u16>::zeroed(false).unwrap().metadata_bytes(), 0);
    }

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
