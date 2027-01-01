//! At pen-up a reader may still own every tile of the first impression.
//! Replace only its *representation*, after proving every capped weight.
//! The active writer always gets the real full-precision weight table.
use super::*;
use mousedraw_ink::MultiplyMask;

pub(in crate::tiles::rows::dense) struct First {
    base: Arc<Tile>,
    mask: MultiplyMask,
}

const _: () = assert!(size_of::<First>() <= size_of::<RawPage<u16>>());

impl First {
    pub(super) fn rgb(&self) -> [u16; 3] { self.mask.rgb() }

    pub(in crate::tiles::rows::dense) fn bytes(&self) -> usize {
        // The descriptor is inline. Charge even the last retained page
        // the entire recipe and a full cold-decode allowance for the base.
        BYTES.max(self.base.buffer_bytes()) + self.mask.bytes()
    }

    pub(in crate::tiles::rows::dense) fn pixel(&self, origin: [u16; 2], at: usize) -> Color {
        #[cfg(feature = "heap-trace")]
        trace::mask_read(1);
        let mut w = [0];
        self.mask.project(origin, at, &mut w);
        Multiply::apply(self.rgb(), self.base.pixel(at), w[0])
    }

    fn rows<T>(&self, origin: [u16; 2], mut at: usize, mut out: &mut [T],
               mut apply: impl FnMut(&[u16], &mut [T])) {
        #[cfg(feature = "heap-trace")]
        trace::mask_read(out.len());
        let mut weights = [0; SIDE];
        while !out.is_empty() {
            let n = out.len().min(SIDE - at % SIDE);
            let (part, rest) = out.split_at_mut(n);
            self.mask.project(origin, at, &mut weights[..n]);
            apply(&weights[..n], part);
            at += n;
            out = rest;
        }
    }

    pub(in crate::tiles::rows::dense) fn fill(&self, origin: [u16; 2], at: usize, out: &mut [Color]) {
        if let [pixel] = out { *pixel = self.pixel(origin, at); return; }
        Tile::copy_region_or_clear(Some(&self.base), at, out);
        self.rows(origin, at, out, |w, row| Multiply::compose(self.rgb(), w, row, false));
    }

    pub(in crate::tiles::rows::dense) fn alpha(&self, origin: [u16; 2], at: usize, out: &mut [u16]) {
        Multiply::base_alpha(&self.base, at, out);
        self.rows(origin, at, out, Multiply::compose_alpha);
    }

    pub(in crate::tiles::rows::dense) fn opaque(&self, origin: [u16; 2]) -> bool {
        let mut row = [0; SIDE];
        (0..PIXELS).step_by(SIDE).all(|at| {
            self.alpha(origin, at, &mut row);
            row.iter().all(|&v| v == u16::MAX)
        })
    }
}

// A weak directory or a weak page identity also forces COW, but dropping
// that particular writer's reference can release the old storage outright.
pub(super) fn held(image: &Tiles, current: &Arc<Tile>, y: u32) -> bool {
    Arc::strong_count(&image.0) > 1 || Arc::strong_count(current) > 1
        || image.0.range(y..=y).any(|(_, row)| row.shared())
}

fn matches(mask: &MultiplyMask, origin: [u16; 2], old: &[u16]) -> bool {
    let mut row = [0; SIDE];
    old.len() == PIXELS && old.chunks_exact(SIDE).enumerate().all(|(y, stored)| {
        mask.project(origin, y * SIDE, &mut row);
        stored == row
    })
}

// Allocate the same new descriptor and tile Arc as an ordinary COW. The
// old table can be transferred in its entirety, including its checked box.
// Preflight the small Arc like the ink publisher. It is a hint only: the
// stable Arc allocator cannot reserve atomically against another thread.
fn prepare(base: &Arc<Tile>, mask: &MultiplyMask, origin: [u16; 2]) -> Option<Arc<Tile>> {
    let reader = First { base: base.clone(), mask: mask.clone() };
    let next = Dense::pigment(Samples::First(reader, origin), None)?;
    checked_page(next)
}

fn checked_page(next: Handle) -> Option<Arc<Tile>> {
    let mut header = Vec::<usize>::new();
    header.try_reserve_exact(2 + size_of::<Tile>().div_ceil(size_of::<usize>())).ok()?;
    drop(header);
    Some(Arc::new(Tile::new(Storage::Dense(next))))
}

