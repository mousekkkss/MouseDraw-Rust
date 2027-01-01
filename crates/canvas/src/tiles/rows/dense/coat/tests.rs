use super::*;
use crate::{rgba8, rgba16};

mod coverage;

type Table = [Option<CoatBlock>; COUNT];
const KEY: Coord = [0, 0];
fn page(image: &Tiles) -> &Arc<Tile> { image.tile(KEY).unwrap() }

thread_local! {
    static AFTER_LIFT_PROBE: std::cell::Cell<Option<fn(&Tile)>> = const { std::cell::Cell::new(None) };
}

// Force a held reader to win immediately after the resolver observed a
// live coat. No sleeps, shared test state or production synchronization.
pub(super) fn after_lift_probe(tile: &Tile) {
    if let Some(action) = AFTER_LIFT_PROBE.replace(None) {
        std::thread::scope(|s| { s.spawn(move || action(tile)); });
    }
}

fn table(ids: &[usize]) -> Table {
    std::array::from_fn(|n| {
        if !ids.contains(&n) { return None; }
        let colors: Vec<Color> = (0..BLOCK * BLOCK).map(|i| {
            let p = (i * COUNT + n) as u16;
            [p, !p, p.rotate_left(7), if i % 7 == 0 { 0 } else { 2001 + p }]
        }).collect();
        let peaks = (n % 2 == 0).then(|| vec![65535; BLOCK * BLOCK].into_boxed_slice());
        Some(CoatBlock::new(colors.into_boxed_slice(), peaks, 53001).unwrap())
    })
}

fn expected(base: &[Color], blocks: &Table) -> Vec<Color> {
    let mut data = base.to_vec();
    for (i, part) in blocks.iter().enumerate() {
        let Some(block) = part else { continue; };
        for y in 0..32 {
            for x in 0..32 {
                let at = (i / 4 * 32 + y) * SIDE + i % 4 * 32 + x;
                data[at] = block.pixel(y * 32 + x, base[at]);
            }
        }
    }
    data
}

fn verify(p: &Tile, pixels: &[Color]) {
    assert_eq!(p.is_opaque(), pixels.iter().all(|c| c[3] == 65535));
    assert_eq!(p.is_empty(), pixels.iter().all(|c| *c == CLEAR));
    assert!(p.matches_pixels(pixels));
    let mut buf = vec![CLEAR; PIXELS];
    p.copy_pixels(&mut buf);
    assert_eq!(buf, pixels);
    assert!(p.same_pixels(&Tile::from_pixels(buf).unwrap()));
    let xs = [97, 0, 127, 31, 64, 32, 31];
    let ys = [127, 31, 32, 0, 62, 98];
    let mut dst = [CLEAR; 54];
    p.copy_grid(&xs, &ys, 9, &mut dst);
    for (r, &y) in ys.iter().enumerate() {
        let mut row = [CLEAR; SIDE];
        let fetch = p.sample_row(y as usize, &xs, &mut row);
        let mut alpha = [0; SIDE];
        p.copy_alpha_span(y as usize * SIDE, &mut alpha);
        for (c, &x) in xs.iter().enumerate() {
            let i = y as usize * SIDE + x as usize;
            assert_eq!(dst[r * 9 + c], pixels[i]);
            assert_eq!(p.pixel(i), pixels[i]);
            assert_eq!(fetch(c), pixels[i]);
            assert_eq!(alpha[x as usize], pixels[i][3]);
        }
        assert_eq!(dst[r * 9 + 7], CLEAR);
    }
    assert_eq!(p.read_rows(30..36).as_ref(), &pixels[30 * SIDE..36 * SIDE]);
}

#[test]
fn only_a_private_prefix_can_release_its_display_references() {
    let base = Tiles::default();
    let mut image = base.clone();
    let first = table(&[0, 1, 5]);
    assert!(image.publish_coat(&base, KEY, first.clone()));
    let before = expected(&vec![CLEAR; PIXELS], &first);
    let held = image.clone();
    image.retire_private_coat(KEY);
    assert!(page(&image).matches_pixels(&before));
    assert!(Arc::ptr_eq(page(&held), page(&image)));
    let handle = page(&image).clone();
    drop(held);
    image.retire_private_coat(KEY);
    assert!(handle.matches_pixels(&before));
    let n = handle.buffer_bytes();
    drop(handle);
    image.retire_private_coat(KEY);
    assert!(page(&image).buffer_bytes() < n);
    let next = table(&[0, 1, 5, 11]);
    assert!(image.publish_coat(&base, KEY, next.clone()));
    verify(page(&image), &expected(&vec![CLEAR; PIXELS], &next));
}

