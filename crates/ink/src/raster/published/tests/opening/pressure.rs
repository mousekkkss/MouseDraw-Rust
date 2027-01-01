use super::*;
use crate::Dab;

mod bands;

pub(super) fn stamp() -> Dab {
    let mut pen = Stroke::new(material(), Tool::Brush, INK, 157);
    let mut dabs = Vec::new();
    pen.push_batch_into(&[down()], &mut Sheet::new(), &mut dabs);
    Dab { x: -975.25, y: 63.625, radius: 1024., angle: 0., ratio: 1., color: INK,
        break_before: false, ..dabs[0] }
}

pub(super) fn raster() -> Raster {
    Raster { memory: StrokeMemory::tracked(), opening_replay: true, ..Default::default() }
}

pub(super) fn extend(raster: &mut Raster, sheet: &mut Sheet, dab: Dab) {
    extend_with(raster, sheet, &material(), dab);
}

fn extend_with(raster: &mut Raster, sheet: &mut Sheet, b: &Brush, dab: Dab) {
    struct Clear;
    impl Drop for Clear { fn drop(&mut self) { DEFER_MOTION.set(false); } }
    let _reset = Clear;
    DEFER_MOTION.set(true);
    raster.coated_packet(sheet, b, INK, 157, &[dab], false);
}

pub(super) fn implicit(page: &Page) -> bool {
    matches!(&page.frozen, Some(Stored::Stamp { .. }))
}

#[test]
fn pressure_keeps_the_new_footprint_exact_through_cow_terminal_rows_and_a_stale_reader() {
    let down = stamp();
    for terminal in [false, true] {
        for flow in [0.000001, 0.41] {
            let mut a = raster();
            let mut b = raster();
            let mut gold = Sheet::new();
            let mut screen = Sheet::new();
            let b0 = material();
            a.coated_packet(&mut gold, &b0, INK, 157, &[down], false);
            b.coated_packet(&mut screen, &b0, INK, 157, &[down], false);
            assert!(b.opening_live.is_some() && !b.pages.is_empty() && b.pages.len() < 16);
            let n = b.pages.len();
            let ink = Dab { x: 73.625, angle: -0.75, mirror: [true, false],
                flow, ceiling: 0.94, ..down };
            a.coated_packet(&mut gold, &b0, INK, 157, &[ink], false);
            extend(&mut b, &mut screen, ink);
            assert_eq!(b.pages.len(), a.pages.len());
            let deferred = b.pages.values().filter(|p| implicit(p)).count();
            assert_eq!(deferred + n, b.pages.len());
            assert!(deferred > 0 && !b.memory.refused());
            assert!(screen.pixels == gold.pixels);
            let old = screen.table.clone();
            let before = screen.pixels.clone();
            for (key, page) in b.pages.iter().filter(|(_, v)| implicit(v)) {
                let mut clone = page.snapshot().unwrap();
                let blocked = StrokeMemory::tracked();
                blocked.refuse();
                assert!(clone.thaw(&blocked).is_none() && implicit(&clone));
                clone.thaw(&b.memory).unwrap();
                let (paint, peaks) = clone.channels();
                let (exact, ceilings) = a.pages[key].channels();
                assert!(paint == exact && peaks == ceilings, "pressure and raw ink must both survive");
            }
            let next = Dab { x: 120.25, y: 48., angle: 0.32,
                mirror: [false, true], flow: 0.77, ceiling: 0.28, ..down };
            a.coated_packet(&mut gold, &b0, INK, 157, &[next], terminal);
            b.coated_packet(&mut screen, &b0, INK, 157, &[next], terminal);
            assert!(!b.memory.refused() && gold.pixels == screen.pixels);
            if !terminal { assert!(!b.pages.values().any(implicit)); }
            drop(b);
            assert!(render(&screen.original, &old) == before);
        }
    }
}

#[test]
fn no_recipe_for_a_lifted_return_or_an_unqualified_tip() {
    let down = stamp();
    for dab in [Dab { x: 17., break_before: true, ..down },
                Dab { x: 117., radius: 475., ..down }] {
        let mut writer = raster();
        let mut screen = Sheet::new();
        writer.coated_packet(&mut screen, &material(), INK, 157, &[down], false);
        extend(&mut writer, &mut screen, dab);
        assert!(writer.pages.len() == 16 && !writer.pages.values().any(implicit));
        assert!(render(&screen.original, &screen.table) == screen.pixels);
    }
}

#[test]
fn expired_two_dab_view_does_not_pin_the_previous_footprint_or_double_composite_it() {
    for size in [2048., 3072., 4096.] {
        check_expired_two_dab_view(size);
    }
}

