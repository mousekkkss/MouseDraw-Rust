//! Reader-local allocation groups for small immutable load records. A
//! dropped tile must release its own expanded views immediately, even
//! when all the other records in its allocation are still visible.
use super::*;
use once_cell::race::OnceBox;
use std::sync::{Weak, atomic::AtomicU8};

const SOLIDS: usize = 64;
const RAMPS: usize = 16;
type Group<T, const N: usize> = [OnceLock<T>; N];

pub(in crate::tiles) struct ShortRamp {
    lines: runs::Ramps,
    opaque: bool,
}

#[derive(Default)]
pub(in crate::tiles) struct Views {
    row: OnceLock<Box<[Color; SIDE]>>,
    full: OnceLock<RawPage>,
}

// Keep the proof or slot byte next to the tag. Both the ordinary
// storage and the two pointers of a grouped page then start at the
// same aligned offset. No tagged pointers or allocator assumptions.
#[repr(u8)]
pub(in crate::tiles) enum Body {
    Ordinary(AtomicU8, Storage),
    Solid(u8, Arc<Group<Color, SOLIDS>>, OnceBox<Views>),
    Ramp(u8, Arc<Group<ShortRamp, RAMPS>>, OnceBox<Views>),
}

struct Builder<T, const N: usize> {
    group: Weak<Group<T, N>>,
    next: usize,
}

impl<T, const N: usize> Default for Builder<T, N> {
    fn default() -> Self { Self { group: Weak::new(), next: 0 } }
}

impl<T, const N: usize> Builder<T, N> {
    fn put(&mut self, value: T) -> (u8, Arc<Group<T, N>>) {
        let group = self.group.upgrade().unwrap_or_else(|| {
            let slots = Arc::new([const { OnceLock::new() }; N]);
            self.group = Arc::downgrade(&slots);
            self.next = 0;
            slots
        });
        let index = self.next;
        assert!(group[index].set(value).is_ok());
        self.next += 1;
        if self.next == N { self.group = Weak::new(); }
        (index as u8, group)
    }
}

fn reserved<T>(_: &Arc<T>) -> usize { size_of::<T>() + 2 * size_of::<usize>() }

/// A batch is local to a document read. The builder has no strong
/// reference to any loaded tile or group.
#[derive(Default)]
pub struct ColdBatch {
    solids: Builder<Color, SOLIDS>,
    ramps: Builder<ShortRamp, RAMPS>,
}

impl ColdBatch {
    /// Same lossless encodings as compact_samples. The second result
    /// charges newly reserved bytes, including a group's unused slots
    /// and both Arc counters, exactly once for the reader's limit.
    pub fn compact(&mut self, src: &[Color], aggressive: bool) -> Option<(Tile, usize)> {
        let tile = Tile::pack_samples(src, aggressive, false, Some(self))?;
        Some(Self::charged(tile))
    }

    /// Build a group slot directly when the source describes a single
    /// verified, repeated color, including hidden RGB below zero alpha.
    pub fn uniform(&mut self, color: Color) -> (Tile, usize) {
        Self::charged(self.solid(color))
    }

    fn charged(tile: Tile) -> (Tile, usize) {
        let charge = match &tile.body {
            Body::Ordinary(..) => tile.buffer_bytes(),
            Body::Solid(0, group, _) => reserved(group),
            Body::Ramp(0, group, _) => reserved(group),
            _ => 0,
        };
        (tile, charge)
    }

    pub(super) fn solid(&mut self, color: Color) -> Tile {
        let (slot, group) = self.solids.put(color);
        Tile { body: Body::Solid(slot, group, OnceBox::new()) }
    }

    pub(super) fn ramp(&mut self, lines: runs::Ramps, opaque: bool) -> Tile {
        debug_assert!(lines.is_inline());
        let (slot, group) = self.ramps.put(ShortRamp { lines, opaque });
        Tile { body: Body::Ramp(slot, group, OnceBox::new()) }
    }
}

#[derive(Clone, Copy)]
enum Record<'a> {
    Solid(&'a Color),
    Ramp(&'a ShortRamp),
}

#[derive(Clone, Copy)]
pub(in crate::tiles::rows) struct Loaded<'a> {
    record: Record<'a>,
    views: &'a OnceBox<Views>,
}

impl Tile {
    #[inline]
    pub(in crate::tiles::rows) fn loaded(&self) -> Option<Loaded<'_>> {
        match &self.body {
            Body::Ordinary(..) => None,
            Body::Solid(i, group, views) => Some(Loaded {
                record: Record::Solid(group[*i as usize].get().unwrap()), views,
            }),
            Body::Ramp(i, group, views) => Some(Loaded {
                record: Record::Ramp(group[*i as usize].get().unwrap()), views,
            }),
        }
    }

    pub(in crate::tiles::rows) fn loaded_bytes(&self) -> usize {
        // Only individual tiles own strong group handles. Cloned Arc<Tile>
        // snapshots never affect the share. Round up and redistribute the
        // reserved bytes as records are edited away.
        let share = match &self.body {
            Body::Ordinary(..) => unreachable!(),
            Body::Solid(_, group, _) => reserved(group).div_ceil(Arc::strong_count(group)),
            Body::Ramp(_, group, _) => reserved(group).div_ceil(Arc::strong_count(group)),
        };
        share + self.loaded().unwrap().view_bytes()
    }
}

