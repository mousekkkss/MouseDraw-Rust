use super::*;

fn record(codec: &Codec, header: Header) -> Vec<u8> {
    let mut bytes = header.wire().to_vec();
    bytes.extend_from_slice(codec.payload(header));
    bytes
}

#[test]
fn solid_checkout_reuses_its_only_page_for_pixels_and_masks() {
    let tile = Tile::from_pixels(vec![[739, 17, 62593, 0]; PIXELS]).unwrap();
    let alpha = vec![3811; PIXELS];
    for kind in [Kind::Rgba, Kind::Selection] {
        let capture = |codec: &mut Codec| match kind {
            Kind::Rgba => codec.pixels(&tile),
            Kind::Selection => codec.mask(&alpha),
        };
        let mut codec = Codec::new();
        let key = capture(&mut codec).unwrap();
        let header = codec.compress(key, true).unwrap();
        assert_eq!(header.encoding, Encoding::Solid);
        let bytes = record(&codec, header);
        codec.begin_validation();
        codec.read(&mut &bytes[..], header).unwrap();
        codec.decode(header).unwrap();
        let capacity = codec.reset_buffers();
        assert!(capacity < 2 * kind.length());
        assert_eq!(capture(&mut codec).unwrap(), key);
        assert_eq!(codec.reserved(), capacity);
    }
}

#[test]
fn proof_and_collision_checks_leave_the_captured_source_intact() {
    let tile = Tile::from_pixels(vec![[1, 2, 333, 0]; PIXELS]).unwrap();
    let mut original = Codec::new();
    let key = original.pixels(&tile).unwrap();
    let header = original.compress(key, false).unwrap();
    let bytes = record(&original, header);
    let proof = original.proof(header).unwrap();
    for small in [0, header.length] {
        let mut codec = Codec::new();
        codec.source = original.source.clone();
        codec.source[BYTES - 1] ^= 1;
        codec.packed = Vec::with_capacity(BYTES);
        codec.restored = Vec::with_capacity(small);
        let before = codec.reserved();
        codec.read(&mut &bytes[..], header).unwrap();
        codec.verify_live(header, &proof).unwrap();
        assert_eq!(codec.reserved(), before);
        codec.decode(header).unwrap();
        codec.verify_live(header, &proof).unwrap();
        assert_eq!(codec.restored, original.source);
        assert!(!codec.same());
        codec.source[BYTES - 1] ^= 1;
        assert!(codec.same());
        assert!(codec.reserved() <= before + header.length - small);
    }
}

#[test]
fn raw_read_returns_the_large_output_slot_to_the_compressor() {
    let mut words = vec![[439, 3, 0, 1]; PIXELS];
    words[17][3] = 187;
    let tile = Tile::from_pixels(words).unwrap();
    let mut original = Codec::new();
    let key = original.pixels(&tile).unwrap();
    let header = Header { key, encoding: Encoding::Raw, encoded: key.checksum, length: BYTES };
    let bytes = record(&original, header);
    for captured in [true, false] {
        let mut codec = Codec::new();
        if captured { codec.pixels(&tile).unwrap(); }
        else { codec.restored = Vec::with_capacity(BYTES); }
        codec.packed = Vec::with_capacity(max_compress_len(BYTES));
        let before = codec.reserved();
        codec.read(&mut &bytes[..], header).unwrap();
        let mut bad = header;
        bad.key.checksum ^= 1;
        assert!(codec.decode(bad).is_err());
        codec.decode(header).unwrap();
        if captured { assert!(codec.same()); }
        else { assert_eq!(codec.pixels(&tile).unwrap(), key); }
        let compressed = codec.compress(key, false).unwrap();
        assert!(compressed.length < BYTES);
        assert_eq!(codec.reserved(), before);
    }
}

#[test]
fn cold_reads_get_the_two_largest_slots_and_validation_still_releases_the_third() {
    let mut codec = Codec::new();
    assert!(codec.capture_space(usize::MAX).is_err());
    assert_eq!(codec.reserved(), 0);
    codec.source = vec![1; BYTES];
    codec.packed = vec![2; max_compress_len(BYTES)];
    codec.restored = vec![3; PIXELS * 2];
    codec.reset_buffers();
    assert!(codec.restored.capacity() >= BYTES);
    assert!(codec.source.is_empty() && codec.restored.is_empty() && codec.packed.is_empty());
    codec.begin_validation();
    assert_eq!(codec.source.capacity(), 0);
    assert!(codec.reserved() <= 320 << 10);
}