// The ordinary growth probe succeeds, but copying the visible movement
// could still exhaust the writer. Use a small crop with the same real
// two-frame lifetime and reject the first actual register copy.
#[test]
fn retained_motion_keeps_real_blocks_without_pinning_the_next_deposit() {
    use crate::raster::published::stamp::RETAINED_ROOM;
    struct Clear;
    impl Drop for Clear { fn drop(&mut self) { RETAINED_ROOM.set(None); } }
    let _clear = Clear;
    let b = material();
    let down = stamp();
    let second = Dab { x: 65., ceiling: 0.27, flow: 0.43, ..down };
    let third = Dab { x: 74., ceiling: 0.97, flow: 0.78, mirror: [true, false], ..down };
    let end = Dab { x: 92., y: 41., ceiling: 0.54, angle: 0.73, ..down };
    let mut gold = Sheet::new();
    let mut reference = Raster { memory: StrokeMemory::tracked(), ..Default::default() };
    let frames = [down, second, third, end].map(|mark| {
        reference.coated_packet(&mut gold, &b, INK, 157, &[mark], false);
        gold.pixels.clone()
    });
    for (room, lease, deny) in [
        (usize::MAX, false, 0), (usize::MAX, false, 1),
        (6 << 20, false, 1), (6 << 20, true, 1),
    ] {
        let mut t = raster();
        let mut screen = Sheet::new();
        t.coated_packet(&mut screen, &b, INK, 157, &[down], false);
        let n = t.pages.len();
        let first = screen.table.clone();
        assert!(n > 0 && screen.pixels == frames[0]);
        RETAINED_ROOM.set(Some(room));
        t.coated_packet(&mut screen, &b, INK, 157, &[second], false);
        RETAINED_ROOM.set(None);
        let motion = screen.table.clone();
        assert!(screen.pixels == frames[1] && t.pages.len() > n);
        assert!(!t.pages.values().any(implicit) && t.opening_live.is_none());
        let weak = room != usize::MAX;
        assert!(motion.iter().flatten().all(|block| block.lease_opening().is_some() == weak));
        let pinned = lease.then(|| motion.iter().flatten().next().unwrap().lease_opening().unwrap());
        let counts = copies(deny, || {
            t.coated_packet(&mut screen, &b, INK, 157, &[third], false);
        });
        if !weak && deny == 0 {
            assert!(counts[0] > 0 && counts[1] > 0);
        } else if lease || !weak {
            assert_eq!(counts, [1, 0]);
            assert!(t.memory.refused());
        } else {
            assert_eq!(counts, [0, 0]);
        }
        if deny == 0 || weak && !lease {
            assert!(!t.memory.refused() && screen.pixels == frames[2]);
            t.coated_packet(&mut screen, &b, INK, 157, &[end], true);
            assert!(!t.memory.refused() && screen.pixels == frames[3]);
        }
        drop((pinned, screen.table, t));
        assert!(render(&screen.original, &first) == frames[0]);
        assert!(render(&screen.original, &motion) == frames[1]);
    }
}

fn check_expired_two_dab_view(size: f32) {
    let down = stamp();
    let mut b = material();
    b.size = size;
    for (x, flow, ceiling, terminal) in [
        (73.625, 0.73, 0.28, true), (-945.375, 0.51, 0.99, false),
        (1112.25, 0.64, 0.91, true), (65.875, 0.000001, 0.97, false),
    ] {
        let mut a = raster();
        let mut t = raster();
        let mut gold = Sheet::new();
        let mut seen = Sheet::new();
        let sec = Dab { x, y: 70.375, angle: -0.04, mirror: [true, false], flow, ceiling, ..down };
        a.coated_packet(&mut gold, &b, INK, 157, &[down], false);
        t.coated_packet(&mut seen, &b, INK, 157, &[down], false);
        let first = seen.table.clone();
        let first_pixels = gold.pixels.clone();
        a.coated_packet(&mut gold, &b, INK, 157, &[sec], false);
        extend_with(&mut t, &mut seen, &b, sec);
        assert!(seen.pixels == gold.pixels);
        assert!(seen.handovers == 0 && !t.memory.refused() && t.opening_live.is_none());
        let covered = seen.table.iter().flatten().filter(|v| v.lease_opening().is_some()).count();
        assert!(covered > 0);
        assert!(seen.table.iter().flatten().all(|c| matches!(c.0, DisplayBlock::First { .. })));
        let old = seen.table.clone();
        let pixels = gold.pixels.clone();
        let third = Dab { x: 107.5, flow: 0.49, angle: 0.77, ..down };
        a.coated_packet(&mut gold, &b, INK, 157, &[third], terminal);
        t.coated_packet(&mut seen, &b, INK, 157, &[third], terminal);
        assert!(gold.pixels == seen.pixels && !t.memory.refused());
        drop((seen.table, t));
        assert!(old.iter().flatten().all(CoatBlock::expired_opening));
        assert!(render(&seen.original, &first) == first_pixels);
        assert!(render(&seen.original, &old) == pixels);
        for (i, slot) in old.iter().enumerate() {
            let Some(block) = slot else { continue; };
            let index = |p: usize| (i / 4 * SIDE + p / SIDE) * W + i % 4 * SIDE + p % SIDE;
            let mut mixed: Vec<_> = (7..SIDE*SIDE-3).map(|p| seen.original[index(p)]).collect();
            block.compose(7, &mut mixed);
            for (j, color) in mixed.into_iter().enumerate() {
                let p = j + 7;
                let k = index(p);
                assert_eq!(color, pixels[k]);
                if p % 11 == 0 { assert_eq!(block.pixel(p, seen.original[k]), pixels[k]); }
            }
        }
    }
}

