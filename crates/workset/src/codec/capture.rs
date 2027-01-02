use super::*;
use std::cell::Cell;

const PACKED: usize = 89_074;
const DENY: (usize, bool) = (BYTES, true);
const RETRY: &[(usize, bool)] = &[DENY, (PACKED, false), (BYTES, false)];

// Only this thread's codec allocations are affected. Capacity overflow
// reaches Vec's real refusal path without relying on OS address limits.
thread_local! {
    static REQUESTS: Cell<Option<&'static [(usize, bool)]>> = const { Cell::new(None) };
}

pub(super) fn request(n: usize) -> usize {
    let Some(steps) = REQUESTS.get() else { return n; };
    let (&(expected, deny), rest) = steps.split_first().expect("unexpected scratch allocation");
    assert_eq!(n, expected);
    REQUESTS.set(Some(rest));
    if deny { usize::MAX } else { n }
}

fn planned<T>(steps: &'static [(usize, bool)], f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { REQUESTS.set(None); }
    }
    assert!(REQUESTS.replace(Some(steps)).is_none());
    let _reset = Reset;
    let result = f();
    assert!(REQUESTS.get().is_some_and(|rest| rest.is_empty()));
    result
}

impl Codec {
    pub(crate) fn planned_reserves_for_test<T>(
        steps: &'static [(usize, bool)], f: impl FnOnce() -> T,
    ) -> T {
        planned(steps, f)
    }

    pub(crate) fn deny_initial_for_test<T>(f: impl FnOnce() -> T) -> T {
        planned(&[DENY], f)
    }

    pub(crate) fn deny_capture_twice_for_test<T>(f: impl FnOnce() -> T) -> T {
        planned(&[DENY, DENY], f)
    }
}

fn record(codec: &Codec, header: Header) -> Vec<u8> {
    let mut bytes = header.wire().to_vec();
    bytes.extend_from_slice(codec.payload(header));
    bytes
}

// A proof-only hit leaves the encoded slot as the sole allocation.
// Its last logical payload may be much smaller than the high-water mark.
fn verified() -> (Codec, Header, [u8; 32]) {
    let mut seed = Codec::new();
    let tile = Tile::from_pixels(vec![[119, 317, 65307, 0]; PIXELS]).unwrap();
    let key = seed.pixels(&tile).unwrap();
    let h = seed.compress(key, true).unwrap();
    let proof = seed.proof(h).unwrap();
    let mut codec = Codec::new();
    codec.packed = Vec::with_capacity(PACKED);
    codec.read(&mut &record(&seed, h)[..], h).unwrap();
    codec.verify_live(h, &proof).unwrap();
    assert_eq!(codec.packed.len(), 8);
    assert_eq!(codec.reserved(), PACKED);
    (codec, h, proof)
}

#[test]
fn spare_and_growth_refusals_keep_the_verified_buffer_and_allow_a_normal_retry() {
    const SPARE: &[(usize, bool)] = &[DENY, (PACKED, true)];
    const GROWTH: &[(usize, bool)] = &[DENY, (PACKED, false), DENY];
    for failures in [SPARE, GROWTH] {
        let (mut codec, h, proof) = verified();
        let before = codec.packed.as_ptr();
        let result = planned(failures, || codec.capture_space(BYTES));
        assert_eq!(result.unwrap_err(), SCRATCH_MEMORY);
        assert!(std::ptr::eq(codec.packed.as_ptr(), before));
        assert_eq!(codec.packed.capacity(), PACKED);
        assert_eq!(codec.reserved(), PACKED);
        codec.verify_live(h, &proof).unwrap();
        planned(&[(BYTES, false)], || codec.capture_space(BYTES)).unwrap();
        assert!(std::ptr::eq(codec.packed.as_ptr(), before));
        codec.verify_live(h, &proof).unwrap();
        assert_eq!(codec.reserved(), PACKED + BYTES);
    }
}

#[test]
fn only_a_refused_full_rgba_capture_with_one_usable_slot_can_reuse_it() {
    for (s, p, r) in [(0, 0, 0), (0, 7, 0), (1, PACKED, 0), (0, PACKED, 1)] {
        let mut codec = Codec::new();
        codec.source = vec![1; s];
        codec.packed = vec![2; p];
        codec.restored = vec![3; r];
        let result = planned(&[DENY], || codec.capture_space(BYTES));
        assert_eq!(result.unwrap_err(), SCRATCH_MEMORY);
        assert_eq!(codec.reserved(), s + p + r);
        assert_eq!(codec.packed, vec![2; p]);
    }
    let mut codec = Codec::new();
    codec.packed = vec![13; 8];
    let mask = planned(&[(PIXELS * 2, true)], || codec.capture_space(PIXELS * 2));
    assert_eq!(mask.unwrap_err(), SCRATCH_MEMORY);
    planned(&[DENY, (8, false), (BYTES, false)], || codec.capture_space(BYTES)).unwrap();
    assert_eq!(codec.packed, [13; 8]);
    assert_eq!(codec.reserved(), BYTES + 8);
}

