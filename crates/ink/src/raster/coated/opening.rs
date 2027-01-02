//! Exact recipe for a first display, a follow-up mark, or a bounded
//! fully deferred prefix. Never invert a projected display into pigment.
use super::*;
use crate::head::{OpeningHead, Rectangle};
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

// A hint only. A batch that missed the signal still reads the exact
// immutable image. Count live RGB openings and explicit mask leases.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

pub(in crate::raster) struct Opening {
    head: OpeningHead,
    dab: Dab,
    bounds: [u32; 4],
    clip: Option<Rectangle>,
    cap: u16,
    // Display only, never persisted as the source of a new raster page.
    previous: Option<Arc<Self>>,
}

impl Drop for Opening {
    fn drop(&mut self) {
        if !self.head.is_mask() { ACTIVE.fetch_sub(1, Ordering::Relaxed); }
    }
}

/// An immutable, single-dab projection. It never owns a layer, a writer,
/// another mask, or editable brush settings. Only stale display pages may
/// keep it after the last packet.
#[doc(hidden)]
pub struct MultiplyMask(Arc<Opening>);

impl Clone for MultiplyMask {
    fn clone(&self) -> Self { Self::hold(&self.0) }
}

impl Drop for MultiplyMask {
    fn drop(&mut self) { ACTIVE.fetch_sub(1, Ordering::Relaxed); }
}

// The reader owns entire 128x128 A16 tables, including edge pixels.
// Probe exactly the clipped footprint. The small directory can reuse
// heap slack even where another full mapping would fail. Never touch
// or retain the mapping.
// A sparse mask can overestimate the cost. Still verify and transfer only
// actual unchanged pages with a strong reader at the time of each write.
fn retained_room([x, y, r, bottom]: [u32; 4]) -> usize {
    let count = |a: u32, b: u32| u64::from(b.div_ceil(128).saturating_sub(a / 128));
    let pages = count(x, r).saturating_mul(count(y, bottom));
    let bytes = pages.saturating_mul(128 * 128 * size_of::<u16>() as u64);
    bytes.clamp(2 << 20, 48 << 20) as usize
}

#[test]
fn terminal_mask_probe_counts_whole_tables_with_clipped_and_shifted_bounds() {
    assert_eq!(retained_room([0, 0, 243, 211]), 2 << 20);
    assert_eq!(retained_room([0, 0, 2048, 2048]), 8 << 20);
    assert_eq!(retained_room([1, 1, 2049, 2049]), 17 * 17 * 32768);
    assert_eq!(retained_room([0, 0, u32::MAX, u32::MAX]), 48 << 20);
}

impl MultiplyMask {
    fn hold(source: &Arc<Opening>) -> Self {
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        Self(source.clone())
    }

    pub(in crate::raster) fn terminal(raster: &Raster, surface: &impl Surface, ink: Color, cap: u16) -> Option<Self> {
        use crate::raster::published::Stored;
        let pages = &raster.pages;
        let Some(Stored::Stamp { source, .. }) = &pages.iter().next()?.1.frozen else { return None; };
        // Even the very last stale tile must not pin a larger recipe than
        // the 128x128 A16 buffer it releases. The initial down probe
        // alone is insufficient: a worker may already have recovered.
        if source.mask_tint() != Some(ink) || source.cap != cap || source.previous.is_some()
            || source.bytes() > 128 * 128 * size_of::<u16>()
            || !surface.tight_multiply(retained_room(source.bounds))
        { return None; }
        if !pages.iter().all(|(&(x, y), page)| {
            matches!(&page.frozen, Some(Stored::Stamp { source: other, key: [i, j] })
                if Arc::ptr_eq(source, other) && u32::from(*i) == x && u32::from(*j) == y)
        }) { return None; }
        Some(Self::hold(source))
    }

    pub fn bytes(&self) -> usize { self.0.bytes() }
    pub fn rgb(&self) -> [u16; 3] {
        let [r, g, b, _] = self.0.dab.color;
        [r, g, b]
    }

    /// Top-left 32-pixel block. All sixteen keys must be representable.
    pub fn origin(&self, [x, y]: [u32; 2]) -> Option<[u16; 2]> {
        let block = |i: u32| u16::try_from(i.checked_mul(4)?).ok();
        Some([block(x)?, block(y)?])
    }