#[test]
fn no_two_mark_recipe_after_intermediate_draw_or_invalid_extension() {
    let mut b = material();
    b.size = 4096.;
    let down = stamp();
    for lift in [false, true] {
        let mut t = raster();
        let mut screen = Sheet::new();
        t.coated_packet(&mut screen, &b, INK, 157, &[down], false);
        if !lift {
            t.draw_at(&mut screen, Tool::Brush, &b, crate::symmetry::Projection {
                mark: crate::dynamics::Mark::fixed(Dab { x: 20., ..down }, 157), prior: None,
                arm: crate::symmetry::Arm::Original, index: 0, overlaps: 0, all: &[], crop: None,
            }, [0.; 2]);
            assert!(t.opening_live.is_none());
        }
        extend_with(&mut t, &mut screen, &b, Dab { x: 57., break_before: lift, ..down });
        assert!(screen.table.iter().flatten().any(|v| matches!(v.0, DisplayBlock::Strong(_))));
        drop(t);
        assert!(render(&screen.original, &screen.table) == screen.pixels);
    }
}

#[test]
fn a_starved_first_band_and_its_overlap_keep_exact_raw_ink_across_lift_and_readers() {
    struct Clear;
    impl Drop for Clear { fn drop(&mut self) { DEFER_FIRST.set(false); } }
    let _clear = Clear;
    for terminal in [false, true] {
        for flow in [0.000001, 0.44] {
            let brush = material();
            let down = stamp();
            let mut reference = raster();
            let mut restricted = raster();
            let mut expected = Sheet::new();
            let mut actual = Sheet::new();
            reference.coated_packet(&mut expected, &brush, INK, 157, &[down], false);
            DEFER_FIRST.set(true);
            restricted.coated_packet(&mut actual, &brush, INK, 157, &[down], false);
            DEFER_FIRST.set(false);
            let first = restricted.opening_live.clone().unwrap();
            assert!(!restricted.pages.is_empty() && restricted.pages.values().all(implicit));
            assert!(expected.pixels == actual.pixels);
            let first_pixels = expected.pixels.clone();
            let first_table = actual.table.clone();
            let motion = Dab { x: 74.125, angle: -0.37, mirror: [true, false],
                ceiling: 0.9, flow, ..down };
            reference.coated_packet(&mut expected, &brush, INK, 157, &[motion], false);
            extend_with(&mut restricted, &mut actual, &brush, motion);
            assert!(expected.pixels == actual.pixels);
            let later = actual.table.clone();
            let motion_pixels = expected.pixels.clone();
            let mut overlap = false;
            for (key, page) in restricted.pages.iter() {
                let Some(Stored::Stamp { source, .. }) = &page.frozen else { panic!("materialized"); };
                let mut writable = page.snapshot().unwrap();
                writable.thaw(&restricted.memory).unwrap();
                let (paint, pressure) = writable.channels();
                let (gold, peak) = reference.pages[key].channels();
                assert!(paint == gold && pressure == peak);
                if first_table[key.1 as usize * 4 + key.0 as usize].is_some() {
                    overlap |= !Arc::ptr_eq(&first, source);
                }
            }
            assert!(overlap && !restricted.memory.refused());
            let next = Dab { x: 79.5, y: 39.625, flow: 0.51, angle: 1.16, ..down };
            reference.coated_packet(&mut expected, &brush, INK, 157, &[next], terminal);
            restricted.coated_packet(&mut actual, &brush, INK, 157, &[next], terminal);
            assert!(expected.pixels == actual.pixels && !restricted.memory.refused());
            drop((restricted, first));
            assert!(render(&actual.original, &first_table) == first_pixels);
            assert!(render(&actual.original, &later) == motion_pixels);
        }
    }
}