#[test]
fn recycled_capture_preserves_proof_and_validates_raw_tint_and_solid_with_two_slots() {
    let (mut codec, old, proof) = verified();
    let mut written = Vec::new();
    for (expected, data) in [
        (Encoding::Raw, (0..PIXELS as u16).map(|i| [i, i ^ 97, 65310 - i, i ^ 157]).collect()),
        (Encoding::Tint16, (0..PIXELS as u16).map(|i| [113, 32, 65531, i]).collect()),
        (Encoding::Solid, vec![[1, 27, 65300, 0]; PIXELS]),
    ] {
        let tile = Tile::from_pixels(data).unwrap();
        let key = planned(if written.is_empty() { RETRY } else { &[] }, || codec.pixels(&tile)).unwrap();
        if written.is_empty() { codec.verify_live(old, &proof).unwrap(); }
        // Deny the optional worst-case output. Raw must stay usable,
        // and the reserved output must hold the exact tint representation.
        let steps: &'static [(usize, bool)] = if expected == Encoding::Solid {
            &[]
        } else { &[(usize::MAX, true)] };
        let header = planned(steps, || codec.compress_with(key, false, usize::MAX)).unwrap();
        assert_eq!(header.encoding, expected);
        assert_eq!(codec.reserved(), PACKED + BYTES);
        written.push((header, record(&codec, header), codec.source.clone()));
    }
    codec.begin_validation();
    planned(&[], || {
        for (header, mut bytes, source) in written {
            codec.read(&mut &bytes[..], header).unwrap();
            codec.decode(header).unwrap();
            assert_eq!(codec.restored, source);
            assert_eq!(codec.reserved(), PACKED + BYTES);
            bytes[HEADER] ^= 1;
            codec.read(&mut &bytes[..], header).unwrap();
            assert!(codec.decode(header).is_err());
        }
    });
}

#[test]
fn a_large_plane_can_reserve_its_only_capture_before_proof_reads_fragment_the_heap() {
    let mut codec = Codec::new();
    planned(&[(BYTES, false)], || assert!(codec.anticipate_plane()));
    assert!(codec.source.is_empty());
    let reserved = codec.source.as_ptr();
    let (other, h, proof) = verified();
    codec.packed = other.packed;
    codec.verify_live(h, &proof).unwrap();
    let tile = Tile::from_pixels(vec![[65535, 19, 7, 0]; PIXELS]).unwrap();
    let key = planned(&[], || {
        assert!(codec.anticipate_plane());
        codec.pixels(&tile).unwrap()
    });
    assert_eq!(reserved, codec.source.as_ptr());
    codec.verify_live(h, &proof).unwrap();
    assert_eq!(codec.reserved(), PACKED + BYTES);
    let mut reference = Codec::new();
    assert_eq!(reference.pixels(&tile).unwrap(), key);
    assert!(reference.source == codec.source);
}

#[test]
fn an_early_refusal_or_an_existing_full_slot_never_requires_a_second_page() {
    let (mut codec, h, proof) = verified();
    planned(&[DENY], || assert!(!codec.anticipate_plane()));
    codec.verify_live(h, &proof).unwrap();
    planned(RETRY, || codec.capture_space(BYTES)).unwrap();
    codec.verify_live(h, &proof).unwrap();
    for input in [true, false] {
        let mut codec = Codec::new();
        if input { codec.restored = Vec::with_capacity(BYTES); }
        else { codec.packed = Vec::with_capacity(BYTES); }
        planned(&[], || {
            assert!(codec.anticipate_plane());
            codec.capture_space(BYTES).unwrap();
        });
        assert_eq!(codec.reserved(), BYTES);
    }
}

const RGB16_BYTES: usize = 6 * PIXELS + 2;

fn rgb16(alpha: u16) -> (Tile, Header, Vec<u8>, Vec<u8>) {
    let tile = Tile::from_pixels((0..PIXELS as u16)
        .map(|i| [i, i ^ 577, 65011 - i, alpha]).collect()).unwrap();
    let mut seed = Codec::new();
    let key = seed.pixels(&tile).unwrap();
    // Decline optional Snappy so this fixture always exercises the
    // six-byte colour layout regardless of the encoder's heuristics.
    let h = seed.compress_with(key, false, usize::MAX).unwrap();
    assert_eq!(h.encoding, Encoding::Rgb16);
    assert_eq!(h.length, RGB16_BYTES);
    assert!(seed.proof(h).is_none());
    let bytes = record(&seed, h);
    (tile, h, bytes, seed.source)
}