#[test]
fn supersedes_previous_table_and_preserves_cold_baseline_snapshots_and_usage() {
    let pixels: Vec<Color> = (0..PIXELS).map(|i| {
        let v = (i % (3 * SIDE)) as u16;
        [v, v.rotate_left(5), !v, if v % 4 == 0 { 0 } else { 65535 }]
    }).collect();
    let mut base = Tiles::default();
    let packed = Tile::from_pixels(pixels.clone()).unwrap().compact_rows().unwrap();
    base.set(KEY, Some(Arc::new(packed)));
    let mut live = base.clone();
    let a = table(&[0, 3, 5, 6, 7, 12, 15]);
    let first = expected(&pixels, &a);
    let bytes = page(&base).buffer_bytes() + size_of::<Dense>() + size_of::<Table>()
        + a.iter().flatten().map(CoatBlock::bytes).sum::<usize>();
    assert!(live.publish_coat(&base, KEY, a));
    let held = live.clone();
    assert_eq!(page(&held).buffer_bytes(), bytes);
    verify(page(&held), &first);
    let token = Arc::downgrade(page(&held));
    assert!(!live.publish_coat(&held, KEY, table(&[3])));
    assert!(page(&live).matches_storage(&token));
    let b = table(&[1, 8, 9, 14]);
    let second = expected(&pixels, &b);
    assert!(live.publish_coat(&base, KEY, b));
    assert!(!page(&live).matches_storage(&token));
    verify(page(&live), &second);
    assert!(page(&live).contiguous_pixels().is_none());
    assert_eq!(page(&live).pixel(1), pixels[1]);
    assert!(live.resolve_coats(&BTreeSet::from([[7, 9]]), None));
    assert!(page(&live).has_coat());
    assert!(live.resolve_coats(&BTreeSet::from([KEY]), None));
    assert!(!page(&live).has_coat());
    verify(page(&live), &second);
    verify(page(&held), &first);
    assert!(page(&base).matches_pixels(&pixels));
    assert!(page(&held).contiguous_pixels().is_none());
    assert!(page(&base).contiguous_pixels().is_none());
}

#[test]
fn blank_and_opaque_pages_support_detached_writes_and_concurrent_promotion() {
    for color in [CLEAR, [1517, 14, 33001, 65535]] {
        let pixels = vec![color; PIXELS];
        let mut base = Tiles::default();
        if color != CLEAR {
            base.set(KEY, Some(Arc::new(Tile::compact_samples(&pixels, true).unwrap())));
        }
        let table = table(&[0, 1, 4, 5, 9, 15]);
        let values = expected(&pixels, &table);
        let mut live = base.clone();
        assert!(live.publish_coat(&base, KEY, table));
        let held = live.clone();
        let p = page(&held);
        verify(p, &values);
        let mut cloned = p.as_ref().clone();
        cloned.writable()[30] = [17; 4];
        assert_eq!(p.pixel(30), values[30]);
        live.transient_row(33, 4, EDGE, CLEAR, true).unwrap()[0] = [9; 4];
        assert_eq!(live.pixel(33, 4), [9; 4]);
        assert!(!page(&live).has_coat() && p.has_coat());
        std::thread::scope(|s| {
            s.spawn(|| assert_eq!(p.pixels(), values.as_slice()));
            s.spawn(|| verify(p, &values));
            s.spawn(|| assert_eq!(p.row(7), &values[7 * SIDE..8 * SIDE]));
        });
        let mut finalized = held.clone();
        assert!(finalized.resolve_coats(&BTreeSet::from([KEY]), None));
        assert!(!p.has_coat() && Arc::ptr_eq(p, page(&finalized)));
        assert_eq!(p.buffer_bytes(), size_of::<Dense>() + BYTES);
        verify(p, &values);
    }
}

