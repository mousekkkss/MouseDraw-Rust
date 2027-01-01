use super::*;

fn raster(kind: usize) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let (x, row) = (i % SIDE, i / SIDE);
        let y = if row < 16 { row } else { (13 * row + 5) % 16 };
        let band = if kind >= 3 { x * kind / SIDE } else { 0 };
        [
            (15_003 * band + y) as u16,
            (65_521 + x * 719 + y * 6_371) as u16,
            (x * 43 + y * 59) as u16,
            match kind {
                0 => 0,
                2 if x < 5 => 0,
                2 => (x * 131 + y * 19) as u16,
                _ => u16::MAX,
            },
        ]
    }).collect()
}

#[test]
fn inline_page_shrinks_without_growing_tile_or_external_records() {
    // Compare with the exact preceding enum, including RawPage niches.
    #[allow(dead_code)]
    enum Previous { Raw(RawPage), Rows(Box<Rows>), Solid(Box<Solid>), Dense(Box<Dense>) }
    #[allow(dead_code)]
    struct PreviousTile { storage: Previous, opaque: OnceLock<bool> }
    assert_eq!(size_of::<Storage>(), size_of::<Previous>());
    assert_eq!(size_of::<Tile>(), size_of::<PreviousTile>());
    assert!(size_of::<Ramp>() < size_of::<Dense>() + size_of::<runs::Ramps>());

    for kind in 0..=4 {
        let raw = raster(kind);
        let rows = Rows::pack(&raw).unwrap();
        let records = runs::Ramps::pack(&rows).unwrap();
        let old = size_of::<Dense>() + records.bytes();
        for page in [
            Tile::compact_samples(&raw, true).unwrap(),
            Tile::compact_mapped_samples(&raw).unwrap(),
            Tile::compact_transient_samples(&raw).unwrap(),
        ] {
            assert_eq!(page.restore_payload_bytes(), page.buffer_bytes());
            assert!(page.matches_pixels(&raw));
            if kind <= 2 {
                let Some(Storage::Ramp(p)) = page.storage() else { panic!("expected short gradient") };
                assert!(p.lines.is_inline());
                assert_eq!(p.lines.bytes(), size_of::<runs::Ramps>());
                assert_eq!(page.buffer_bytes(), size_of::<Ramp>());
                assert!(page.buffer_bytes() < old);
            } else {
                assert!(matches!(page.storage().unwrap(), Storage::Dense(_)));
                assert_eq!(page.buffer_bytes(), old);
                assert_eq!(page.pixels(), &raw);
                assert_eq!(page.buffer_bytes(), size_of::<Dense>() + BYTES);
            }
        }
        assert!(matches!(Tile::compact_samples(&raw, false).unwrap().storage().unwrap(), Storage::Rows(_)));
    }
}

fn check_reads(page: &Tile, raw: &[Color]) {
    let before = page.buffer_bytes();
    assert!(page.packed_solid().is_none() && !page.is_empty());
    assert_eq!(page.is_opaque(), raw.iter().all(|p| p[3] == u16::MAX));
    let rows = Tile::compact_samples(raw, false).unwrap();
    let flat = Tile::from_pixels(raw.to_vec()).unwrap();
    assert!(page.same_pixels(&rows) && flat.same_pixels(page));
    assert!(page.matches_pixels(raw));
    assert_eq!(&*page.read_pixels(), raw);
    assert_eq!(&*page.read_rows(101..126), &raw[101 * SIDE..126 * SIDE]);
    let mut full = vec![CLEAR; PIXELS];
    page.copy_pixels(&mut full);
    assert_eq!(full, raw);
    let mut cross = [CLEAR; SIDE + 13];
    assert_eq!(page.scan(SIDE - 1, &mut cross), &raw[SIDE - 1..2 * SIDE + 12]);
    assert!(page.scan(PIXELS, &mut []).is_empty());
    assert!(page.span(PIXELS, 0).is_empty());
    let mut rectangle = Vec::new();
    for (x, y) in [(0..EDGE, 5..72), (3..19, 8..9), (2..11, 0..80)] {
        let region = page.rectangle(x.clone(), y.clone(), &mut rectangle);
        for (line, row) in region.chunks(x.len()).zip(y) {
            let start = row as usize * SIDE + x.start as usize;
            assert_eq!(line, &raw[start..start + x.len()]);
        }
    }
    let mut mask = Vec::new();
    let mut scratch = [CLEAR; SIDE];
    let mut alpha = [0; SIDE - 1];
    let columns = [127u8, 4, 5, 0, 4, 91, 12, 1];
    for y in 0..SIDE {
        let start = y * SIDE;
        let get = page.sample_row(y, &columns, &mut scratch);
        for (i, &x) in columns.iter().enumerate() {
            assert_eq!(get(i), raw[start + usize::from(x)]);
        }
        page.copy_alpha_span(start + 1, &mut alpha);
        let read = page.alpha_reader(start, SIDE, &mut mask);
        for x in 0..SIDE {
            assert_eq!(page.pixel(start + x), raw[start + x]);
            assert_eq!(read(x), raw[start + x][3]);
            if x > 0 { assert_eq!(alpha[x - 1], raw[start + x][3]); }
        }
    }
    let mut grid = [[7; 4]; 28];
    page.copy_grid(&columns, &[124, 0, 124], 10, &mut grid);
    for (line, y) in grid.chunks(10).zip([124, 0, 124]) {
        for (i, &x) in columns.iter().enumerate() {
            assert_eq!(line[i], raw[y * SIDE + usize::from(x)]);
        }
        assert!(line[columns.len()..].iter().all(|&p| p == [7; 4]));
    }
    assert_eq!(page.buffer_bytes(), before);
    assert_eq!(page.restore_payload_bytes(), before);
}