#[test]
fn unproven_rgb16_borrows_then_returns_the_empty_capture_before_validation() {
    let (tile, h, bytes, raw) = rgb16(0);
    let mut solid = Codec::new();
    let key = solid.pixels(&Tile::from_pixels(vec![[81, 7, 9, 0]; PIXELS]).unwrap()).unwrap();
    let prior = solid.compress(key, true).unwrap();
    let proof = solid.proof(prior).unwrap();
    let prior_bytes = record(&solid, prior);

    let mut codec = Codec::new();
    planned(&[(BYTES, false)], || assert!(codec.anticipate_plane()));
    let reserved = codec.source.as_ptr();
    planned(&[(RGB16_BYTES, false)], || {
        codec.read(&mut &bytes[..], h).unwrap();
        codec.decode(h).unwrap();
    });
    assert_eq!(codec.reserved(), BYTES + RGB16_BYTES);
    planned(&[], || {
        assert_eq!(codec.restored.as_ptr(), reserved);
        assert_eq!(codec.restored, raw);
        assert!(codec.source.is_empty());
        codec.read(&mut &prior_bytes[..], prior).unwrap();
        codec.verify_live(prior, &proof).unwrap();
        codec.read(&mut &bytes[..], h).unwrap();
        codec.decode(h).unwrap();
        assert_eq!(codec.restored, raw);
        assert!(codec.anticipate_plane());
        assert_eq!(codec.pixels(&tile).unwrap(), h.key);
        assert_eq!(codec.source.as_ptr(), reserved);
        assert_eq!(codec.source, raw);
        codec.begin_validation();
        codec.read(&mut &bytes[..], h).unwrap();
        codec.decode(h).unwrap();
        assert_eq!(codec.restored, raw);
        assert_eq!(codec.reserved(), BYTES + RGB16_BYTES);
    });
}

#[test]
fn a_captured_collision_candidate_or_mask_is_never_sacrificed_to_a_denied_decode() {
    let (tile, h, bytes, raw) = rgb16(65535);
    for mask in [false, true] {
        let mut codec = Codec::new();
        assert!(codec.anticipate_plane());
        if mask {
            // Shorter than RGBA, but held in a full-size allocation.
            codec.mask(&vec![3893; PIXELS]).unwrap();
        } else {
            codec.pixels(&tile).unwrap();
            codec.source[0] ^= 1;
        }
        let candidate = codec.source.clone();
        let address = codec.source.as_ptr();
        codec.read(&mut &bytes[..], h).unwrap();
        let error = planned(&[DENY], || codec.decode(h)).unwrap_err();
        assert_eq!(error, SCRATCH_MEMORY);
        assert_eq!(codec.source.as_ptr(), address);
        assert_eq!(codec.source, candidate);
        assert_eq!(codec.packed, bytes[HEADER..]);
        planned(&[(BYTES, false)], || codec.decode(h)).unwrap();
        assert_eq!(codec.restored, raw);
        assert_eq!(codec.source, candidate);
        assert!(!codec.same());
        if !mask {
            codec.source[0] ^= 1;
            assert!(codec.same());
        }
    }
}

#[test]
fn corrupt_prior_payloads_never_pass_either_check_or_strand_the_only_capture() {
    let (tile, h, bytes, raw) = rgb16(65535);
    let mut codec = Codec::new();
    codec.restored = vec![97; PIXELS * 2];
    assert!(codec.anticipate_plane());
    let reserved = codec.source.as_ptr();
    let mut corrupt = bytes.clone();
    corrupt[HEADER + 1] ^= 1;
    codec.read(&mut &corrupt[..], h).unwrap();
    planned(&[], || {
        assert_eq!(codec.decode(h).unwrap_err(), BAD);
        assert_eq!(codec.source.as_ptr(), reserved);
        // Let the encoded check pass. Expansion must still fail on the
        // original decoded checksum, despite reusing a valid-sized slot.
        let changed = Header { encoded: crc32fast::hash(&corrupt[HEADER..]), ..h };
        corrupt[..HEADER].copy_from_slice(&changed.wire());
        codec.read(&mut &corrupt[..], changed).unwrap();
        assert_eq!(codec.decode(changed).unwrap_err(), BAD);
        assert_eq!(codec.restored.as_ptr(), reserved);
        assert!(codec.source.is_empty());
        codec.read(&mut &bytes[..], h).unwrap();
        codec.decode(h).unwrap();
        assert_eq!(codec.restored, raw);
        assert_eq!(codec.pixels(&tile).unwrap(), h.key);
        assert_eq!(codec.source.as_ptr(), reserved);
        assert_eq!(codec.source, raw);
    });
}

#[test]
fn raw_decode_exchanges_the_read_slots_without_touching_the_empty_capture() {
    let (_, compressed, _, raw) = rgb16(0);
    let h = Header {
        key: compressed.key, encoding: Encoding::Raw,
        encoded: compressed.key.checksum, length: BYTES,
    };
    let mut bytes = h.wire().to_vec();
    bytes.extend_from_slice(&raw);
    let mut codec = Codec::new();
    assert!(codec.anticipate_plane());
    let reserved = codec.source.as_ptr();
    codec.read(&mut &bytes[..], h).unwrap();
    let packed = codec.packed.as_ptr();
    planned(&[], || codec.decode(h)).unwrap();
    assert_eq!(codec.restored.as_ptr(), packed);
    assert_eq!(codec.restored, raw);
    assert_eq!(codec.source.as_ptr(), reserved);
    assert!(codec.source.is_empty());
}
