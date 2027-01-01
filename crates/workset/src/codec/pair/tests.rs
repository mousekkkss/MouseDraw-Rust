use super::*;
use super::super::{Codec, Encoding, HEADER, Header, Key, Kind, SIDE, Tile, predict};

fn samples(x: usize, y: usize, glaze: bool) -> Vec<[u16; 4]> {
    let mut seed = 391557u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as u16
    };
    (0..PIXELS).map(|i| {
        let mut p = [8191, 4309, 9781, 0];
        p[x] = next();
        p[y] = next();
        if glaze {
            if i % 11 == 0 { return [0; 4]; }
            p[3] |= 1;
        } else if i % 53 == 0 {
            p[3] = 0;
        }
        p
    }).collect()
}

fn capture(data: Vec<[u16; 4]>) -> (Codec, Key) {
    let mut codec = Codec::new();
    let key = codec.pixels(&Tile::from_pixels(data).unwrap()).unwrap();
    (codec, key)
}

fn checked_read(codec: &mut Codec, h: Header) {
    let expected = codec.source.clone();
    let mut file = h.wire().to_vec();
    file.extend_from_slice(codec.payload(h));
    assert_eq!(file.len() as u64, h.bytes());
    codec.begin_validation();
    let mut cut = &file[..file.len() - 1];
    assert!(codec.read(&mut cut, h).is_err());
    let mut input = &file[..];
    codec.read(&mut input, h).unwrap();
    assert!(input.is_empty());
    codec.decode(h).unwrap();
    assert!(codec.restored == expected);
}

#[test]
fn all_pairs_preserve_every_word_and_reject_a_late_third_lane() {
    for (x, y, mask) in [
        (0, 1, RG), (0, 2, RB), (1, 2, GB), (0, 3, RA), (1, 3, GA), (2, 3, BA),
        (0, 3, R_CLEAR), (1, 3, G_CLEAR), (2, 3, B_CLEAR),
    ] {
        let glaze = mask & GLAZE != 0;
        let mut data = samples(x, y, glaze);
        let (mut codec, key) = capture(data.clone());
        let h = codec.compress(key, false).unwrap();
        assert_eq!(h.encoding, Encoding::Pair16);
        assert_eq!(h.bytes(), (SIZE + HEADER) as u64);
        assert_eq!(codec.payload(h)[BODY + 4], mask);
        let proof = codec.proof(h).unwrap();
        checked_read(&mut codec, h);
        codec.verify_live(h, &proof).unwrap();
        assert!(codec.tile(true, false).unwrap().matches_pixels(&data));
        assert!(codec.tile(true, true).unwrap().matches_pixels(&data));
        if glaze {
            data[PIXELS - 1] = [8191, 4309, 9781, 0];
        } else {
            let fixed = (0..3).find(|&k| k != x && k != y).unwrap();
            data[PIXELS - 1][fixed] ^= 1;
        }
        let (bad, _) = capture(data);
        let before = codec.packed.clone();
        assert!(!pack(&bad.source, &mut codec.packed));
        assert!(codec.packed == before);
    }
}

#[test]
fn pair_structure_and_both_checksums_reject_damage() {
    let (mut codec, key) = capture(samples(1, 3, true));
    let h = codec.compress(key, false).unwrap();
    assert_eq!(h.encoding, Encoding::Pair16);
    let proof = codec.proof(h).unwrap();
    let mut encoded = vec![0];
    encoded.extend_from_slice(codec.payload(h));
    let mut out = vec![0; BYTES + 1];
    expand(&encoded[1..], &mut out[1..]).unwrap();
    assert!(out[1..] == codec.source[..]);
    assert!(expand(&encoded[..], &mut out[1..]).is_err());
    assert!(expand(&encoded[2..], &mut out[1..]).is_err());
    assert!(expand(&encoded[1..], &mut out[2..]).is_err());
    codec.packed.truncate(SIZE);
    for i in [4, 6, BODY - 1, BODY, BODY + 3] {
        codec.packed[i] ^= 1;
        assert!(codec.decode(h).is_err());
        let mut forged = h;
        forged.encoded = crc32fast::hash(&codec.packed);
        assert!(codec.verify_live(forged, &proof).is_err());
        assert!(codec.decode(forged).is_err());
        codec.packed[i] ^= 1;
    }
    // A nonzero color next to an implicit clear alpha must not disappear,
    // even if an encoded checksum were recomputed over that invalid stream.
    codec.packed[0] = 1;
    assert!(expand(&codec.packed, &mut out[1..]).is_err());
    codec.packed[0] = 0;
    for invalid in [0, 1, 7, 15, RG | GLAZE, 255] {
        codec.packed[BODY + 4] = invalid;
        assert!(expand(&codec.packed, &mut out[1..]).is_err());
    }
}

