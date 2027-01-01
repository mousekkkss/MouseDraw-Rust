//! A visible prefix and the next dab share the same immutable straight
//! pigment and (when present) pressure ceiling. No projected color is
//! inverted, and a later dab never samples its own displayed projection.
use super::{Color, Page, Raster, SIDE, Surface, coated::Opening, mul, over_span};
use crate::StrokeMemory;
use super::Pigment;
use std::mem::{size_of, size_of_val};
use std::sync::{Arc, Weak};

mod stamp;
pub(super) use stamp::Stored;

#[cfg(test)]
mod tests;

const _: () = assert!(SIDE == 32);
const GRID: u32 = 4;
pub(super) const EDGE: u32 = GRID * SIDE as u32;

// Keep only the pressure plane alive across frames. Pointing back to a
// Channels would pin the old pigment as long as the ceiling stayed fixed.
// Boxed arrays keep both Page's optional plane and the Arc payload small.
type Words = Box<[u16; SIDE * SIDE]>;
type Shared = Arc<Words>;
const SHARED_BYTES: usize = size_of::<Words>() + 2 * size_of::<usize>();

#[derive(Clone)]
pub(super) enum Peaks {
    Owned(Words),
    Shared(Shared),
}

impl std::ops::Deref for Peaks {
    type Target = [u16];
    #[inline]
    fn deref(&self) -> &[u16] {
        match self {
            Self::Owned(v) => &v[..],
            Self::Shared(v) => &v[..],
        }
    }
}

#[cfg_attr(feature = "heap-trace", track_caller)]
fn duplicate<T: Copy>(mem: &StrokeMemory, src: &[T]) -> Option<Box<[T]>> {
    #[cfg(test)]
    if !mem.refused() && !tests::allow_copy(size_of_val(src)) {
        mem.refuse();
        return None;
    }
    mem.copy_words(src)
}

impl Peaks {
    fn publish(self) -> Shared {
        match self {
            Self::Owned(words) => Arc::new(words),
            Self::Shared(words) => words,
        }
    }

    // Charge the full plane to every snapshot independently of its current
    // reference count. Dropping a reader never changes another owner's bill.
    pub(super) fn bytes(&self) -> usize {
        size_of_val(&self[..]) + if matches!(self, Self::Shared(_)) { SHARED_BYTES } else { 0 }
    }

    #[inline]
    pub(super) fn update(&mut self, mem: &StrokeMemory, at: usize, src: &[u16]) -> Option<()> {
        let dst = at..at + src.len();
        match self {
            Self::Owned(v) => v[dst].copy_from_slice(src),
            Self::Shared(v) => {
                // A changed color or contact pressure need not raise the
                // accumulated ceiling. Compare exact A16 words before COW.
                if &v[dst.clone()] == src { return Some(()); }
                if let Some(words) = Arc::get_mut(v) {
                    words[dst].copy_from_slice(src);
                } else {
                    let mut words: Words = duplicate(mem, &v[..])?.try_into().ok()?;
                    words[dst].copy_from_slice(src);
                    *self = Self::Owned(words);
                }
            }
        }
        Some(())
    }

    // An individual dab may follow a published batch. Keep the ordinary
    // unshared path a simple max, and use the same COW check on fallback.
    #[inline]
    pub(super) fn raise(&mut self, mem: &StrokeMemory, index: usize, value: u16) -> Option<(u16, bool)> {
        let old = match self {
            Self::Owned(v) => {
                let old = v[index];
                v[index] = old.max(value);
                old
            }
            Self::Shared(v) => {
                let old = v[index];
                if value > old { self.update(mem, index, &[value])?; }
                old
            }
        };
        Some((old.max(value), value > old))
    }
}

struct Channels {
    colors: Pigment,
    peaks: Option<Shared>,
    cap: u16,
}

const CHANNEL_BYTES: usize = size_of::<Channels>() + 2 * size_of::<usize>();

#[derive(Clone)]
pub(super) struct Frozen(Arc<Channels>);

#[derive(Clone)]
enum DisplayBlock {
    Strong(Frozen),
    First {
        key: [u16; 2],
        registers: Weak<Channels>,
        opening: Arc<Opening>,
    },
}

/// One immutable 32 by 32 tile of exact pigment for a live display.
#[derive(Clone)]
pub struct CoatBlock(DisplayBlock);

impl std::fmt::Debug for CoatBlock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoatBlock").field("bytes", &self.bytes()).finish_non_exhaustive()
    }
}

impl CoatBlock {
    #[doc(hidden)]
    pub fn new(colors: Box<[Color]>, peaks: Option<Box<[u16]>>, cap: u16) -> Option<Self> {
        if colors.len() != SIDE * SIDE || peaks.as_ref().is_some_and(|p| p.len() != SIDE * SIDE) {
            return None;
        }
        let peaks = match peaks {
            Some(v) => Some(Arc::new(v.try_into().ok()?)),
            None => None,
        };
        Some(Self(DisplayBlock::Strong(Frozen(Arc::new(Channels { colors: colors.into(), peaks, cap })))))
    }