    /// Exact capped weights for a single scanline or part of one.
    /// Uncovered margins are zeros even when scratch was reused.
    pub fn project(&self, [left, top]: [u16; 2], at: usize, mut dst: &mut [u16]) {
        let mut x = at % 128;
        let y = at / 128;
        assert!(y < 128 && dst.len() <= 128 - x && left <= u16::MAX - 3 && top <= u16::MAX - 3);
        dst.fill(0);
        while !dst.is_empty() {
            let (part, rest) = dst.split_at_mut(dst.len().min(SIDE - x % SIDE));
            let key = [left + (x / SIDE) as u16, top + (y / SIDE) as u16];
            self.0.visit(key, (y % SIDE) * SIDE + x % SIDE, part.len(), |offset, src, _| {
                for (w, p) in part[offset..].iter_mut().zip(src) { *w = mul(p[3], self.0.cap); }
            });
            x += part.len();
            dst = rest;
        }
    }
}

impl Opening {
    pub(in crate::raster) fn active() -> bool { ACTIVE.load(Ordering::Relaxed) != 0 }

    // Probe a bounded address window only. The first pass includes the
    // initial deposit and a retained frame, the second only a potential
    // copy of the actual materialized RGBA16 and A16 planes.
    fn display_pressure(blocks: usize, copies: usize) -> bool {
        if blocks < 256 { return false; }
        let block = SIDE * SIDE * (size_of::<Color>() + size_of::<u16>());
        let bytes = blocks.saturating_mul(block).min(8 << 20) * copies;
        #[cfg(test)]
        if let Some(room) = super::FIRST_ROOM.get() { return room < bytes; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { memmap2::MmapMut::map_anon(bytes).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { let _ = bytes; false }
    }

    pub(in crate::raster) fn first_display(
        b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4], cap: u16,
    ) -> Option<Arc<Self>> {
        if !(1024.0..2048.).contains(&b.size) || !dab.radius.is_finite() || dab.radius <= 0. {
            return None;
        }
        let [x, y, r, end] = bounds;
        let blocks = |lo: u32, hi: u32| hi.div_ceil(SIDE as u32).saturating_sub(lo / SIDE as u32) as usize;
        if !Self::display_pressure(blocks(x, r).saturating_mul(blocks(y, end)), 2) {
            return None;
        }
        Self::record(b, head, dab, bounds, cap, None)
    }

    pub(super) fn keep_display(blocks: usize) -> bool {
        Self::display_pressure(blocks, 1)
    }

    // Keep the complete ordered packet for a retained reader. Only
    // severe address pressure can use it for newly covered writer blocks.
    pub(super) fn follow_display(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4],
                                 cap: u16, prior: Arc<Self>) -> Option<Arc<Self>> {
        if !(1024.0..2048.0).contains(&b.size) || dab.radius <= 0. || !dab.radius.is_finite()
            || prior.len() >= Self::LIMIT || !prior.represents_rgb(cap)
            || !prior.head.same_sheet(head.texture()?)
        {
            return None;
        }
        let mut next = Self::record(b, head, dab, bounds, cap, None)?;
        if next.bytes().checked_add(prior.bytes())? > 1 << 20 { return None; }
        Arc::get_mut(&mut next)?.previous = Some(prior);
        Some(next)
    }

