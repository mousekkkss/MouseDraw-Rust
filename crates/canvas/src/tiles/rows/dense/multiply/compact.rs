//! Paired synthetic diagnostics. Only the admission of a compressed base
//! differs between arms. Both run the actual tile writer and fallback.
use super::*;
use std::{cell::Cell, hint::black_box, time::Instant};

thread_local! {
    static RAW_ONLY: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn raw_only(base: &Tile) -> bool {
    RAW_ONLY.get() && !matches!(base.storage(), Some(Storage::Raw(_)))
}

const INK: [u16; 3] = [947, 62131, 7801];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Base { Raw, Solid, Rows, Sparse, Ramp, Ramps, GroupSolid, GroupRamp }
use Base::{GroupRamp, GroupSolid, Ramp, Ramps, Raw, Rows, Solid, Sparse};
const BASES: [Base; 8] = [Raw, Solid, Rows, Sparse, Ramp, Ramps, GroupSolid, GroupRamp];

fn source(kind: Base, seed: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let (x, y) = (i % SIDE, i / SIDE);
        if matches!(kind, Solid | GroupSolid) { return [511, 4441, 57319, 12000 + seed as u16]; }
        if kind == Sparse && (x + y * 13 + seed * 9) % SIDE >= 7 { return CLEAR; }
        let v = if matches!(kind, Sparse | Raw) { y } else { y % 16 };
        let band = if kind == Ramps { 3 * x / SIDE } else { 0 };
        [(17003 * band + v + seed + 1) as u16, (65021 + x * 719 + v * 6371) as u16,
            (x * 43 + v * 59) as u16,
            if kind == Ramps { 65535 } else if x < 5 { 0 } else { (x * 131 + v * 19) as u16 }]
    }).collect()
}

fn pack(kind: Base, data: &[Color], batch: &mut ColdBatch) -> Tile {
    let page = match kind {
        Raw => Tile::from_pixels(data.to_vec()).unwrap(),
        GroupSolid | GroupRamp => batch.compact(data, true).unwrap().0,
        _ => Tile::compact_samples(data, kind != Rows).unwrap(),
    };
    let actual = match page.storage() {
        Some(Storage::Raw(_)) => Raw,
        Some(Storage::Solid(_)) => Solid,
        Some(Storage::Rows(_)) => Rows,
        Some(Storage::Ramp(_)) => Ramp,
        Some(Storage::Dense(v)) => match &*v.encoded.read().unwrap() {
            Some(Samples::Sparse(_)) => Sparse,
            Some(Samples::Ramps(_)) => Ramps,
            _ => panic!("unexpected dense encoding for {kind:?}"),
        },
        None if page.packed_solid().is_some() => GroupSolid,
        None => GroupRamp,
    };
    assert_eq!(actual, kind);
    assert!(page.matches_pixels(data));
    page
}

fn reference(input: Color, a: u16) -> Color {
    blend(input, [INK[0], INK[1], INK[2], a], u16::MAX, Blend::Multiply)
}

