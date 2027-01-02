//! Exact compact ceilings for a dry mono bitmap on one fixed sheet.
//! A pixel can be clear, or have the ceiling at that absolute paper
//! coordinate. The independent A16 pigment union always stays verbatim.
//! Only contacts under address pressure try this representation.
use super::*;
use crate::{
    Brush, Dab, color::unit, head::{FixedSheet, Paper}, raster::{Key, Pages},
};

const COUNT: usize = SIDE * SIDE;
#[cfg(test)]
thread_local! {
    static REUSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
const HEADER: usize = size_of::<Registers>() + 2 * size_of::<usize>();
#[cfg(any(feature = "heap-trace", test))]
const DENSE: usize = 2 * COUNT * size_of::<u16>() + size_of::<Channels<Mono>>()
    + 2 * size_of::<usize>() + SHARED_BYTES;

#[derive(Clone)]
pub(in crate::raster) struct Material {
    sheet: FixedSheet,
    ceiling: f32,
}

struct Registers {
    material: Material,
    key: Key,
    mono: Mono,
    cap: u16,
    // Fine contact can raise a ceiling even with zero stored alpha.
    occupied: [u32; SIDE],
}

#[derive(Clone)]
pub(in crate::raster) struct Compact(Arc<Registers>);

impl Material {
    pub(in crate::raster) fn capture(
        surface: &impl Surface, brush: &Brush, paper: &Paper<'_>, group: &[Dab],
    ) -> Option<Self> {
        #[cfg(all(feature = "heap-trace", not(test)))]
        {
            // A synthetic worker can compare both policies with the same
            // executable. Never consult the environment on a span or page.
            static DENSE_ONLY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if *DENSE_ONLY.get_or_init(||
                std::env::var_os("MD_TEST_MONO_DENSE").is_some_and(|v| v == "1"))
            { return None; }
        }
        let ceiling = group.first()?.ceiling;
        if !(1024.0..2048.0).contains(&brush.size) || brush.tip.is_none()
            || brush.flat_flow() || !(0.0..=1.0).contains(&ceiling)
            || !group.iter().all(|d| d.ceiling == ceiling)
            || !surface.tight_multiply(12 << 20)
        {
            return None;
        }
        Some(Self { sheet: FixedSheet::capture(brush, paper)?, ceiling })
    }

    #[cfg(test)]
    pub(in crate::raster) fn take_reused() -> usize { REUSED.replace(0) }

    #[inline]
    fn origin(key: Key, at: usize) -> [u32; 2] {
        [key.0 * SIDE as u32 + (at % SIDE) as u32, key.1 * SIDE as u32 + (at / SIDE) as u32]
    }

    fn factors(&self, key: Key, at: usize, factors: &mut [f32]) {
        debug_assert!(at % SIDE + factors.len() <= SIDE);
        let [x, y] = Self::origin(key, at);
        self.sheet.bind().opening_row(x, y, factors);
    }

    // The writer already projected the row at these absolute centres.
    // Reuse only that exact immutable source, transfer and subspan. A
    // stale frame, shifted row or unavailable plane uses the late reader.
    fn bits(&self, key: Key, at: usize, peaks: &[u16],
            projected: Option<(&Paper<'_>, [u32; 2], &[f32])>) -> Option<u32> {
        let mut row = [0.; SIDE];
        let factors = match projected {
            Some((sheet, pos, values)) if values.len() == peaks.len()
                && pos == Self::origin(key, at) && self.sheet.matches(sheet) => {
                    #[cfg(test)]
                    REUSED.set(REUSED.get() + values.len());
                    values
                }
            _ => {
                self.factors(key, at, &mut row[..peaks.len()]);
                &row[..peaks.len()]
            }
        };
        let mut bits = 0;
        for (i, &word) in peaks.iter().enumerate() {
            if word == 0 { continue; }
            if word != unit(self.ceiling * factors[i]) { return None; }
            bits |= 1 << (at % SIDE + i);
        }
        Some(bits)
    }

    /// False hands the complete, unmodified span to Page::prepare. Never
    /// replace an earlier dense page, or combine recipes within a block.
    pub(in crate::raster) fn write(
        &self, pages: &mut Pages, key: Key, mem: &StrokeMemory, tint: Color, cap: u16,
        at: usize, paint: &[Color], peaks: &[u16], projected: Option<(&Paper<'_>, [u32; 2], &[f32])>,
    ) -> bool {
        debug_assert_eq!(paint.len(), peaks.len());
        debug_assert!(at < COUNT && !paint.is_empty() && at % SIDE + paint.len() <= SIDE);
        if mem.refused() { return true; }
        if paint.iter().any(|c| c[3] != 0 && c[..3] != tint[..3]) { return false; }
        let Some(bits) = self.bits(key, at, peaks, projected) else { return false; };
        let Some(page) = Page::slot(pages, key, mem, || {
            let mono = Mono { tint, alpha: mem.words(0, COUNT)? };
            let v = Compact::new(mem, Registers {
                key, material: self.clone(), mono, cap, occupied: [0; SIDE],
            })?;
            Some(Page {
                data: Box::default(), frozen: Some(Stored::Compact(v)),
                pigment: Pigment::default(), peaks: None, mono: None,
            })
        }) else { return mem.refused(); };
        let Some(Stored::Compact(dst)) = &mut page.frozen else { return false; };
        let old = &dst.0;
        if old.cap != cap || old.mono.tint != tint || old.key != key
            || old.material.ceiling != self.ceiling
            || !old.material.sheet.matches(&self.sheet.bind())
        {
            return false;
        }
        let Some(next) = dst.writable(mem) else { return mem.refused(); };
        let select = (u32::MAX >> (SIDE - paint.len())) << (at % SIDE);
        let row = &mut next.occupied[at / SIDE];
        *row = (*row & !select) | bits;
        for (dst, pixel) in next.mono.alpha[at..at + paint.len()].iter_mut().zip(paint) {
            *dst = pixel[3];
        }
        true
    }
}

impl Compact {
    fn new(mem: &StrokeMemory, block: Registers) -> Option<Self> {
        // This page already has a frozen header when the band is handed
        // off. Apply the ordinary guarded-publish probe before creating it.
        if !headers::slot(HEADER, &mut Vec::new()) {
            mem.refuse();
            return None;
        }
        Some(Self(Arc::new(block)))
    }

    fn writable(&mut self, mem: &StrokeMemory) -> Option<&mut Registers> {
        if Arc::get_mut(&mut self.0).is_none() {
            let old = &self.0;
            let alpha = duplicate(mem, &old.mono.alpha)?;
            // Both allocations must succeed before releasing the old frame.
            let next = Self::new(mem, Registers {
                material: old.material.clone(), key: old.key,
                mono: Mono { tint: old.mono.tint, alpha }, cap: old.cap,
                occupied: old.occupied,
            })?;
            *self = next;
            #[cfg(any(test, feature = "heap-trace"))]
            trace::copied_alpha();
        }
        Arc::get_mut(&mut self.0)
    }

    pub(super) fn mono(&self) -> &Mono { &self.0.mono }
    pub(super) fn cap(&self) -> u16 { self.0.cap }
    pub(super) fn bytes(&self) -> usize { HEADER + COUNT * size_of::<u16>() }
    pub(super) fn source_bytes(&self) -> usize { self.0.material.sheet.bytes() }
    pub(super) fn same_source(&self, other: &Self) -> bool {
        self.0.material.sheet.same_data(&other.0.material.sheet)
    }

    #[cfg(feature = "heap-trace")]
    pub(super) fn held(&self) -> bool { Arc::strong_count(&self.0) > 1 }

    #[cfg(any(feature = "heap-trace", test))]
    pub(super) fn comparison() -> [usize; 2] {
        [DENSE, HEADER + COUNT * size_of::<u16>()]
    }

    // Reuse factors only for the identical native view and transform.
    // Never read the next packet's random state, image, or brush settings
    // to resolve an older ceiling. A span does not cross a block row.
    pub(in crate::raster) fn peaks(
        &self, at: usize, out: &mut [u16], projected: Option<(&Paper<'_>, &[f32])>,
    ) {
        let old = &self.0;
        let flags = old.occupied[at / SIDE] >> (at % SIDE);
        if flags == 0 {
            out.fill(0);
            return;
        }
        let mut row = [0.; SIDE];
        let factors = match projected {
            Some((p, factors)) if old.material.sheet.matches(p) => factors,
            _ => {
                old.material.factors(old.key, at, &mut row[..out.len()]);
                &row[..out.len()]
            }
        };
        for (i, v) in out.iter_mut().enumerate() {
            *v = if flags & (1 << i) == 0 { 0 } else { unit(old.material.ceiling * factors[i]) };
        }
    }

    pub(super) fn expand(&self, mem: &StrokeMemory) -> Option<Page> {
        let src = self.mono();
        let alpha = duplicate(mem, &src.alpha)?;
        let mut peaks: Words = mem.words(0, COUNT)?.try_into().ok()?;
        for (i, words) in peaks.chunks_exact_mut(SIDE).enumerate() {
            self.peaks(i * SIDE, words, None);
        }
        #[cfg(any(test, feature = "heap-trace"))]
        trace::copied_alpha();
        Some(Page {
            data: Box::default(), frozen: None, pigment: Pigment::default(),
            mono: Some(Mono { tint: src.tint, alpha }), peaks: Some(Peaks::Owned(peaks)),
        })
    }

    pub(super) fn compose(&self, mut at: usize, mut line: &mut [Color]) {
        let v = &self.0;
        let project = crate::color::fixed_over(v.mono.tint);
        let mut peaks = [0; SIDE];
        while !line.is_empty() {
            let n = (SIDE - at % SIDE).min(line.len());
            self.peaks(at, &mut peaks[..n], None);
            for (i, pixel) in line[..n].iter_mut().enumerate() {
                let weight = mul(v.mono.alpha[at + i], mul(v.cap, peaks[i]));
                *pixel = project.apply(*pixel, weight);
            }
            at += n;
            line = &mut line[n..];
        }
    }
}