#[test]
fn inline_reads_stay_cold_and_explicit_promotion_is_charged_once_and_reused() {
    for kind in 0..=2 {
        let mut raw = raster(kind);
        let mut page = Tile::compact_samples(&raw, true).unwrap();
        check_reads(&page, &raw);
        assert!(page.contiguous_pixels().is_none());
        let before = page.buffer_bytes();
        assert_eq!(page.span(SIDE - 2, 7), &raw[SIDE - 2..SIDE + 5]);
        assert_eq!(page.buffer_bytes(), before + BYTES);
        assert!(matches!(page.read_pixels(), Cow::Borrowed(_)));
        check_reads(&page, &raw);
        let data = page.pixels().as_ptr();
        let writable = page.writable();
        assert_eq!(writable.as_ptr(), data);
        writable[PIXELS - 1][3] ^= 1;
        raw[PIXELS - 1][3] ^= 1;
        assert_eq!(page.buffer_bytes(), BYTES);
        assert!(!page.is_opaque());
        assert!(page.matches_pixels(&raw));
    }
}

#[test]
fn original_witness_survives_cold_scans_but_neither_shared_nor_unique_writes() {
    let raw = raster(2);
    let original = Arc::new(Tile::from_pixels(raw.clone()).unwrap());
    let witness = Arc::downgrade(&original);
    let mut base = Tiles::default();
    base.set([0, 0], Some(original));
    let (_, compact, saved) = base.compact_portion([0, 0], || Ok(())).unwrap();
    let mut current = compact.unwrap();
    assert_eq!(saved, BYTES - size_of::<Ramp>());
    drop(base);
    assert!(witness.upgrade().is_none());
    let page = current.tile([0, 0]).unwrap();
    assert!(page.matches_storage(&witness));
    let mut line = [CLEAR; SIDE + 2];
    current.copy_row_into(0, 63, &mut line);
    assert_eq!(&line[..SIDE], &raw[63 * SIDE..64 * SIDE]);
    assert_eq!(&line[SIDE..], &[CLEAR; 2]);
    assert!(page.contiguous_pixels().is_none());
    let mut pen = current.clone();
    pen.transient_row(3, 63, EDGE, CLEAR, true).unwrap()[0][0] ^= 1;
    assert!(!pen.tile([0, 0]).unwrap().matches_storage(&witness));
    assert_ne!(pen.pixel(3, 63), raw[63 * SIDE + 3]);
    assert!(page.contiguous_pixels().is_none() && page.matches_pixels(&raw));
    drop(pen);
    let mut retained = current.clone();
    current.row_mut(3, 63, EDGE)[0][1] ^= 1;
    assert!(!current.tile([0, 0]).unwrap().matches_storage(&witness));
    let old = retained.tile([0, 0]).unwrap();
    assert!(old.matches_storage(&witness) && old.matches_pixels(&raw));
    assert!(old.contiguous_pixels().is_none());
    assert!(!old.same_pixels(current.tile([0, 0]).unwrap()));
    retained.row_mut(4, 63, EDGE)[0][1] ^= 1;
    assert!(!retained.tile([0, 0]).unwrap().matches_storage(&witness));
    assert_eq!(retained.pixel(3, 63), raw[63 * SIDE + 3]);
    assert_eq!(current.pixel(4, 63), raw[63 * SIDE + 4]);
}

#[test]
fn concurrent_promotion_and_scans_observe_one_complete_immutable_view() {
    let raw = raster(2);
    let page = Tile::compact_samples(&raw, true).unwrap();
    let gate = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        let other = scope.spawn(|| {
            gate.wait();
            page.pixels()
        });
        gate.wait();
        let mut row = [CLEAR; SIDE];
        for y in 0..SIDE {
            assert_eq!(page.scan(y * SIDE, &mut row), &raw[y * SIDE..(y + 1) * SIDE]);
        }
        let first = page.pixels();
        assert!(std::ptr::eq(first, other.join().unwrap()));
        assert_eq!(first, &raw);
    });
    assert_eq!(page.buffer_bytes(), size_of::<Ramp>() + BYTES);
}