#[test]
fn exact_compact_weights_survive_held_frames_and_promotion_without_chaining() {
    for kind in BASES.into_iter().filter(|&kind| kind != Raw) {
        let raw = source(kind, 7);
        let mut base = Tiles::default();
        base.set([0, 0], Some(Arc::new(pack(kind, &raw, &mut ColdBatch::default()))));
        let mut image = base.clone();
        let y = 13;
        let at = offset(0, y);
        let first = [0, 1, 17421, 0, 65534, 65535, 0, 5231];
        assert!(image.write_multiply(&base, 0, y, INK, &first), "{kind:?}");
        let mut prev = raw.clone();
        for (i, &a) in first.iter().enumerate() { prev[at + i] = reference(raw[at + i], a); }
        let held = image.clone();
        let mut expected = prev.clone();
        let next = [65535, 0, 137, 1, 0, 37, 0, 15555];
        let touched = [false, true, true, false, true, false, false, true];
        assert_eq!(image.update_multiply(&base, 0, y, INK, &next, &touched), Some(true));
        for i in 0..next.len() {
            if touched[i] { expected[at + i] = reference(raw[at + i], next[i]); }
        }
        assert!(held.tile([0, 0]).unwrap().matches_pixels(&prev));
        assert!(base.tile([0, 0]).unwrap().matches_pixels(&raw));
        let mut nested = image.clone();
        assert!(!nested.write_multiply(&image, 0, 0, INK, &first));
        assert_eq!(nested.update_multiply(&image, 0, 0, INK, &next, &touched), None);
        assert!(nested.same(&image));
        let tile = image.tile([0, 0]).unwrap();
        assert!(tile.matches_pixels(&expected));
        let mut line = [CLEAR; SIDE + 5];
        assert_eq!(tile.scan(at - 3, &mut line), &expected[at - 3..at + SIDE + 2]);
        let mut alpha = [0; SIDE];
        tile.copy_alpha_span(at, &mut alpha);
        assert!(alpha.iter().zip(&expected[at..]).all(|(a, p)| *a == p[3]));
        let mut scratch = Vec::new();
        let read = tile.alpha_reader(at - 3, SIDE + 5, &mut scratch);
        assert!((0..SIDE + 5).all(|i| read(i) == expected[at - 3 + i][3]));
        let mut row = [CLEAR; SIDE];
        let columns = [0, 1, 1, 3, 5, 7, 127];
        let sample = tile.sample_row(y as usize, &columns, &mut row);
        for (i, x) in columns.into_iter().enumerate() {
            assert_eq!(sample(i), expected[at + usize::from(x)]);
        }
        assert!(tile.restore_payload_bytes() >= BYTES);
        assert!(base.tile([0, 0]).unwrap().contiguous_pixels().is_none());
        let source = Arc::downgrade(base.tile([0, 0]).unwrap());
        drop(held);
        drop(base);
        let Some(Storage::Dense(page)) = tile.storage() else { panic!("expected weights") };
        assert!(!page.absorb_multiply());
        assert!(tile.contiguous_pixels().is_none());
        assert_eq!(tile.pixels(), expected);
        assert!(source.upgrade().is_none());
    }
}

#[test]
fn expanded_base_does_not_set_up_new_weights_or_break_existing_ones() {
    let raw = source(Sparse, 19);
    let mut base = Tiles::default();
    base.set([0, 0], Some(Arc::new(pack(Sparse, &raw, &mut ColdBatch::default()))));
    let mut image = base.clone();
    assert!(image.write_multiply(&base, 9, 1, INK, &[65535]));
    assert_eq!(base.tile([0, 0]).unwrap().pixels(), raw);
    assert_eq!(image.update_multiply(&base, 9, 1, INK, &[317], &[true]), Some(true));
    assert_eq!(image.pixel(9, 1), reference(raw[offset(9, 1)], 317));
    let mut fresh = base.clone();
    assert_eq!(fresh.update_multiply(&base, 2, 0, INK, &[623], &[true]), None);
    assert!(fresh.same(&base));
}

// Count the newly retained tile allocation, including mapping handles,
// excluding the already-live base, shared directory and allocator padding.
// buffer_bytes() deliberately charges a full base for future restoration.
fn added(page: &Tile) -> (usize, usize) {
    let header = size_of::<Tile>() + 2 * size_of::<usize>();
    if let Some((heap, mapped)) = page.raw_backing_bytes() {
        return (BYTES, header + heap + mapped);
    }
    let Some(Storage::Dense(d)) = page.storage() else { panic!("unexpected output") };
    let guard = d.encoded.read().unwrap();
    let Some(Samples::Multiply(m)) = guard.as_ref() else { panic!("expected weights") };
    let bytes = std::mem::size_of_val(&m.weights[..]);
    (bytes, header + size_of::<Dense>() + size_of::<Multiply>() + bytes + m.weights.metadata_bytes())
}

