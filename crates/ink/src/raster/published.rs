//! A visible prefix and the next dab share the same immutable straight
//! pigment and (when present) pressure ceiling. No projected color is
//! inverted, and a later dab never samples its own displayed projection.
use super::{Color, Page, Raster, SIDE, Surface, coated::Opening, mul, over_span};
use crate::StrokeMemory;
use super::{Mono, Pigment};
use std::mem::{size_of, size_of_val};
use std::sync::{Arc, Weak};

mod stamp;
mod headers;
mod material;
use material::Compact;
pub(super) use material::Material;
pub(super) use stamp::Stored;

#[cfg(any(test, feature = "heap-trace"))]
pub(super) mod trace;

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
                    #[cfg(any(test, feature = "heap-trace"))]
                    trace::copied_peak();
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

// Separate Arc payloads keep the RGB descriptor (including platforms
// without mapped pigment) and its weak opening exactly the same size.
struct Channels<T = Pigment> {
    colors: T,
    peaks: Option<Shared>,
    cap: u16,
}

const CHANNEL_BYTES: usize = size_of::<Channels>() + 2 * size_of::<usize>();

#[derive(Clone)]
pub(super) struct Frozen<T = Pigment>(Arc<Channels<T>>);

#[derive(Clone)]
enum DisplayBlock {
    Strong(Frozen),
    Mono(Frozen<Mono>),
    Compact(Compact),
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
            DisplayBlock::Mono(v) => v.bytes(),
            DisplayBlock::Compact(v) => v.bytes() + v.source_bytes(),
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
                DisplayBlock::Mono(v) => total += v.bytes(),
                DisplayBlock::Compact(v) => {
                    total += v.bytes();
                    let seen = table[..i].iter().flatten().any(|old|
                        matches!(&old.0, DisplayBlock::Compact(p) if p.same_source(v)));
                    if !seen { total += v.source_bytes(); }
                }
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
            DisplayBlock::Mono(v) => v.pixel(index, base),
            DisplayBlock::Compact(v) => {
                v.compose(index, std::slice::from_mut(&mut base));
                base
            }
            DisplayBlock::First { registers, opening, key } => {
                if let Some(v) = registers.upgrade() { return Frozen(v).pixel(index, base); }
                opening.compose(*key, index, std::slice::from_mut(&mut base));
                base
            }
        }
    }

    /// Consume the longest consecutive part of a tile scanline with a
    /// single expired recipe. Live registers, gaps and unrelated blocks
    /// keep the original path. No row cache survives this call.
    #[doc(hidden)]
    #[inline]
    pub fn compose_run(&self, at: usize, next: &[Option<Self>], line: &mut [Color]) -> usize {
        let count = (SIDE - at % SIDE).min(line.len());
        if count < line.len()
            && let DisplayBlock::First { registers, opening, key: [x, y] } = &self.0
            && registers.strong_count() == 0
        {
            let mut len = count;
            for (i, slot) in next.iter().take(3).enumerate() {
                let Some(Self(DisplayBlock::First { registers, opening: source, key })) = slot else { break; };
                if key[1] != *y || usize::from(key[0]) != usize::from(*x) + i + 1
                    || !Arc::ptr_eq(source, opening) || registers.strong_count() != 0
                {
                    break;
                }
                len = line.len().min(len + SIDE);
                if len == line.len() { break; }
            }
            if len > count && opening.compose_run([*x, *y], at, &mut line[..len]) {
                return len;
            }
        }
        self.compose(at, &mut line[..count]);
        count
    }

    /// The reader either acquires an immutable first mark or evaluates
    /// that same mark. It never borrows the worker's mutable continuation.
    #[inline]
    pub fn compose(&self, at: usize, line: &mut [Color]) {
        match &self.0 {
            DisplayBlock::Strong(v) => v.compose(at, line),
            DisplayBlock::Mono(v) => v.compose(at, line),
            DisplayBlock::Compact(v) => v.compose(at, line),
            DisplayBlock::First { registers, opening, key } => {
                if let Some(v) = registers.upgrade() { Frozen(v).compose(at, line); }
                else { opening.compose(*key, at, line); }
            }
        }
    }
}