// The archive still held the previous Multiply's input at down. Its
// replacement is now a self-contained, immutable full view. A reader
// of the RGBA prefix needs to keep that allocation, so reconstruct the
// writer's A16 from the original dab, never from rounded RGBA values.
#[cold]
fn reconstruct(
    base: &Tile, visible: &[Color], mask: &MultiplyMask, origin: [u16; 2],
    (at, src, touched): (usize, &[u16], &[bool]),
) -> Option<RawPage<u16>> {
    let Storage::Dense(page) = base.storage()? else { return None; };
    // A long terminal run can outlive the disk reader that was still
    // present during the initial scan. Try once at this page's detach.
    if page.full.get().is_none() && !base.settle_previous_multiply() { return None; }
    let input = page.full.get()?;
    if !Multiply::accepts(base) { return None; }
    let rgb = mask.rgb();
    // Only a real change needs a new writer. In particular, skip empty
    // and equivalent leading rows before allocating or replaying a tile.
    if !src.iter().zip(touched).enumerate().any(|(i, (&w, &mark))| {
        mark && Multiply::apply(rgb, input[at + i], w) != visible[at + i]
    }) { return None; }
    let mut weights = RawPage::<u16>::zeroed(true)?;
    let mut check = [CLEAR; SIDE];
    for (y, row) in weights.chunks_exact_mut(SIDE).enumerate() {
        let start = y * SIDE;
        mask.project(origin, start, row);
        check.copy_from_slice(&input[start..start + SIDE]);
        Multiply::compose(rgb, row, &mut check, false);
        // Include the entire edge, transparent RGB and holes outside
        // the new mark. No caller-visible write until the last word.
        if visible[start..start + SIDE] != check { return None; }
    }
    Some(weights)
}

// On every decline the old pixels and the caller's unprojected registers
// remain intact. The regular detach, RGBA fallback or rollback can proceed.
#[inline(never)]
pub(super) fn transfer(
    image: &mut Tiles, key: [u32; 2], base: &Arc<Tile>, rgb: [u16; 3], mask: &MultiplyMask,
    differs: &impl Fn(&Multiply) -> Option<bool>, patch: &impl Fn(&mut [u16]),
    span: (usize, &[u16], &[bool]),
) -> Option<()> {
    if mask.rgb() != rgb { return None; }
    let current = image.tile(key)?;
    if !held(image, current, key[1]) { return None; }
    let origin = mask.origin(key)?;
    let storage = current.storage()?;
    if let Storage::Raw(raw) = storage {
        let mut weights = reconstruct(base, raw, mask, origin, span)?;
        patch(&mut weights);
        let values = Multiply { base: base.clone(), rgb, weights,
            #[cfg(feature = "heap-trace")] old_reads: Default::default() };
        let next = checked_page(values.encode()?)?;
        // A reader may have dropped the directory during verification.
        // Prefer the original in-place RGBA edit in that case.
        if !held(image, current, key[1]) { return None; }
        *image.page_or_new(key[0], key[1], || None)? = next;
        #[cfg(feature = "heap-trace")]
        trace::installed(base);
        return Some(());
    }
    let Storage::Dense(page) = storage else { return None; };
    if page.opaque.is_some() || page.full.get().is_some() { return None; }
    let identity = {
        let source = page.encoded.try_read().ok()?;
        let Samples::Multiply(old) = source.as_ref()? else { return None; };
        // 'differs' also checks the exact baseline identity and RGB.
        if !differs(old)? { return None; }
        #[cfg(feature = "heap-trace")]
        let started = std::time::Instant::now();
        let exact = matches(mask, origin, &old.weights);
        #[cfg(feature = "heap-trace")]
        trace::mask_verified(exact, started.elapsed());
        if !exact { return None; }
        old.weights.as_ptr()
    };
    #[cfg(test)]
    tests::after_verification(current);
    let mut next = prepare(base, mask, origin)?;
    let Some(Storage::Dense(fresh)) = Arc::get_mut(&mut next)?.storage_mut() else { return None; };
    let replacement = fresh.encoded.get_mut().ok()?;
    // Reserve the writer's root and band before acquiring an exclusive
    // lock. A retained band is now an actual second owner of this page.
    let slot = image.page_or_new(key[0], key[1], || None)?;
    if Arc::strong_count(slot) <= 1 { return None; }
    let Some(Storage::Dense(page)) = slot.storage() else { return None; };
    {
        let mut state = page.encoded.try_write().ok()?;
        if page.full.get().is_some() || page.opaque.is_some() { return None; }
        let Samples::Multiply(old) = state.as_ref()? else { return None; };
        if old.weights.as_ptr() != identity || !Arc::ptr_eq(&old.base, base) || old.rgb != rgb {
            return None;
        }
        // The only other transitions on a shared table are promotion or
        // another equivalent reader swap. Both were excluded above.
        std::mem::swap(&mut *state, replacement);
    }
    // No fallible step after the swap, and no write to any reader's data.
    let Some(Samples::Multiply(values)) = replacement else { unreachable!() };
    patch(&mut values.weights);
    *slot = next;
    #[cfg(test)]
    tests::after_transfer();
    #[cfg(feature = "heap-trace")]
    trace::mask_transferred();
    Some(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod repacked;