#[test]
fn finished_color_edges_bound_extra_packing_and_keep_the_previous_frame() {
    let base = Tiles::default();
    let blocks = table(&[0, 1, 4, 5, 8, 9]);
    let pixels = expected(&vec![CLEAR; PIXELS], &blocks);
    let restored = Tile::compact_samples(&pixels, true).unwrap();
    assert!(restored.buffer_bytes() > BYTES / 4 && restored.buffer_bytes() <= 3 * BYTES / 4);
    let mut live = base.clone();
    let dirty = (0..48).map(|x| [x, 0]).collect::<BTreeSet<_>>();
    for &key in &dirty { assert!(live.publish_coat(&base, key, blocks.clone())); }
    let held = live.clone();
    assert!(!multiply::Multiply::accepts(page(&held)));
    assert!(live.resolve_coats(&dirty, Some([48 * EDGE, EDGE])));
    for key in dirty {
        let old = held.tile(key).unwrap();
        let new = live.tile(key).unwrap();
        assert!(old.has_coat() && !new.has_coat());
        assert!(old.matches_pixels(&pixels) && new.matches_pixels(&pixels));
        assert_eq!(new.buffer_bytes(), if key[0] < 32 { restored.buffer_bytes() } else { BYTES });
    }
    assert!(page(&held).contiguous_pixels().is_none());
    drop(held);
    assert!(page(&live).matches_pixels(&pixels));
}

#[test]
fn color_edge_packing_skips_byte_small_and_incomplete_tiles() {
    let base = Tiles::default();
    let blocks = table(&[0, 1, 4, 5, 8, 9]);
    let pixels = expected(&vec![CLEAR; PIXELS], &blocks);
    for (count, size) in [
        (48, None), (47, Some([EDGE, EDGE])),
        (48, Some([EDGE - 1, EDGE])), (48, Some([EDGE, EDGE - 1])),
    ] {
        let dirty = (0..count).map(|x| [x, 0]).collect::<BTreeSet<_>>();
        let mut live = base.clone();
        assert!(live.publish_coat(&base, KEY, blocks.clone()));
        assert!(live.resolve_coats(&dirty, size));
        assert!(matches!(page(&live).storage(), Some(Storage::Raw(_))));
        assert!(page(&live).matches_pixels(&pixels));
    }
}

#[test]
fn fragmented_finish_retries_each_allocation_without_mutating_held_previews() {
    let pixels: Vec<Color> = (0..PIXELS).map(|i| {
        let v = i as u16;
        [v, !v, v.rotate_left(3), if i % 11 == 0 { 0 } else { 39001 }]
    }).collect();
    let mut base = Tiles::default();
    base.set(KEY, Some(Arc::new(Tile::from_pixels(pixels.clone()).unwrap())));
    let blocks = table(&[1, 6, 11, 13]);
    let values = expected(&pixels, &blocks);
    let dirty = BTreeSet::from([KEY]);
    let mut image = base.clone();
    assert!(image.publish_coat(&base, KEY, blocks));
    let frozen = image.clone();
    for fail in 0..=32 {
        Tile::with_fragmented_ink(fail, || assert!(!image.resolve_coats(&dirty, None)));
        assert!(Arc::ptr_eq(page(&frozen), page(&image)));
        assert!(page(&image).matches_pixels(&values));
    }
    Tile::with_fragmented_ink(usize::MAX, || assert!(image.resolve_coats(&dirty, None)));
    assert!(page(&image).has_ink_strips() && !page(&image).has_coat());
    verify(page(&image), &values);
    assert_eq!(image.quantize_visible::<true>([105, 88], &dirty), Some(false));
    let rounded: Vec<_> = values.iter().enumerate().map(|(i, &p)| {
        if i % SIDE < 105 && i / SIDE < 88 { rgba16(rgba8(p)) } else { p }
    }).collect();
    verify(page(&image), &rounded);
    verify(page(&frozen), &values);
    assert!(page(&base).matches_pixels(&pixels));
}

