//! Potential savings for ordinary detaches and actual terminal transfers.
//! No tile index, extra owner, pointer logging or persistent scratch space.
use super::*;
use mousedraw_ink::MaskProbe;
use std::sync::atomic::AtomicU8;
use std::time::Instant;

macro_rules! totals {
    ($($field:ident),+) => {
        $(static $field: AtomicUsize = AtomicUsize::new(0);)+
        pub(super) fn drain(log: &mut impl Write, reason: &str) {
            let live = LIVE.load(Relaxed);
            let peak = PEAK.swap(live, Relaxed);
            let _ = write!(log, "lean_step multiply_reuse reason={reason} live={live} peak={peak}");
            let exact = MASK_EXACT.load(Relaxed);
            let _ = write!(log, " MASK_REJECT={} MASK_FALLBACK={}",
                MASK_CHECKS.load(Relaxed).saturating_sub(exact),
                exact.saturating_sub(MASK_MOVED.load(Relaxed)));
            $(let _ = write!(log, concat!(" ", stringify!($field), "={}"), $field.swap(0, Relaxed));)+
            let _ = writeln!(log);
        }
    }
}

totals!(TERMINAL_OK, NO_MASK, DIFFERENT, EXACT, STRONG, WEAK_ONLY, GONE, UNAVAILABLE,
        DENIED, DENIED_EXACT, RECIPE_MAX_BYTES, VERIFY_US, SAMPLES, DIRECT_US, REPLAY_US,
        READ_PAGES, POINTS, COLOR_SPANS, COLOR_WORDS, ALPHA_SPANS, ALPHA_WORDS,
        MASK_CHECKS, MASK_EXACT, MASK_US, MASK_MOVED, MASK_READ_WORDS);
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

pub(in super::super) fn mask_verified(exact: bool, elapsed: std::time::Duration) {
    if !ENABLED.load(Relaxed) { return; }
    MASK_CHECKS.fetch_add(1, Relaxed);
    MASK_EXACT.fetch_add(usize::from(exact), Relaxed);
    MASK_US.fetch_add(elapsed.as_micros() as usize, Relaxed);
}

pub(in super::super) fn mask_transferred() {
    if ENABLED.load(Relaxed) { MASK_MOVED.fetch_add(1, Relaxed); }
}

pub(in super::super) fn mask_read(words: usize) {
    if ENABLED.load(Relaxed) { MASK_READ_WORDS.fetch_add(words, Relaxed); }
}

// Only the old table is marked, never the new terminal copy. Track the
// simultaneous population as well as the sum across successive detaches.
#[derive(Default)]
pub(in super::super) struct ReadTag(AtomicU8);

impl Drop for ReadTag {
    fn drop(&mut self) {
        if *self.0.get_mut() != 0 { LIVE.fetch_sub(1, Relaxed); }
    }
}

pub(in super::super) fn old_read(values: &Multiply, n: usize, alpha: bool) {
    let tag = &values.old_reads.0;
    let state = tag.load(Relaxed);
    if state == 0 || n == 0 { return; }
    if state == 1 && tag.swap(2, Relaxed) == 1 { READ_PAGES.fetch_add(1, Relaxed); }
    if alpha {
        ALPHA_SPANS.fetch_add(1, Relaxed);
        ALPHA_WORDS.fetch_add(n, Relaxed);
    } else if n == 1 {
        POINTS.fetch_add(1, Relaxed);
    } else {
        COLOR_SPANS.fetch_add(1, Relaxed);
        COLOR_WORDS.fetch_add(n, Relaxed);
    }
}

// No early exit. Measure the full cost even for one stale low bit, a
// missing row, or a previously skipped visually unchanged span.
fn compare(key: [u32; 2], weights: &[u16], probe: &MaskProbe<'_>) -> Option<(bool, usize)> {
    let mut expected = weights.chunks_exact(SIDE);
    let mut same = weights.len() == PIXELS;
    let bytes = probe(key, &mut |row| same &= expected.next() == Some(&row[..]))?;
    Some((same && expected.len() == 0, bytes))
}

// An allocation refusal has no detached copy. Inspect it once under the
// existing read lock, and keep it separate from the successful detaches.
pub(in super::super) fn denied(key: [u32; 2], values: &Multiply, probe: &MaskProbe<'_>) {
    if !ENABLED.load(Relaxed) { return; }
    DENIED.fetch_add(1, Relaxed);
    if let Some((true, _)) = compare(key, &values.weights, probe) {
        DENIED_EXACT.fetch_add(1, Relaxed);
    }
}

// One full old-frame pass every 32 matches. Same base, 128-pixel reads,
// composition and output sink on both paths. No measured display lock
// or synthetic reads of the marked table. Alternate the order in pairs.
fn sample(key: [u32; 2], base: &Tile, rgb: [u16; 3], weights: &[u16], probe: &MaskProbe<'_>) {
    let odd = SAMPLES.fetch_add(1, Relaxed) & 1;
    for pass in 0..2 {
        let start = Instant::now();
        let mut at = 0;
        let mut draw = |row: &[u16; SIDE]| {
            let mut pixels = [CLEAR; SIDE];
            Tile::copy_region_or_clear(Some(base), at, &mut pixels);
            Multiply::compose(rgb, row, &mut pixels, false);
            std::hint::black_box(&pixels);
            at += SIDE;
        };
        let timer = if pass == odd {
            for row in weights.chunks_exact(SIDE) { draw(row.try_into().unwrap()); }
            &DIRECT_US
        } else {
            let _ = probe(key, &mut draw);
            &REPLAY_US
        };
        timer.fetch_add(start.elapsed().as_micros() as usize, Relaxed);
    }
}