fn smooth(i: usize) -> [u16; 4] {
    let x = (i % SIDE) as u16;
    let y = (i / SIDE) as u16;
    [37, 403, x * 9 + y * 3, x * 31 + y * 17]
}

#[test]
fn smaller_existing_encodings_keep_priority() {
    let (mut codec, key) = capture((0..PIXELS).map(smooth).collect());
    let h = codec.compress(key, true).unwrap();
    if cfg!(target_endian = "little") {
        assert_eq!(h.encoding, Encoding::Predict);
        assert!(h.length < SIZE);
    }
    checked_read(&mut codec, h);
    let (mut codec, key) = capture((0..PIXELS).map(|i| smooth(i % SIDE)).collect());
    let h = codec.compress(key, false).unwrap();
    assert_eq!(h.encoding, Encoding::Snappy);
    assert!(h.length < SIZE);
    checked_read(&mut codec, h);
}

#[cfg(target_endian = "little")]
#[test]
fn prediction_bound_never_discards_a_smaller_stream_or_changes_its_bytes() {
    let mut smaller = 0;
    let mut skipped = 0;
    for glaze in [false, true] {
        for noisy_groups in 0..=16 {
            let mut data = samples(2, 3, glaze);
            for (i, p) in data.iter_mut().enumerate() {
                if i / 16 % 16 >= noisy_groups && (!glaze || i % 11 != 0) {
                    p[2] = (i as u16).wrapping_mul(3);
                    p[3] = (i as u16).wrapping_mul(7) | 1;
                }
            }
            let (codec, _) = capture(data);
            let mut pairs = Vec::new();
            assert!(pack(&codec.source, &mut pairs));
            let mut original = Vec::new();
            let mut bounded = Vec::new();
            let n = predict::pack(&codec.source, &mut original, BYTES, None);
            let m = predict::pack(&codec.source, &mut bounded, BYTES, Some(&pairs));
            assert_eq!(m, n.filter(|&len| len < SIZE));
            if let Some(len) = m {
                assert!(bounded[..len] == original[..len]);
                smaller += 1;
            } else if n.is_some() && bounded.is_empty() {
                skipped += 1;
            }
        }
    }
    assert!(smaller > 0 && skipped > 0);
}

#[test]
fn refused_snappy_workspace_keeps_exact_alternatives_or_the_original_bytes() {
    // Request a capacity which Vec always rejects before invoking an
    // allocator. This exercises the real failed-reservation branch.
    use Encoding::*;
    let noise: Vec<_> = samples(0, 1, false).into_iter().enumerate().map(|(i, [r, g, ..])| {
        [r, g, i as u16, r ^ g]
    }).collect();
    for (want, pixels) in [
        (Pair16, samples(0, 3, false)),
        (Pair16, samples(1, 2, false)),
        (Pair16, samples(2, 3, true)),
        (Rgb16, noise.iter().map(|&[r, g, b, _]| [r, g, b, 11]).collect()),
        (Rgba8, noise.iter().map(|p| p.map(|v| (v & 255) * 257)).collect()),
        (Tint16, (0..PIXELS).map(|i| [801, 97, 31, i as u16]).collect()),
        (Solid, vec![[0, 11, 0, 0]; PIXELS]),
        (Raw, noise),
    ] {
        let (mut codec, key) = capture(pixels);
        let h = codec.compress_with(key, false, usize::MAX).unwrap();
        assert_eq!(h.encoding, want);
        let capacity = codec.reserved();
        checked_read(&mut codec, h);
        if want == Raw {
            assert_eq!(codec.reserved(), capacity);
            assert_eq!(codec.packed.capacity(), 0);
        }
    }
    let (mut codec, key) = capture((0..PIXELS).map(smooth).collect());
    let h = codec.compress_with(key, true, usize::MAX).unwrap();
    if cfg!(target_endian = "little") {
        assert_eq!(h.encoding, Predict);
        let capacity = codec.reserved();
        checked_read(&mut codec, h);
        assert!(codec.reserved() <= capacity);
    } else {
        checked_read(&mut codec, h);
    }
    let mut codec = Codec::new();
    let mask: Vec<u16> = (0..PIXELS as u16).collect();
    let key = codec.mask(&mask).unwrap();
    let h = codec.compress_with(key, true, usize::MAX).unwrap();
    assert_eq!(h.key.kind, Kind::Selection);
    assert_eq!(h.encoding, Raw);
    checked_read(&mut codec, h);
    assert_eq!(codec.selection().unwrap(), mask);
}