#[test]
fn interior_lift_releases_registers_once_for_the_frame_and_the_editor() {
    let background = (0..PIXELS).map(|i| {
        let n = i as u16;
        [n, !n, n.rotate_left(5), if i % 5 == 0 { 0 } else { 43817 }]
    }).collect::<Vec<Color>>();
    let mut base = Tiles::default();
    base.set(KEY, Some(Arc::new(Tile::from_pixels(background.clone()).unwrap())));
    let weak = Arc::downgrade(page(&base));
    let registers = table(&(0..COUNT).collect::<Vec<_>>());
    let pixels = expected(&background, &registers);
    let mut image = base.clone();
    assert!(image.publish_coat(&base, KEY, registers));
    drop(base);
    assert!(weak.upgrade().is_some());
    let frame = image.clone();
    let before = page(&frame).buffer_bytes();
    let dirty = (0..48).map(|x| [x, 0]).collect();
    std::thread::scope(|scope| {
        for _ in 0..3 { scope.spawn(|| verify(page(&frame), &pixels)); }
        assert!(image.resolve_coats(&dirty, Some([48 * EDGE, EDGE])));
    });
    assert!(Arc::ptr_eq(page(&frame), page(&image)));
    assert!(weak.upgrade().is_none());
    assert!(page(&image).buffer_bytes() < before);
    assert!(multiply::Multiply::accepts(page(&image)));
    assert!(!page(&frame).has_coat());
    let pointer = page(&frame).contiguous_pixels().unwrap().as_ptr();
    verify(page(&image), &pixels);

    let tint = [291, 11193, 50032];
    let mut output = image.clone();
    let weight = [1, 29919, 65535, 32768];
    assert!(output.write_multiply(&image, 0, 0, tint, &weight));
    let mut result = pixels.clone();
    for (p, w) in result.iter_mut().zip(weight) {
        *p = mousedraw_ink::blend::blend(*p, [291, 11193, 50032, w],
            65535, mousedraw_ink::blend::Blend::Multiply);
    }
    let Some(Storage::Dense(data)) = page(&output).storage() else { unreachable!() };
    assert!(!data.absorb_multiply());
    assert!(!multiply::Multiply::accepts(page(&output)));
    verify(page(&frame), &pixels);
    verify(page(&output), &result);
    drop((frame, image));
    assert!(data.absorb_multiply());
    assert_eq!(page(&output).contiguous_pixels().unwrap().as_ptr(), pointer);
    verify(page(&output), &result);
}

#[test]
fn refused_interior_promotion_leaves_the_exact_preview_available() {
    let base = Tiles::default();
    let registers = table(&(0..COUNT).collect::<Vec<_>>());
    let pixels = expected(&vec![CLEAR; PIXELS], &registers);
    let mut image = Tiles::default();
    assert!(image.publish_coat(&base, KEY, registers));
    let frame = image.clone();
    Tile::with_fragmented_ink(0, || {
        assert!(!page(&frame).seal_visible_coat());
    });
    assert!(page(&frame).has_coat());
    verify(page(&frame), &pixels);
    std::thread::scope(|s| {
        s.spawn(|| { assert_eq!(page(&frame).pixels(), pixels.as_slice()); });
        s.spawn(|| { let _ = page(&image).seal_visible_coat(); });
    });
    assert!(!page(&frame).has_coat());
    verify(page(&frame), &pixels);
    image.row_mut(0, 0, EDGE)[0] = [45223, 1, 621, 0];
    assert_ne!(image.pixel(0, 0), frame.pixel(0, 0));
    verify(page(&frame), &pixels);
}

#[test]
fn lift_rechecks_a_winning_promotion_or_seal_before_detaching() {
    const RGB: [u16; 3] = [129, 3799, 60013];
    fn promote(tile: &Tile) { assert_eq!(tile.pixels().len(), PIXELS); }
    fn seal(tile: &Tile) { assert!(tile.seal_ink_coat(RGB)); }
    let colors = (0..BLOCK * BLOCK).map(|i| {
        [RGB[0], RGB[1], RGB[2], (i as u16).wrapping_mul(1703)]
    }).collect::<Vec<_>>();
    let block = CoatBlock::new(colors.into_boxed_slice(), None, 51773).unwrap();
    let blocks = std::array::from_fn(|_| Some(block.clone()));
    let words = expected(&vec![CLEAR; PIXELS], &blocks);
    let base = Tiles::default();
    for (full, tint, area) in [
        (true, None, 48), (true, Some(RGB), 1), (false, Some(RGB), 48),
    ] {
        let dirty = (0..area).map(|x| [x, 0]).collect();
        let size = [area * EDGE, EDGE];
        let mut image = Tiles::default();
        assert!(image.publish_coat(&base, KEY, blocks.clone()));
        let frame = image.clone();
        let token = Arc::downgrade(page(&frame));
        AFTER_LIFT_PROBE.set(Some(if full { promote } else { seal }));
        // Neither a second full page nor even a strip directory is
        // available on this thread. The held reader has already resolved it.
        Tile::with_fragmented_ink(0, || {
            assert!(image.resolve_display(&dirty, Some(size), tint));
            assert!(Tile::reserve_test_slot().is_none());
        });
        assert!(AFTER_LIFT_PROBE.get().is_none());
        assert!(image.same(&frame));
        let p = page(&image);
        assert!(Arc::ptr_eq(p, page(&frame)));
        assert!(p.matches_storage(&token));
        assert!(!p.has_coat());
        assert_eq!(p.contiguous_pixels().is_some(), full);
        verify(p, &words);
        image.row_mut(0, 0, EDGE)[0] = [217; 4];
        assert_ne!(image.pixel(0, 0), frame.pixel(0, 0));
        verify(page(&frame), &words);
    }
}