pub(in super::super) fn detached(image: &Tiles, key: [u32; 2], base: &Arc<Tile>, rgb: [u16; 3],
                                 weights: &[u16], probe: &MaskProbe<'_>) {
    if ENABLED.load(Relaxed) { inspect(image, key, base, rgb, weights, probe); }
}

fn inspect(image: &Tiles, key: [u32; 2], base: &Arc<Tile>, rgb: [u16; 3],
           weights: &[u16], probe: &MaskProbe<'_>) {
    TERMINAL_OK.fetch_add(1, Relaxed);
    let Some(current) = image.tile(key) else { return; };
    // A root or band snapshot alone can prevent mutating the old table.
    // These are advisory counts, not a substitute for Arc::get_mut.
    let y = key[1];
    let strong = Arc::strong_count(&image.0) > 1 || Arc::strong_count(current) > 1
        || image.0.range(y..=y).any(|(_, row)| row.shared());
    let weak = Arc::weak_count(&image.0) != 0 || Arc::weak_count(current) != 0;
    let start = Instant::now();
    let Some((same, bytes)) = compare(key, weights, probe) else {
        NO_MASK.fetch_add(1, Relaxed);
        return;
    };
    VERIFY_US.fetch_add(start.elapsed().as_micros() as usize, Relaxed);
    if !same {
        DIFFERENT.fetch_add(1, Relaxed);
        return;
    }
    EXACT.fetch_add(1, Relaxed);
    RECIPE_MAX_BYTES.fetch_max(bytes, Relaxed);
    if !strong {
        let category = if weak { &WEAK_ONLY } else { &GONE };
        category.fetch_add(1, Relaxed);
        return;
    }
    let index = STRONG.fetch_add(1, Relaxed);
    // A legacy promotion can win during verification. Do not wait for it,
    // or retain the descriptor across the paired timing sample.
    let marked = (|| {
        let Storage::Dense(page) = current.storage()? else { return None; };
        let state = page.encoded.try_read().ok()?;
        if page.full.get().is_some() { return None; }
        let Samples::Multiply(old) = state.as_ref()? else { return None; };
        if old.rgb != rgb || !Arc::ptr_eq(&old.base, base) || &old.weights[..] != weights { return None; }
        if old.old_reads.0.compare_exchange(0, 1, Relaxed, Relaxed).is_ok() {
            PEAK.fetch_max(LIVE.fetch_add(1, Relaxed) + 1, Relaxed);
        }
        Some(())
    })();
    if marked.is_none() {
        UNAVAILABLE.fetch_add(1, Relaxed);
    } else if index.is_multiple_of(32) {
        sample(key, base, rgb, weights, probe);
    }
}

#[test]
fn traced_first_mask_requires_all_words_and_tracks_only_retained_old_tables() {
    let rgb = [331, 4471, 6331];
    let input = [571, 8000, 50003, 4621];
    let mut base = Tiles::default();
    base.set([0, 0], Some(Arc::new(Tile::from_pixels(vec![input; PIXELS]).unwrap())));
    let mut paint = base.clone();
    let mut first = [0; SIDE];
    first[0] = 23003;
    first[SIDE - 1] = 114;
    let probe = |_: [u32; 2], row: &mut dyn FnMut(&[u16; SIDE])| {
        row(&first);
        for _ in 1..SIDE { row(&[0; SIDE]); }
        Some(112)
    };
    let mut words = vec![0; PIXELS];
    words[..SIDE].copy_from_slice(&first);
    assert_eq!(compare([0, 0], &words, &probe), Some((true, 112)));
    words[PIXELS - 1] ^= 1;
    assert_eq!(compare([0, 0], &words, &probe), Some((false, 112)));
    assert_eq!(compare([0, 0], &words, &|_, _| None), None);
    assert_eq!(compare([0, 0], &words, &|_, row| { row(&first); Some(1) }), Some((false, 1)));
    words[PIXELS - 1] = 0;

    assert_eq!(paint.update_multiply(&base, 0, 0, rgb, &first, &[true; SIDE]), Some(true));
    let kept = paint.clone(); // unique leaf, shared root
    let charge = kept.tile([0, 0]).unwrap().buffer_bytes();
    assert_eq!(Arc::strong_count(kept.tile([0, 0]).unwrap()), 1);
    // Do not arm process-wide failure logging in unrelated parallel tests.
    let replace = |p: &mut Tiles| {
        inspect(p, [0, 0], base.tile([0, 0]).unwrap(), rgb, &words, &probe);
        p.update_multiply(&base, 0, 0, rgb, &[57001], &[true])
    };
    assert_eq!(replace(&mut paint), Some(true));
    assert_eq!(LIVE.load(Relaxed), 1);
    assert_eq!(READ_PAGES.load(Relaxed), 0); // timing sample is not a real old reader
    assert_eq!(paint.pixel(0, 0), Multiply::apply(rgb, input, 57001));
    assert_eq!(READ_PAGES.load(Relaxed), 0);
    assert_eq!(kept.pixel(0, 0), Multiply::apply(rgb, input, first[0]));
    assert_eq!(kept.tile([0, 0]).unwrap().buffer_bytes(), charge);
    assert_eq!(READ_PAGES.load(Relaxed), 1);
    drop(kept);
    assert_eq!(LIVE.load(Relaxed), 0);

    assert_eq!(paint.update_multiply(&base, 0, 0, rgb, &first, &[true; SIDE]), Some(true));
    let token = paint.token();
    assert_eq!(replace(&mut paint), Some(true));
    assert!(!token.matches(&paint));
    assert_eq!(WEAK_ONLY.load(Relaxed), 1);
    assert_eq!(LIVE.load(Relaxed), 0);
}