impl<T> Frozen<T> {
    fn retained_bytes(&self, payload: usize) -> usize {
        size_of::<Channels<T>>() + 2 * size_of::<usize>() + payload
            + self.0.peaks.as_ref().map_or(0, |v| size_of_val(&v[..]) + SHARED_BYTES)
    }

    // Move an exclusive plane back to the writer, even if a weak RGB
    // opening remains. On refusal return the very same retained registers.
    fn detach(self, copy: impl FnOnce(&T) -> Option<T>) -> Result<Channels<T>, Self> {
        match Arc::try_unwrap(self.0) {
            Ok(channels) => Ok(channels),
            Err(old) => {
                let Some(colors) = copy(&old.colors) else { return Err(Self(old)); };
                Ok(Channels { colors, peaks: old.peaks.clone(), cap: old.cap })
            }
        }
    }
}

impl Frozen<Mono> {
    pub(super) fn bytes(&self) -> usize {
        self.retained_bytes(size_of_val(&self.0.colors.alpha[..]))
    }

    #[inline]
    fn pixel(&self, index: usize, base: Color) -> Color {
        let mono = &self.0.colors;
        let cap = self.0.cap;
        let ceiling = self.0.peaks.as_ref().map_or(cap, |p| mul(cap, p[index]));
        over_span(base, mono.tint, mul(mono.alpha[index], ceiling))
    }

    fn compose(&self, at: usize, line: &mut [Color]) {
        let mono = &self.0.colors;
        let cap = self.0.cap;
        let end = at + line.len();
        let alpha = &mono.alpha[at..end];
        let project = crate::color::fixed_over(mono.tint);
        if let Some(peaks) = &self.0.peaks {
            for ((base, &a), &peak) in line.iter_mut().zip(alpha).zip(&peaks[at..end]) {
                *base = project.apply(*base, mul(a, mul(cap, peak)));
            }
        } else {
            for (base, &a) in line.iter_mut().zip(alpha) {
                *base = project.apply(*base, mul(a, cap));
            }
        }
    }
}