impl<'a> Loaded<'a> {
    fn view_bytes(self) -> usize {
        let Some(views) = self.views.get() else { return 0; };
        size_of::<Views>() + usize::from(views.row.get().is_some()) * size_of::<[Color; SIDE]>()
            + views.full.get().map_or(0, |p| BYTES + p.metadata_bytes())
    }

    pub(super) fn restore_bytes(self) -> usize {
        // A workset thaw creates the standalone encoding. Its budget
        // cannot depend on which neighbours survived a later edit.
        let standalone = match self.record {
            Record::Solid(_) => size_of::<Solid>(),
            Record::Ramp(_) => size_of::<Ramp>(),
        };
        standalone + self.view_bytes()
    }

    #[inline]
    pub(in crate::tiles::rows) fn solid(self) -> Option<&'a Color> {
        if let Record::Solid(c) = self.record { Some(c) } else { None }
    }

    pub(in crate::tiles::rows) fn opaque(self) -> bool {
        match self.record {
            Record::Solid(c) => c[3] == u16::MAX,
            Record::Ramp(r) => r.opaque,
        }
    }

    #[inline]
    pub(in crate::tiles::rows) fn full(self) -> Option<&'a [Color]> {
        self.views.get()?.full.get().map(AsRef::as_ref)
    }

    #[inline]
    pub(in crate::tiles::rows) fn pixel(self, at: usize) -> Color {
        assert!(at < PIXELS);
        match self.record {
            Record::Solid(c) => *c,
            Record::Ramp(r) => r.lines.pixel(at / SIDE, at % SIDE),
        }
    }

    #[inline]
    pub(in crate::tiles::rows) fn copy(self, at: usize, dst: &mut [Color]) {
        assert!(at <= PIXELS && dst.len() <= PIXELS - at);
        match self.record {
            Record::Solid(c) => dst.fill(*c),
            Record::Ramp(r) => {
                if let Some(full) = self.full() { dst.copy_from_slice(&full[at..at + dst.len()]); }
                else { r.lines.fill(at, dst); }
            }
        }
    }

    pub(super) fn sample_row(self, y: usize, columns: &[u8], row: &mut [Color; SIDE]) {
        match self.record {
            Record::Solid(c) => row.fill(*c),
            Record::Ramp(r) => r.lines.sample_row(y, columns, row),
        }
    }

    pub(super) fn grid(self, xs: &[u8], ys: &[u8], stride: usize, dst: &mut [Color]) {
        match self.record {
            Record::Solid(c) => {
                for line in dst.chunks_mut(stride).take(ys.len()) { line[..xs.len()].fill(*c); }
            }
            Record::Ramp(r) => r.lines.copy_grid(xs, ys, stride, dst),
        }
    }

    pub(super) fn alpha(self, at: usize, dst: &mut [u16]) {
        match self.record {
            Record::Solid(c) => dst.fill(c[3]),
            Record::Ramp(r) => r.lines.alpha(at, dst),
        }
    }

    pub(in crate::tiles::rows) fn read(self, range: std::ops::Range<usize>) -> Cow<'a, [Color]> {
        if let Some(full) = self.full() { return Cow::Borrowed(&full[range]); }
        if range.len() <= SIDE && let Some(row) = self.views.get().and_then(|v| v.row.get()) {
            return Cow::Borrowed(&row[..range.len()]);
        }
        let mut out = vec![CLEAR; range.len()];
        self.copy(range.start, &mut out);
        Cow::Owned(out)
    }

    fn cache(self) -> &'a Views {
        // Only the small descriptor races. All readers then use the
        // winning OnceLock before allocating any large pixel buffer.
        self.views.get_or_init(|| Box::new(Views::default()))
    }

    pub(in crate::tiles::rows) fn span(self, at: usize, n: usize) -> &'a [Color] {
        assert!(at <= PIXELS && n <= PIXELS - at);
        if n == 0 { return &[]; }
        if let Some(full) = self.full() { return &full[at..at + n]; }
        if n <= SIDE && let Some(c) = self.solid() {
            return &self.cache().row.get_or_init(|| Box::new([*c; SIDE]))[..n];
        }
        &self.pixels()[at..at + n]
    }

    pub(in crate::tiles::rows) fn pixels(self) -> &'a [Color] {
        self.cache().full.get_or_init(|| {
            self.read(0..PIXELS).into_owned().into_boxed_slice().into()
        })
    }
}

#[cfg(test)]
mod tests;