    fn display(block: Frozen, key: (u32, u32), first: Option<&Arc<Opening>>) -> Self {
        if let Some(opening) = first
            && let (Ok(x), Ok(y)) = (u16::try_from(key.0), u16::try_from(key.1))
        {
            return Self(DisplayBlock::First {
                key: [x, y], registers: Arc::downgrade(&block.0), opening: opening.clone(),
            });
        }
        Self(DisplayBlock::Strong(block))
    }

    /// Adopt the exact existing immutable registers at the end of a tap.
    /// Calling this on a retired or already owned block is a no-op.
    /// No pigment buffer is allocated. A separate stale clone still has
    /// its original recipe and does not depend on this block's lifetime.
    pub fn hold_opening(&mut self) {
        if let Some(block) = self.lease_opening() { *self = block; }
    }

    /// Advisory fast path for a display batch with no live recipes.
    #[doc(hidden)]
    #[inline]
    pub fn any_opening() -> bool { Opening::active() }

    /// Keep just the immutable register set alive for a short read.
    /// The lease cannot hold another recipe, document or page lock.
    #[doc(hidden)]
    #[inline]
    pub fn lease_opening(&self) -> Option<Self> {
        let DisplayBlock::First { registers, .. } = &self.0 else { return None; };
        Some(Self(DisplayBlock::Strong(Frozen(registers.upgrade()?))))
    }

    /// A false result can race the writer. It never authorizes a
    /// partial read or skipping valid pixels, only a comparison.
    #[doc(hidden)]
    #[inline]
    pub fn expired_opening(&self) -> bool {
        matches!(&self.0, DisplayBlock::First { registers, .. } if registers.strong_count() == 0)
    }

    pub fn bytes(&self) -> usize {
        match &self.0 {
            DisplayBlock::Strong(v) => v.bytes(),
            DisplayBlock::First { opening, .. } => {
                // The weak control block survives a successful try_unwrap.
                // The actual pigment belongs to the worker, never this view.
                CHANNEL_BYTES + opening.bytes()
            }
        }
    }

    /// An independent display tile may outlive every neighbouring tile.
    /// Charge an opening recipe once within this table, even on a partial
    /// tile. Never divide by the transient number of active readers.
    pub fn table_bytes(table: &[Option<Self>; 16]) -> usize {
        let mut total = 0;
        for (i, block) in table.iter().enumerate() {
            let Some(block) = block else { continue; };
            match &block.0 {
                DisplayBlock::Strong(v) => total += v.bytes(),
                DisplayBlock::First { opening, .. } => {
                    total += CHANNEL_BYTES;
                    let seen = table[..i].iter().flatten().any(|old|
                        matches!(&old.0, DisplayBlock::First { opening: v, .. } if Arc::ptr_eq(v, opening)));
                    if !seen { total += opening.bytes(); }
                }
            }
        }
        total
    }

    #[inline]
    pub fn pixel(&self, index: usize, mut base: Color) -> Color {
        match &self.0 {
            DisplayBlock::Strong(v) => v.pixel(index, base),
            DisplayBlock::First { registers, opening, key } => {
                if let Some(v) = registers.upgrade() { return Frozen(v).pixel(index, base); }
                opening.compose(*key, index, std::slice::from_mut(&mut base));
                base
            }
        }
    }

    /// The reader either acquires an immutable first mark or evaluates
    /// that same mark. It never borrows the worker's mutable continuation.
    #[inline]
    pub fn compose(&self, at: usize, line: &mut [Color]) {
        match &self.0 {
            DisplayBlock::Strong(v) => v.compose(at, line),
            DisplayBlock::First { registers, opening, key } => {
                if let Some(v) = registers.upgrade() { Frozen(v).compose(at, line); }
                else { opening.compose(*key, at, line); }
            }
        }
    }
}

impl Frozen {
    pub(super) fn bytes(&self) -> usize {
        CHANNEL_BYTES + size_of_val(&self.0.colors[..])
            + self.0.peaks.as_ref().map_or(0, |v| size_of_val(&v[..]) + SHARED_BYTES)
    }

    #[inline]
    fn pixel(&self, index: usize, base: Color) -> Color {
        let color = self.0.colors[index];
        let cap = self.0.cap;
        let ceiling = self.0.peaks.as_ref().map_or(cap, |p| mul(cap, p[index]));
        over_span(base, color, mul(color[3], ceiling))
    }

    /// Project on the caller's original row. The order of the two A16
    /// multiplications is significant near rounding boundaries.
    fn compose(&self, at: usize, line: &mut [Color]) {
        let cap = self.0.cap;
        let end = at + line.len();
        let colors = &self.0.colors[at..end];
        if let Some(peaks) = &self.0.peaks {
            for ((base, &color), &peak) in line.iter_mut().zip(colors).zip(&peaks[at..end]) {
                *base = over_span(*base, color, mul(color[3], mul(cap, peak)));
            }
        } else {
            for (base, &color) in line.iter_mut().zip(colors) {
                *base = over_span(*base, color, mul(color[3], cap));
            }
        }
    }
}