#[derive(Clone, Copy, Debug)]
struct Span {
    x: u32,
    y: u32,
    n: usize,
}

fn put(image: &mut Tiles, base: &Tiles, span: Span, weights: &[u16], touched: &[bool]) -> bool {
    let Span { x, y, n } = span;
    if image.update_multiply(base, x, y, INK, weights, touched).is_some() { return false; }
    // Same disjoint-input fallback sequence as coated_packet. This row
    // has no earlier writes, so input and pre-stroke pixels agree.
    let mut buf = [CLEAR; SIDE];
    let mut out = [CLEAR; SIDE];
    let original = base.tile(coord(x, y)).unwrap().scan(offset(x, y), &mut buf[..n]);
    let (mut first, mut end) = (n, 0);
    for i in 0..n {
        let old = original[i];
        out[i] = if touched[i] { reference(old, weights[i]) } else { old };
        if out[i] != old { first = first.min(i); end = i + 1; }
    }
    if first < end && !image.write_multiply(base, x + first as u32, y, INK, &weights[first..end]) {
        assert!(image.deposit_pigment(x + first as u32, y, INK, &out[first..end], true));
        return true;
    }
    false
}

#[test]
#[ignore = "paired synthetic multiply write and sample costs"]
fn compact_multiply_cost() {
    for kind in BASES {
        for (case, count, start, width, height) in [
            ("patch", 1, 7, 31, 19), ("row", 1, 0, 128, 1), ("edge4k", 32, 0, 128, 24),
        ] {
            let mut base = Tiles::default();
            let mut batch = ColdBatch::default();
            let mut expected = Vec::new();
            let mut spans = Vec::new();
            let touched: [bool; SIDE] = std::array::from_fn(|i| i % 9 != 2);
            let weights: [u16; SIDE] = std::array::from_fn(|i|
                if touched[i] && i < width { (i * 65535 / (width - 1)) as u16 } else { 0 });
            for tile in 0..count {
                let mut data = source(kind, tile);
                base.set([tile as u32, 31], Some(Arc::new(pack(kind, &data, &mut batch))));
                for y in SIDE - height..SIDE {
                    let x = tile * SIDE + start;
                    spans.push(Span { x: x as u32, y: 31 * EDGE + y as u32, n: width });
                    for i in 0..width {
                        let p = &mut data[y * SIDE + start + i];
                        if touched[i] { *p = reference(*p, weights[i]); }
                    }
                }
                expected.push(data);
            }
            spans.sort_unstable_by_key(|s| (s.y, s.x));
            let mut samples = vec![CLEAR; PIXELS];
            let mut times = [[[0u128; 3]; 5]; 2];
            let mut totals = [[0usize; 4]; 2];
            for round in 0..6 {
                for mode in [round % 2, 1 - round % 2] {
                    let mut image = base.clone();
                    RAW_ONLY.set(mode == 0);
                    let now = Instant::now();
                    let mut fallback = 0;
                    for &span in &spans {
                        fallback += usize::from(put(&mut image, &base, span, &weights[..width], &touched[..width]));
                    }
                    let write_ns = now.elapsed().as_nanos();
                    RAW_ONLY.set(false);
                    let now = Instant::now();
                    for (_, p) in image.iter() {
                        p.copy_pixels(&mut samples);
                        black_box(&samples);
                    }
                    let copy_ns = now.elapsed().as_nanos();
                    let now = Instant::now();
                    for (_, p) in image.iter() {
                        for i in 0..512 { black_box(p.pixel((i * 997 + 193) % PIXELS)); }
                    }
                    let sample_ns = now.elapsed().as_nanos();
                    if round > 0 { times[mode][round - 1] = [write_ns, copy_ns, sample_ns]; }
                    let mut stats = [fallback, 0, 0, 0];
                    for (i, data) in expected.iter().enumerate() {
                        let key = [i as u32, 31];
                        let p = image.tile(key).unwrap();
                        assert!(p.matches_pixels(data), "{kind:?} {case} mode={mode} tile={i}");
                        assert_eq!(base.tile(key).unwrap().contiguous_pixels().is_some(), kind == Raw);
                        let (payload, allocation) = added(p);
                        stats[1] += usize::from(payload == BYTES);
                        stats[2] += payload;
                        stats[3] += allocation;
                    }
                    assert_eq!(stats[1], if mode == 0 && kind != Raw { count } else { 0 });
                    totals[mode] = stats;
                }
            }
            for mode in 0..2 {
                let [fallback_spans, raw_pages, payload_bytes, added_tile_bytes] = totals[mode];
                let [write_ns, copy_ns, sample_ns] = std::array::from_fn(|i| {
                    let mut v = times[mode].map(|row| row[i]);
                    v.sort_unstable();
                    v[2]
                });
                let arm = ["off", "on"][mode];
                eprintln!("multiply_cost base={kind:?} case={case} arm={arm} pages={count} fallback_spans={fallback_spans} raw_pages={raw_pages} payload_bytes={payload_bytes} added_tile_bytes={added_tile_bytes} write_ns={write_ns} copy_ns={copy_ns} sample_ns={sample_ns}");
            }
        }
    }
}

