//! Several real pressure reports can precede the second dab of a wide tip.
use super::*;

fn opening() -> [InkPoint; 3] {
    [
        down(),
        InkPoint { pressure: 0.41, time_us: 4167, ..down() },
        InkPoint { tilt_x: 0.17, tilt_y: -0.22, ..InkPoint::new(57., 64., 0.44, 8334) },
    ]
}

#[test]
fn one_dab_from_several_reports_avoids_cow_and_preserves_the_full_sensor_walk() {
    for size in [2048., 4096.] {
        let b = Brush { size, ..material() };
        let mut scalar = Stroke::new(b.clone(), Tool::Brush, INK, 157).scalar_reference();
        let mut truth = Sheet::new();
        let mut expected = Vec::new();
        for p in opening() { scalar.push_into(p, &mut truth, &mut expected); }
        assert_eq!(expected.len(), 1);
        let first = truth.pixels.clone();
        scalar.push_into(moved(), &mut truth, &mut expected);
        let motion = truth.pixels.clone();
        let through = expected.len();
        assert!(through > 1 && first != motion);
        let up = InkPoint::new(850.25, 20.75, 0., 16668);
        let end = scalar.finish_at_into(up, &mut truth, &mut expected);
        let mut copy_bytes = [0; 2];
        for replay in [false, true] {
            let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
            let mem = pen.track_memory();
            if replay {
                pen.enable_opening_replay();
                pen.budget_opening_pages();
            }
            let mut sheet = Sheet::new();
            // Unrelated hints already in the caller's vector must not
            // participate in the count or in subsequent projection.
            let mut actual = vec![expected[0]];
            pen.push_batch_into(&opening(), &mut sheet, &mut actual);
            assert_eq!(&actual[1..], &expected[..1]);
            assert!(sheet.pixels == first && sheet.table.iter().all(Option::is_some));
            let old = sheet.table.clone();
            let source = if replay {
                let DisplayBlock::First { opening, .. } = &old[0].as_ref().unwrap().0
                    else { panic!("single impression kept strong registers") };
                assert!(old.iter().flatten().all(|block| block.lease_opening().is_some()));
                Some(Arc::downgrade(opening))
            } else {
                assert!(old.iter().flatten().all(|v| matches!(v.0, DisplayBlock::Strong(_))));
                None
            };
            let [colors, peaks] = copies(usize::from(replay), || {
                pen.push_batch_into(&[moved()], &mut sheet, &mut actual);
            });
            assert!(!mem.refused());
            copy_bytes[usize::from(replay)] = colors * 8192 + peaks * 2048;
            assert_eq!(&actual[1..], &expected[..through]);
            assert!(sheet.pixels == motion);
            assert_eq!(pen.finish_batch_at_into(&[], up, &mut sheet, &mut actual), end);
            assert_eq!(&actual[1..], &expected[..]);
            assert!(!mem.refused() && sheet.pixels == truth.pixels);
            sheet.table = Default::default();
            if let Some(weak) = source {
                stale(&old, &sheet.original, &first);
                drop(old);
                assert!(weak.upgrade().is_none());
            } else {
                assert!(render(&sheet.original, &old) == first);
            }
        }
        // The counts come from actual duplicate requests in detach and
        // peak COW. They exclude metadata, unrelated allocations and RSS.
        println!("coalesced_rgb size={size} control_copy_bytes={} replay_copy_bytes={}",
                 copy_bytes[0], copy_bytes[1]);
        assert!(copy_bytes[0] >= 16 * 8192);
        assert_eq!(copy_bytes[1], 0);
    }
}

#[test]
fn multiple_dabs_and_the_first_dab_after_a_gap_stay_strong() {
    for gap in [false, true] {
        let b = Brush { size: 4096., ..material() };
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
        let mut scalar = Stroke::new(b, Tool::Brush, INK, 157).scalar_reference();
        let (mut sheet, mut truth) = (Sheet::new(), Sheet::new());
        pen.enable_opening_replay();
        let old = if gap {
            pen.push_batch_into(&opening(), &mut sheet, &mut Vec::new());
            for p in opening() { scalar.push(p, &mut truth); }
            assert!(sheet.pixels == truth.pixels);
            pen.start_segment();
            scalar.start_segment();
            pen.enable_opening_replay();
            Some((sheet.table.clone(), truth.pixels.clone()))
        } else { None };
        let packet = if gap {
            [InkPoint::new(-41., 64., 0.65, 12501), InkPoint::new(365., 64., 0.88, 16668)]
        } else {
            [down(), moved()]
        };
        let (mut dabs, mut expected) = (Vec::new(), Vec::new());
        pen.push_batch_into(&packet, &mut sheet, &mut dabs);
        for p in packet { scalar.push_into(p, &mut truth, &mut expected); }
        assert_eq!(dabs, expected);
        if gap { assert_eq!(dabs.len(), 1); } else { assert!(dabs.len() > 1); }
        assert_eq!(dabs[0].break_before, gap);
        drop(pen);
        assert!(sheet.pixels == truth.pixels && sheet.table.iter().any(Option::is_some));
        assert!(sheet.table.iter().flatten().all(|v| matches!(v.0, DisplayBlock::Strong(_))));
        assert!(render(&sheet.original, &sheet.table) == truth.pixels);
        if let Some((frame, pixels)) = old { stale(&frame, &sheet.original, &pixels); }
    }
}

#[test]
fn short_coalesced_lift_adopts_live_blocks_and_cancel_keeps_a_deferred_reader() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { DEFER_FIRST.set(false); }
    }
    let _reset = Reset;
    let b = Brush { size: 4096., ..material() };
    let mut scalar = Stroke::new(b.clone(), Tool::Brush, INK, 157).scalar_reference();
    let mut truth = Sheet::new();
    let points = opening();
    for p in points { scalar.push(p, &mut truth); }
    let up = InkPoint { time_us: 12501, pressure: 0., ..points[2] };
    assert!(scalar.finish_at(up, &mut truth).is_empty());
    for defer in [false, true] {
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 157);
        pen.enable_opening_replay();
        pen.budget_opening_pages();
        let mut sheet = Sheet::new();
        DEFER_FIRST.set(defer);
        pen.push_batch_into(&points, &mut sheet, &mut Vec::new());
        let frame = sheet.table.clone();
        assert!(sheet.pixels == truth.pixels && frame.iter().all(Option::is_some));
        if defer {
            assert!(frame.iter().flatten().all(CoatBlock::expired_opening));
            drop(pen);
            sheet.reset_to_baseline();
            assert!(sheet.pixels == sheet.original);
        } else {
            let mut dabs = Vec::new();
            assert_eq!(pen.finish_batch_at_into(&[], up, &mut sheet, &mut dabs), Some(up));
            assert!(dabs.is_empty() && sheet.handovers == 1);
            verify_handoff(&sheet, &frame, &truth.pixels);
            sheet.table = Default::default();
        }
        stale(&frame, &sheet.original, &truth.pixels);
    }
}