impl Page {
    #[inline]
    pub(super) fn channels(&self) -> (&[Color], Option<&[u16]>) {
        if let Some(Stored::Pixels(block)) = &self.frozen {
            (&block.0.colors, block.0.peaks.as_ref().map(|v| &v[..]))
        } else {
            (&self.pigment, self.peaks.as_deref())
        }
    }

    // A retained frame needs independent pigment. Its ceiling remains
    // shared until an actual word changes. A refusal is sticky.
    #[cold]
    pub(super) fn thaw(&mut self, mem: &StrokeMemory) -> Option<()> {
        if mem.refused() { return None; }
        let saved = self.frozen.as_ref().expect("published block");
        if matches!(saved, Stored::Stamp { .. }) {
            let page = saved.expand(mem)?;
            *self = page;
            return Some(());
        }
        let Some(Stored::Pixels(frozen)) = self.frozen.take() else { unreachable!() };
        match Arc::try_unwrap(frozen.0) {
            Ok(channels) => {
                self.pigment = channels.colors;
                self.peaks = channels.peaks.map(Peaks::Shared);
            }
            Err(old) => {
                #[cfg(test)]
                if !tests::allow_copy(size_of_val(&old.colors[..])) {
                    mem.refuse();
                    self.frozen = Some(Stored::Pixels(Frozen(old)));
                    return None;
                }
                let Some(colors) = Pigment::duplicate(mem, &old.colors) else {
                    self.frozen = Some(Stored::Pixels(Frozen(old)));
                    return None;
                };
                self.pigment = colors;
                self.peaks = old.peaks.clone().map(Peaks::Shared);
            }
        }
        Some(())
    }

    fn freeze(&mut self, mem: &StrokeMemory, cap: u16) -> Option<Frozen> {
        if mem.refused() { return None; }
        if let Some(Stored::Pixels(v)) = &self.frozen {
            debug_assert_eq!(v.0.cap, cap);
            return Some(v.clone());
        }
        if !self.data.is_empty() || !self.expand_pigment(mem) { return None; }
        if self.pigment.len() != SIDE * SIDE { return None; }
        let block = Frozen(Arc::new(Channels {
            colors: std::mem::take(&mut self.pigment),
            peaks: self.peaks.take().map(Peaks::publish),
            cap,
        }));
        self.frozen = Some(Stored::Pixels(block.clone()));
        Some(block)
    }
}

impl Raster {
    // Aggregate only. No image data, coordinates or allocator addresses.
    #[cfg(feature = "heap-trace")]
    pub(crate) fn live_blocks(&self) -> [usize; 5] {
        let mut total = [self.pages.len(), self.pages.capacity(), 0, 0, 0];
        for p in self.pages.values() {
            total[2] += p.bytes();
            if let Some(Stored::Pixels(f)) = &p.frozen {
                total[3] += usize::from(Arc::strong_count(&f.0) > 1);
            }
            #[cfg(any(target_os = "linux", target_os = "android"))]
            {
                let pigment = match &p.frozen {
                    Some(Stored::Pixels(f)) => &f.0.colors,
                    _ => &p.pigment,
                };
                total[4] += usize::from(matches!(pigment, Pigment::Direct(_)));
            }
        }
        let derived = self.pages.values().filter(|p| matches!(&p.frozen, Some(Stored::Stamp { .. }))).count();
        if derived != 0 {
            eprintln!("lean_step exact_motion blocks={derived}");
        }
        total
    }

    pub(crate) fn finish_opening(&self, surface: &mut impl Surface) {
        if self.opening_live.is_some() && !self.memory.refused() { surface.finish_opening(); }
    }

    // A tile must always be complete, even if a prior read promoted it
    // to ordinary pixels or its last edit was a one-dab fallback.
    pub(super) fn publish(&mut self, surface: &mut impl Surface, tx: u32, ty: u32, cap: u16,
                          opening: Option<&Arc<Opening>>) -> bool {
        if self.memory.refused() { return false; }
        let mut blocks = [const { None }; 16];
        for (i, slot) in blocks.iter_mut().enumerate() {
            let key = (tx * GRID + i as u32 % GRID, ty * GRID + i as u32 / GRID);
            if let Some(page) = self.pages.get_mut(&key) {
                if let Some(display) = page.frozen.as_ref().and_then(Stored::display) {
                    *slot = Some(display);
                    continue;
                }
                let Some(block) = page.freeze(&self.memory, cap) else { return false; };
                *slot = Some(CoatBlock::display(block, key, opening));
            }
        }
        surface.publish_coat([tx, ty], blocks)
    }
}