    pub(super) fn capture(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4],
                          cap: u16, previous: Option<Arc<Self>>) -> Option<Arc<Self>>
    {
        if dab.radius < 512. { return None; }
        Self::record(b, head, dab, bounds, cap, previous)
    }

    fn record(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4],
              cap: u16, previous: Option<Arc<Self>>) -> Option<Arc<Self>>
    {
        if dab.break_before || b.dual.is_some() || b.sequence.is_some() {
            return None;
        }
        if previous.as_ref().is_some_and(|p| p.previous.is_some() || p.cap != cap) {
            return None;
        }
        let opening = Self {
            head: OpeningHead::capture(b, head)?, dab, bounds, clip: head.rectangle(), cap, previous,
        };
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(opening))
    }

    // Only the stationary RGB blocks with an exact recipe can carry that
    // prefix forward. Bound both the scan cost and the worst retained tip
    // and paper bytes when an old view outlives the contact.
    pub(super) const LIMIT: usize = 6;

    pub(super) fn len(&self) -> usize {
        1 + self.previous.as_ref().map_or(0, |prior| prior.len())
    }

    pub(super) fn follow(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4],
                         cap: u16, prior: Arc<Self>) -> Option<Arc<Self>> {
        if prior.len() >= Self::LIMIT || prior.cap != cap || prior.head.is_mask()
            || !prior.head.same_sheet(head.texture()?)
        {
            return None;
        }
        let mut next = Self::capture(b, head, dab, bounds, cap, None)?;
        if next.bytes().checked_add(prior.bytes())? > 1 << 20 { return None; }
        Arc::get_mut(&mut next)?.previous = Some(prior);
        Some(next)
    }

    // A constant, unpressurized ceiling has no per-pixel peak plane.
    // The visible layer already owns the exact multiplied weights. Keep
    // the independent, *unscaled* A16 union in the original stamp rather
    // than reverse an irreversible rounded product. A terminal display
    // must independently prove all its projected words before reuse.
    pub(super) fn multiply(b: &Brush, head: &Head<'_>, dab: Dab, bounds: [u32; 4], cap: u16)
        -> Option<Arc<Self>>
    {
        if dab.break_before || dab.radius < 512. || b.dual.is_some()
            || b.sequence.is_some() || b.dynamic_ceiling()
        {
            return None;
        }
        Some(Arc::new(Self {
            head: OpeningHead::mask(b, head)?, dab, bounds, clip: head.rectangle(), cap, previous: None,
        }))
    }

    pub(in crate::raster) fn represents_rgb(&self, cap: u16) -> bool {
        self.cap == cap && !self.head.is_mask()
    }

    pub(in crate::raster) fn mask_tint(&self) -> Option<Color> {
        self.head.is_mask().then_some(self.dab.color)
    }

    pub(in crate::raster) fn fill_mask(&self, key: [u16; 2], words: &mut [u16]) {
        debug_assert_eq!(words.len(), SIDE * SIDE);
        self.visit(key, 0, words.len(), |at, src, _| {
            for (a, p) in words[at..].iter_mut().zip(src) { *a = p[3]; }
        });
    }

    // Match the projected Multiply writer, not the unscaled union used to
    // seed the next dab. Include clipped margins and transparent holes.
    #[cfg(feature = "heap-trace")]
    pub(in crate::raster) fn trace_projected(
        &self, tile: [u32; 2], row: &mut dyn FnMut(&[u16; 128]),
    ) -> Option<usize> {
        if !self.head.is_mask() || self.previous.is_some() { return None; }
        const N: usize = 128 / SIDE;
        let [x, y] = tile;
        let left = u16::try_from(x.checked_mul(N as u32)?).ok()?;
        let top = u16::try_from(y.checked_mul(N as u32)?).ok()?;
        for i in 0..128 {
            let mut projected = [0; 128];
            for (j, dst) in projected.chunks_exact_mut(SIDE).enumerate() {
                let key = [left + j as u16, top + (i / SIDE) as u16];
                self.visit(key, (i % SIDE) * SIDE, SIDE, |at, src, _| {
                    for (w, p) in dst[at..].iter_mut().zip(src) { *w = mul(p[3], self.cap); }
                });
            }
            row(&projected);
        }
        Some(self.bytes())
    }

    // A Standard dab rounds coverage × flow to a word *before* it can
    // raise the ceiling. Fine material keeps sub-word density alive.
    // Late display, live register seeding and the full-block path must
    // agree at both zero and the first nonzero coverage word.
    #[inline]
    fn deposit_rgb<const N: usize>(&self, line: &mut Line<N>, run: Run<'_>, x: u32, n: usize) {
        if self.head.fine() {
            line.merge::<true, true, true>(&[run], x, n, true, false);
        } else {
            line.merge::<false, true, true>(&[run], x, n, true, false);
        }
    }

    /// Reconstruct a single, disjoint block directly in a clean
    /// register row. Keep its coverage and peak, never its dirty bits.
    /// Those describe only the new packet, including at transparent
    /// holes. A late external reader still has its own sample path.
    #[inline]
    pub(super) fn seed_row<const N: usize>(
        &self, sheet: Option<&crate::head::Paper<'_>>, x: u32, y: u32,
        range: std::ops::Range<usize>, line: &mut Line<N>,
    ) -> bool {
        if !sheet.is_some_and(|p| self.head.same_sheet(p)) { return false; }
        // Resolve the oldest raw register first. A display projection
        // must never feed the second deposit, even at sub-word opacity.
        if let Some(first) = &self.previous
            && !first.seed_row(sheet, x, y, range.clone(), line)
        {
            return false;
        }
        let [l, top, r, bottom] = self.bounds;
        if y < top || y >= bottom { return true; }
        let (a, b) = self.clip.as_ref().map_or((l, r), |v| v.clip(y, l, r));
        let left = a.max(x + range.start as u32);
        let right = b.min(x + range.end as u32);
        if left >= right { return true; }
        let head = self.head.bind();
        let row = head.image_row(y).expect("captured rectangular head");
        let run = Run { stamp: Stamp::Image(row), dab: &self.dab, left, right };
        if self.head.is_mask() {
            line.merge::<true, false, false>(&[run], x, range.end, false, true);
        } else {
            self.deposit_rgb(line, run, x, range.end);
        }
        line.touched[range].fill(false);
        #[cfg(test)]
        super::SEEDED.set(true);
        true
    }

    pub(in crate::raster) fn bytes(&self) -> usize {
        size_of::<Self>() + 2 * size_of::<usize>() + self.head.bytes()
            + self.previous.as_ref().map_or(0, |p| p.bytes())
    }

    pub(in crate::raster) fn compose(
        &self, key: [u16; 2], at: usize, dst: &mut [Color],
    ) {
        self.visit(key, at, dst.len(), |offset, paint, peaks| {
            for ((base, &p), &peak) in dst[offset..].iter_mut().zip(paint).zip(peaks) {
                *base = over_span(*base, p, mul(p[3], mul(self.cap, peak)));
            }
        });
    }

    // The caller proved the row is contiguous in document coordinates.
    // This path only accepts colored tips sharing one fixed paper. A
    // two-mark capture can have different paper and must then use visit_pair.
    pub(in crate::raster) fn compose_run(
        &self, key: [u16; 2], at: usize, dst: &mut [Color],
    ) -> bool {
        const WIDTH: usize = 4 * SIDE;
        let n = dst.len();
        assert!(at < SIDE * SIDE && n <= WIDTH - at % SIDE);
        if self.head.is_mask() { return false; }
        let head = self.head.bind();
        let sheet = head.texture().expect("captured paper");
        let x = u32::from(key[0]) * SIDE as u32 + (at % SIDE) as u32;
        let y = u32::from(key[1]) * SIDE as u32 + (at / SIDE) as u32;
        let mut line = Line::<WIDTH> {
            paint: [[0; 4]; WIDTH], peak: [0; WIDTH],
            touched: [false; WIDTH], sheet: [1.; WIDTH],
        };
        sheet.opening_row(x, y, &mut line.sheet[..n]);
        // seed_row validates the paper of every member before depositing.
        // Never touch the caller's pixels until validation has succeeded.
        if !self.seed_row(Some(sheet), x, y, 0..n, &mut line) { return false; }
        for ((base, &p), &peak) in dst.iter_mut().zip(&line.paint).zip(&line.peak) {
            *base = over_span(*base, p, mul(p[3], mul(self.cap, peak)));
        }
        true
    }

    /// Rebuild an expired two-dab preview from straight 16-bit pigment,
    /// including the earlier ceiling under holes and sub-word deposits.
    /// A live view still leases its original registers. Never composite
    /// the two projections over each other or read the mutable writer.
    fn visit_pair(
        &self, first: &Self, key: [u16; 2], mut at: usize, len: usize,
        mut apply: impl FnMut(usize, &[Color], &[u16]),
    ) {
        debug_assert!(first.previous.is_none());
        let mut written = 0;
        let [ox, oy] = key.map(|v| u32::from(v) * SIDE as u32);
        let head = self.head.bind();
        let sheet = head.texture().expect("fixed material");
        let [l, top, r, bottom] = self.bounds;
        while written < len {
            let count = (len - written).min(SIDE - at % SIDE);
            let x = ox + (at % SIDE) as u32;
            let y = oy + (at / SIDE) as u32;
            let mut line = Line {
                paint: [[0; 4]; SIDE], peak: [0; SIDE],
                touched: [false; SIDE], sheet: [1.; SIDE],
            };
            first.registers(key, at, &mut line.paint[..count], &mut line.peak[..count]);
            if top <= y && y < bottom {
                let (a, b) = self.clip.as_ref().map_or((l, r), |v| v.clip(y, l, r));
                let left = x.max(a);
                let right = (x + count as u32).min(b);
                if left < right {
                    sheet.opening_row(left, y, &mut line.sheet[(left - x) as usize..(right - x) as usize]);
                    let row = head.image_row(y).expect("captured rectangular head");
                    let run = Run { stamp: Stamp::Image(row), dab: &self.dab, left, right };
                    self.deposit_rgb(&mut line, run, x, count);
                }
            }
            apply(written, &line.paint[..count], &line.peak[..count]);
            at += count;
            written += count;
        }
    }

    /// Both output slices start at zero, including a full block's
    /// uncovered part. Preserve the independent pressure peak for a
    /// later overlapping dab even if the resulting ink is invisible.
    pub(in crate::raster) fn registers(
        &self, key: [u16; 2], at: usize, paint: &mut [Color], peaks: &mut [u16],
    ) {
        debug_assert_eq!(paint.len(), peaks.len());
        self.visit(key, at, paint.len(), |offset, src, ceiling| {
            let to = offset..offset + src.len();
            paint[to.clone()].copy_from_slice(src);
            peaks[to].copy_from_slice(ceiling);
        });
    }

    // Longer prefixes always share the same stationary paper. Resolve it
    // once per sampled pixel and apply each deposit to raw registers. This
    // bounded walk never composites a previous preview onto a newer one.
    fn visit_series(
        &self, key: [u16; 2], mut at: usize, len: usize,
        mut apply: impl FnMut(usize, &[Color], &[u16]),
    ) {
        let head = self.head.bind();
        let sheet = head.texture().expect("stationary material");
        let [ox, oy] = key.map(|v| u32::from(v) * SIDE as u32);
        let mut written = 0;
        while written < len {
            let n = (len - written).min(SIDE - at % SIDE);
            let x = ox + (at % SIDE) as u32;
            let y = oy + (at / SIDE) as u32;
            let mut line = Line {
                paint: [[0; 4]; SIDE], peak: [0; SIDE],
                touched: [false; SIDE], sheet: [1.; SIDE],
            };
            sheet.opening_row(x, y, &mut line.sheet[..n]);
            assert!(self.seed_row(Some(sheet), x, y, 0..n, &mut line));
            apply(written, &line.paint[..n], &line.peak[..n]);
            written += n;
            at += n;
        }
    }

    fn visit(
        &self, key: [u16; 2], mut at: usize, len: usize,
        mut apply: impl FnMut(usize, &[Color], &[u16]),
    ) {
        assert!(at <= SIDE * SIDE && len <= SIDE * SIDE - at);
        if let Some(first) = &self.previous {
            if first.previous.is_some()
                || (len > 1 && !self.head.is_mask()
                    && self.head.bind().texture().is_some_and(|p| first.head.same_sheet(p)))
            {
                return self.visit_series(key, at, len, apply);
            }
            return self.visit_pair(first, key, at, len, apply);
        }
        let [ox, oy] = key.map(|v| u32::from(v) * SIDE as u32);
        let [l, top, r, bottom] = self.bounds;
        let head = self.head.bind();
        let sheet = head.texture().expect("fixed material");
        let mut written = 0;
        while written < len {
            let count = (len - written).min(SIDE - at % SIDE);
            let x = ox + (at % SIDE) as u32;
            let y = oy + (at / SIDE) as u32;
            if top <= y && y < bottom {
                let (a, b) = self.clip.as_ref().map_or((l, r), |v| v.clip(y, l, r));
                let left = x.max(a);
                let right = (x + count as u32).min(b);
                if left < right {
                    let start = (left - x) as usize;
                    let n = (right - left) as usize;
                    let mut line = Line {
                        paint: [[0; 4]; SIDE], peak: [0; SIDE],
                        touched: [false; SIDE], sheet: [1.; SIDE],
                    };
                    sheet.opening_row(left, y, &mut line.sheet[..n]);
                    let row = head.image_row(y).expect("captured rectangular head");
                    let run = Run { stamp: Stamp::Image(row), dab: &self.dab, left, right };
                    if self.head.is_mask() {
                        line.merge::<true, false, false>(&[run], left, n, false, true);
                    } else {
                        self.deposit_rgb(&mut line, run, left, n);
                    }
                    apply(written + start, &line.paint[..n], &line.peak[..n]);
                }
            }
            at += count;
            written += count;
        }
    }
}
