//! A colored contact can leave thousands of 8 KiB blocks in a raster
//! worker's allocator long after the worker gives its last frame to the
//! history thread. Only an explicitly constrained contact is eligible.
//! Each direct block can be released by any reader without waiting for
//! that worker to run again. No file, allocator tuning or lossy packing.
use super::{Color, SIDE};
use crate::StrokeMemory;

const LEN: usize = SIDE * SIDE;

#[derive(Default)]
pub(super) enum Pigment {
    #[default]
    Empty,
    Heap(Box<[Color]>),
    #[cfg(any(target_os = "linux", target_os = "android"))]
    Direct(memmap2::MmapMut),
}

impl From<Box<[Color]>> for Pigment {
    fn from(colors: Box<[Color]>) -> Self {
        if colors.is_empty() { Self::Empty }
        else {
            assert_eq!(colors.len(), LEN);
            Self::Heap(colors)
        }
    }
}

impl Clone for Pigment {
    fn clone(&self) -> Self { Self::from(Box::<[Color]>::from(&self[..])) }
}

impl std::ops::Deref for Pigment {
    type Target = [Color];
    #[inline]
    fn deref(&self) -> &[Color] {
        match self {
            Self::Empty => &[],
            Self::Heap(words) => words,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Self::Direct(data) => bytemuck::cast_slice(&data[..]),
        }
    }
}

impl std::ops::DerefMut for Pigment {
    #[inline]
    fn deref_mut(&mut self) -> &mut [Color] {
        match self {
            Self::Empty => &mut [],
            Self::Heap(words) => words,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            Self::Direct(data) => bytemuck::cast_slice_mut(&mut data[..]),
        }
    }
}

impl Pigment {
    #[inline]
    pub(super) fn blank(memory: &StrokeMemory) -> Option<Self> {
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if memory.direct_pages() {
            return Self::bounded(memory, None);
        }
        memory.words([0; 4], LEN).map(Self::Heap)
    }

    pub(super) fn duplicate(memory: &StrokeMemory, src: &[Color]) -> Option<Self> {
        debug_assert_eq!(src.len(), LEN);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if memory.direct_pages() {
            return Self::bounded(memory, Some(src));
        }
        memory.copy_words(src).map(Self::Heap)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[cold]
    fn bounded(memory: &StrokeMemory, src: Option<&[Color]>) -> Option<Self> {
        if let Some(mut page) = Self::direct(false) {
            if let Some(data) = src { page.copy_from_slice(data); }
            return Some(page);
        }
        // A failed 4 MiB probe usually means an existing heap can reuse
        // old blocks. Refuse the transaction only after both backings
        // have declined. No partially initialized data is published.
        let mut colors = Vec::new();
        if colors.try_reserve_exact(LEN).is_ok() {
            match src {
                Some(data) => colors.extend_from_slice(data),
                None => colors.resize(LEN, [0; 4]),
            }
            return Some(Self::Heap(colors.into_boxed_slice()));
        }
        Self::last(memory, src)
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[cold]
    fn last(memory: &StrokeMemory, src: Option<&[Color]>) -> Option<Self> {
        if !memory.direct_pages() { return None; }
        if let Some(mut page) = Self::direct(true) {
            if let Some(data) = src { page.copy_from_slice(data); }
            return Some(page);
        }
        memory.refuse();
        None
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[cold]
    fn direct(last: bool) -> Option<Self> {
        use memmap2::MmapMut;
        use std::cell::Cell;
        const BYTES: usize = LEN * size_of::<Color>();
        const _: () = assert!(BYTES == 8192);
        // Never round an 8 KiB block up to a larger system page.
        if !BYTES.is_multiple_of(rustix::param::page_size()) { return None; }
        // Leave space for the next directory and the codec. On systems
        // with a reserved heap arena the heap may still have plenty of
        // free pages after this zero-touch probe was turned down.
        thread_local! {
            static WINDOW: Cell<(u8, bool)> = const { Cell::new((0, false)) };
        }
        let available = last || WINDOW.with(|slot| {
            let (n, old) = slot.get();
            if n == 0 {
                let ok = MmapMut::map_anon(4 << 20).is_ok();
                slot.set((63, ok));
                ok
            } else {
                slot.set((n - 1, old));
                old
            }
        });
        if !available { return None; }
        // After a real heap refusal leave 1 MiB untouched throughout
        // this individual attempt, as for a full destination page.
        let guard = if last { Some(MmapMut::map_anon(1 << 20).ok()?) } else { None };
        let data = MmapMut::map_anon(BYTES).ok()?;
        drop(guard);
        if bytemuck::try_cast_slice::<u8, Color>(&data[..]).ok()?.len() != LEN { return None; }
        Some(Self::Direct(data))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn final_attempt_preserves_blank_and_copied_blocks_and_never_clears_refusal() {
        let memory = StrokeMemory::tracked();
        assert!(Pigment::last(&memory, None).is_none());
        memory.release_color_pages();
        if (LEN * size_of::<Color>()).is_multiple_of(rustix::param::page_size()) {
            let mut first = Pigment::last(&memory, None).unwrap();
            assert!(first.iter().all(|p| *p == [0; 4]));
            first[LEN-1] = [65535, 314, 159, 0];
            let next = Pigment::last(&memory, Some(&first)).unwrap();
            assert_eq!(&*first, &*next);
            assert_ne!(first.as_ptr(), next.as_ptr());
            assert!(!memory.refused());
        } else {
            assert!(Pigment::last(&memory, None).is_none());
            assert!(memory.refused());
        }
        memory.refuse();
        assert!(Pigment::last(&memory, None).is_none());
        assert!(memory.refused());
    }

    #[test]
    fn transient_color_is_zeroed_independent_and_can_outlive_its_writer() {
        let memory = StrokeMemory::tracked();
        assert!(matches!(Pigment::blank(&memory), Some(Pigment::Heap(_))));
        memory.release_color_pages();
        let mut page = Pigment::blank(&memory).unwrap();
        assert_eq!(page.len(), LEN);
        assert!(page.iter().all(|&c| c == [0; 4]));
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if rustix::param::page_size() == 4096 { assert!(matches!(&page, Pigment::Direct(_))); }
        for (i, pixel) in page.iter_mut().enumerate() {
            *pixel = [i as u16, 7, 65535, (i * 13) as u16];
        }
        let next = Pigment::duplicate(&memory, &page).unwrap();
        assert_ne!(page.as_ptr(), next.as_ptr());
        assert_eq!(&*page, &*next);
        let snapshot = next.clone();
        page[14] = [0; 4];
        assert_ne!(page[14], next[14]);
        memory.refuse();
        assert!(Pigment::blank(&memory).is_none());
        assert!(Pigment::duplicate(&memory, &page).is_none());
        drop(memory);
        std::thread::spawn(move || {
            assert_eq!(&*next, &*snapshot);
            assert_eq!(next[0], [0, 7, 65535, 0]);
        }).join().unwrap();
    }
}