impl Frozen<Pigment> {
    pub(super) fn bytes(&self) -> usize {
        self.retained_bytes(size_of_val(&self.0.colors[..]))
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
    pub(super) fn read_mono(&self) -> Option<&super::Mono> {
        match &self.frozen {
            Some(Stored::Mono(block)) => Some(&block.0.colors),
            Some(Stored::Compact(block)) => Some(block.mono()),
            _ => self.mono.as_ref(),
        }
    }

    #[inline]
    pub(super) fn channels(&self) -> (&[Color], Option<&[u16]>) {
        match &self.frozen {
            Some(Stored::Pixels(block)) => (&block.0.colors, block.0.peaks.as_ref().map(|v| &v[..])),
            Some(Stored::Mono(block)) => (&[], block.0.peaks.as_ref().map(|v| &v[..])),
            _ => (&self.pigment, self.peaks.as_deref()),
        }
    }

    // A retained frame needs independent pigment. Its ceiling remains
    // shared until an actual word changes. A refusal is sticky.
    #[cold]
    pub(super) fn thaw(&mut self, mem: &StrokeMemory) -> Option<()> {
        if mem.refused() { return None; }
        let saved = self.frozen.as_ref().expect("published block");
        if matches!(saved, Stored::Stamp { .. } | Stored::Compact(_)) {
            let page = saved.expand(mem)?;
            *self = page;
            return Some(());
        }
        let peaks = match self.frozen.take()? {
            Stored::Pixels(block) => {
                let channels = block.detach(|old| {
                    #[cfg(test)]
                    if !tests::allow_copy(size_of_val(&old[..])) {
                        mem.refuse();
                        return None;
                    }
                    Pigment::duplicate(mem, old)
                }).map_err(|old| self.frozen = Some(Stored::Pixels(old))).ok()?;
                self.pigment = channels.colors;
                channels.peaks
            }
            Stored::Mono(block) => {
                #[cfg(any(test, feature = "heap-trace"))]
                trace::thaw(&block);
                let channels = block.detach(|old| {
                    let alpha = duplicate(mem, &old.alpha)?;
                    #[cfg(any(test, feature = "heap-trace"))]
                    trace::copied_alpha();
                    Some(Mono { tint: old.tint, alpha })
                }).map_err(|old| self.frozen = Some(Stored::Mono(old))).ok()?;
                self.mono = Some(channels.colors);
                channels.peaks
            }
            Stored::Stamp { .. } | Stored::Compact(_) => unreachable!(),
        };
        self.peaks = peaks.map(Peaks::Shared);
        Some(())
    }

    fn freeze(&mut self, mem: &StrokeMemory, cap: u16) -> Option<&Stored> {
        if mem.refused() { return None; }
        if self.frozen.is_none() {
            if !self.data.is_empty() { return None; }
            self.frozen = Some(if let Some(mono) = &self.mono {
                if mono.alpha.len() != SIDE * SIDE || !self.pigment.is_empty() {
                    return None;
                }
                #[cfg(any(test, feature = "heap-trace"))]
                trace::freeze(true, self.peaks.as_ref());
                Stored::Mono(Frozen(Arc::new(Channels {
                    colors: self.mono.take()?,
                    peaks: self.peaks.take().map(Peaks::publish),
                    cap,
                })))
            } else {
                if self.pigment.len() != SIDE * SIDE { return None; }
                #[cfg(any(test, feature = "heap-trace"))]
                trace::freeze(false, self.peaks.as_ref());
                Stored::Pixels(Frozen(Arc::new(Channels {
                    colors: std::mem::take(&mut self.pigment),
                    peaks: self.peaks.take().map(Peaks::publish),
                    cap,
                })))
            });
        }
        let stored = self.frozen.as_ref()?;
        debug_assert!(match stored {
            Stored::Pixels(v) => v.0.cap == cap,
            Stored::Mono(v) => v.0.cap == cap,
            Stored::Compact(v) => v.cap() == cap,
            Stored::Stamp { .. } => true,
        });
        Some(stored)
    }
}

impl Raster {
    // Aggregate only. No image data, coordinates or allocator addresses.
    #[cfg(feature = "heap-trace")]
    pub(crate) fn live_blocks(&self) -> [usize; 5] {
        let mut total = [self.pages.len(), self.pages.capacity(), 0, 0, 0];
        for p in self.pages.values() {
            total[2] += p.bytes();
            total[3] += usize::from(match &p.frozen {
                Some(Stored::Pixels(f)) => Arc::strong_count(&f.0) > 1,
                Some(Stored::Mono(f)) => Arc::strong_count(&f.0) > 1,
                Some(Stored::Compact(f)) => f.held(),
                _ => false,
            });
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
        let packed = self.pages.values().filter(|p| matches!(&p.frozen, Some(Stored::Compact(_)))).count();
        if packed != 0 {
            let [dense, stored] = Compact::comparison().map(|n| packed * n);
            eprintln!("lean_step mono_static blocks={packed} dense_bytes={dense} stored_bytes={stored}");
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
        self.publish_with(surface, tx, ty, cap, opening, |_| {})
    }

    fn publish_with(&mut self, surface: &mut impl Surface, tx: u32, ty: u32, cap: u16,
                    opening: Option<&Arc<Opening>>, mut before_freeze: impl FnMut(usize)) -> bool {
        if self.memory.refused() { return false; }
        let mut blocks = [const { None }; 16];
        for (i, slot) in blocks.iter_mut().enumerate() {
            let key = (tx * GRID + i as u32 % GRID, ty * GRID + i as u32 / GRID);
            if let Some(page) = self.pages.get_mut(&key) {
                before_freeze(i);
                let Some(block) = page.freeze(&self.memory, cap) else { return false; };
                *slot = match block {
                    Stored::Pixels(v) => Some(CoatBlock::display(v.clone(), key, opening)),
                    // OpeningHead only captures a colored bitmap. Keep an
                    // exact strong A16 plane rather than inventing a recipe.
                    Stored::Mono(v) => Some(CoatBlock(DisplayBlock::Mono(v.clone()))),
                    Stored::Compact(v) => Some(CoatBlock(DisplayBlock::Compact(v.clone()))),
                    // Unscaled Multiply masks belong only to the
                    // writer. They must never be projected as normal ink.
                    Stored::Stamp { source, .. } if source.mask_tint().is_some() => return false,
                    Stored::Stamp { .. } => block.display(),
                };
            }
        }
        surface.publish_coat([tx, ty], blocks)
    }
}