// Three actual writers hit the same active page without an idle scan. The
// page's input may be retired by the history worker between two contacts.
#[test]
fn previous_multiply_relinquishes_only_exclusive_input_during_continuous_writes() {
    let key = [0, 0];
    let mut input = source(Raw, 23);
    let mut base = Tiles::default();
    base.set(key, Some(Arc::new(Tile::from_pixels(input.clone()).unwrap())));
    let mut expected = input.clone();
    let weights = [0, 3, 991, 65535, 12568, 65534, 7, 31129];
    let mut prior = base.clone();
    assert!(prior.write_multiply(&base, 0, 0, INK, &weights));
    for (px, w) in expected.iter_mut().zip(weights) { *px = reference(*px, w); }
    for mode in 0..3 {
        // Live history prevents claiming its allocation.
        let mut next = prior.clone();
        assert!(!next.write_multiply(&prior, 0, 0, INK, &weights));
        assert!(next.same(&prior));
        let old = prior.tile(key).unwrap();
        assert!(old.contiguous_pixels().is_none());
        let full = base.tile(key).unwrap();
        let address = full.contiguous_pixels().unwrap().as_ptr();
        let released = Arc::downgrade(full);
        assert!(full.matches_pixels(&input));
        drop(base);
        let held = prior.clone();
        let mut result = expected.clone();
        let before = old.buffer_bytes();
        let success = if mode == 2 {
            let rgba = [9134, 125, 0, 31929];
            result[4] = rgba;
            next.transient_row(4, 0, 128, CLEAR, true).unwrap()[0] = rgba;
            true
        } else {
            for (px, w) in result.iter_mut().zip(weights) { *px = reference(*px, w); }
            if mode == 0 {
                next.update_multiply(&prior, 0, 0, INK, &weights, &[true; 8]) == Some(true)
            } else {
                next.write_multiply(&prior, 0, 0, INK, &weights)
            }
        };
        let after = old.buffer_bytes();
        println!("retire_previous mode={mode} accepted={} before={before} after={after}", u8::from(success));
        assert!(success && released.upgrade().is_none());
        assert!(held.same(&prior));
        assert_eq!(old.contiguous_pixels().unwrap().as_ptr(), address);
        assert!(old.matches_pixels(&expected));
        assert!(before >= after + PIXELS * size_of::<u16>());
        assert!(!next.same(&prior));
        assert!(next.tile(key).unwrap().matches_pixels(&result));
        input = expected;
        base = prior;
        prior = next;
        expected = result;
    }
}
