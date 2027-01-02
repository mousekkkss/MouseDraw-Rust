use super::super::*;
use mousedraw_canvas::{Brush, Depth};
use std::{mem::{align_of, size_of}, sync::Arc};

fn shared<T>(log: &InputLog<T>) -> &Arc<Vec<T>> {
    let InputLog::Released(samples) = log else { panic!("replay copied its input") };
    samples
}

fn point(i: usize) -> InkPoint {
    InkPoint {
        x: 7.5 + (i % 40) as f32 * 2.,
        y: 9.25 + (i % 11) as f32,
        pressure: 0.31 + (i % 7) as f32 * 0.083,
        tilt_x: (i % 5) as f32 * 0.075,
        tilt_y: -0.17,
        azimuth: 0.71,
        time_us: 1_100_011 + i as u64 * 7_997,
    }
}

fn spec() -> StrokeSpec {
    StrokeSpec {
        tool: Tool::Brush, seed: 47, color: [12539, 173, 37011, 65535],
        brush: Brush { size: 6., opacity: 0.79, stabilization: 0., ..Default::default() },
    }
}

fn fresh(depth: Depth) -> Editor {
    Editor::new(Document::new(96, 48, depth).unwrap())
}

fn same(a: &Editor, b: &Editor) {
    let (a, b) = (a.doc().current_plane(), b.doc().current_plane());
    assert_eq!(a.len(), b.len());
    assert!(!a.is_empty());
    for (key, page) in a.iter() {
        assert!(page.same_pixels(b.tile(key).unwrap()));
    }
}

#[test]
fn live_prefixes_and_empty_gaps_keep_their_owned_vec_layout() {
    assert_eq!(size_of::<InputLog<InkPoint>>(), size_of::<Vec<InkPoint>>());
    assert_eq!(align_of::<InputLog<InkPoint>>(), align_of::<Vec<InkPoint>>());
    assert_eq!(size_of::<InputLog<usize>>(), size_of::<Vec<usize>>());
    assert_eq!(align_of::<InputLog<usize>>(), align_of::<Vec<usize>>());
    let mut points = InputLog::Owned(vec![point(0), point(1)]);
    let live = points.packet(0..2, false);
    assert!(matches!(live, InputLog::Owned(_)));
    assert_ne!(live.as_ptr(), points.as_ptr());
    points.push(point(2));
    assert_eq!(live, [point(0), point(1)]);
    assert_eq!(points.packet(1..3, true), [point(1), point(2)]);
    assert!(matches!(points, InputLog::Owned(_)));
    let mut gaps = InputLog::<usize>::default();
    assert!(matches!(gaps.packet(0..0, true), InputLog::Owned(_)));
    assert!(matches!(gaps, InputLog::Owned(_)));
}

#[test]
fn long_log_survives_a_full_mailbox_and_a_second_refusal_without_another_array() {
    let (tx, inbox) = sync_channel(1);
    let (_out, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    let mut editor = fresh(Depth::Sixteen);
    paint.sharing = true;
    paint.action_results = Some(ActionResults::default());
    assert!(paint.start(&mut editor, spec(), point(0)));
    let down = inbox.try_recv().unwrap();
    let mut active = Some((down.id, fresh(Depth::Sixteen)));
    paint.acknowledge(&mut editor, &mut Timing::default(), Lane::refused(&mut active, 1, None));
    assert_eq!(down.ticket.strong_count(), 0);
    // The abandoned mailbox wake occupies the only slot until drained.
    const N: usize = 32_768;
    for i in 1..N {
        if i % 193 == 0 { paint.resume_segment(&mut editor, point(i)); }
        else { paint.point(&mut editor, point(i)); }
    }
    let log = &paint.trails[0];
    assert!(matches!(log.points, InputLog::Owned(_)));
    let (points, gaps) = (log.points.as_ptr(), log.gaps.as_ptr());
    let start = Instant::now();
    paint.release_at(&mut editor, point(N), start);
    let weak = Arc::downgrade(shared(&paint.trails[0].points));
    for _ in 0..3 {
        paint.dispatch(&editor);
        let log = &paint.trails[0];
        assert_eq!((log.sent, log.in_flight, log.released), (0, 0, Some(start)));
        assert_eq!(weak.strong_count(), 1);
        assert_eq!(log.points.as_ptr(), points);
        assert_eq!(log.gaps.as_ptr(), gaps);
    }
    assert_eq!(inbox.try_recv().unwrap().id, 0);
    paint.dispatch(&editor);
    let replay = inbox.try_recv().unwrap();
    assert!(replay.retry && replay.end && !replay.parallel && replay.redirect.is_some());
    assert_eq!((replay.offset, replay.up), (0, Some(point(N))));
    assert_eq!(weak.strong_count(), 2);
    assert_eq!(replay.points.as_ptr(), points);
    assert_eq!(replay.gaps.as_ptr(), gaps);
    assert!(replay.points.iter().copied().eq((0..N).map(point)));
    assert!(replay.gaps.iter().copied().eq((193..N).step_by(193)));
    assert_eq!(paint.backlog(), N + 1);
    let mut active = Some((replay.id, fresh(Depth::Sixteen)));
    drop(replay);
    paint.acknowledge(&mut editor, &mut Timing::default(), Lane::refused(&mut active, N, None));
    assert!(paint.refused_contact && !paint.busy() && !editor.drawing());
    assert_eq!(weak.strong_count(), 0);
    assert_eq!((paint.committed, paint.backlog(), editor.history_cursor()), (0, 0, 0));
    assert!(paint.recorded.is_empty() && paint.action_results.unwrap().strokes.is_empty());
}

#[test]
fn real_writer_returns_the_original_log_before_receipt_with_or_without_a_hardware_up() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for gapped in [false, true] {
            let mut paint = Paint::with_lane(None);
            let mut editor = fresh(depth);
            let mut reference = fresh(depth);
            paint.sharing = true;
            paint.action_results = Some(ActionResults::default());
            assert!(paint.start(&mut editor, spec(), point(0)));
            paint.allocation_refused(&mut editor);
            assert!(reference.begin(paint.trails[0].spec.clone()));
            for i in 0..32 {
                if gapped && matches!(i, 7 | 19) {
                    paint.resume_segment(&mut editor, point(i));
                    reference.start_segment();
                } else if i != 0 {
                    paint.point(&mut editor, point(i));
                }
                reference.push(point(i));
            }
            let log = &paint.trails[0];
            let (points, gaps) = (log.points.as_ptr(), log.gaps.as_ptr());
            paint.lane = Lane::spawn::<true, true>(Default::default());
            let up = (!gapped).then(|| InkPoint { pressure: 0., ..point(32) });
            assert!(commit(&mut reference, up));
            paint.seal(&mut editor, up, Instant::now());
            let packet = paint.lane.as_ref().unwrap().rx.recv_timeout(Duration::from_secs(20)).unwrap();
            assert_eq!((packet.sealed, packet.ack, packet.refused), (Some(true), 32, false));
            let log = &paint.trails[0];
            assert_eq!(log.points.as_ptr(), points);
            assert_eq!(Arc::strong_count(shared(&log.points)), 1);
            if gapped { assert_eq!(Arc::strong_count(shared(&log.gaps)), 1); }
            let mut timing = Timing::default();
            paint.acknowledge(&mut editor, &mut timing, packet);
            assert_eq!((paint.committed, paint.backlog(), timing.commit.count()), (1, 0, 1));
            let actions = paint.action_results.as_ref().unwrap();
            assert_eq!(actions.strokes.len(), 1);
            let action = &actions.strokes[0].1;
            assert_eq!(action.release, up.is_some());
            assert!(action.points.iter().copied().eq((0..32).map(point).chain(up)));
            if gapped {
                assert_eq!(action.gaps, [7, 19]);
                assert_eq!(action.gaps.as_ptr(), gaps);
                assert_eq!(action.points.as_ptr(), points);
                assert!(paint.recorded.is_empty());
            } else {
                let lan = &paint.recorded[0].2;
                assert_eq!(lan.points.as_ptr(), points);
                assert!(lan.points.iter().copied().eq((0..32).map(point)));
                assert_eq!(lan.up, up);
            }
            same(&editor, &reference);
            assert!(editor.undo() && editor.doc().current_plane().is_empty());
            assert!(editor.redo());
            same(&editor, &reference);
        }
    }
}

#[test]
fn cancellation_before_lift_and_disconnect_after_dispatch_keep_distinct_boundaries() {
    let mut paint = Paint::with_lane(None);
    let mut editor = fresh(Depth::Sixteen);
    assert!(paint.start(&mut editor, spec(), point(0)));
    paint.allocation_refused(&mut editor);
    paint.point(&mut editor, point(1));
    paint.cancel(&mut editor);
    assert!(!paint.busy() && !editor.drawing() && !editor.can_undo());
    assert_eq!(paint.backlog(), 0);
    assert!(paint.start(&mut editor, spec(), point(2)));
    paint.allocation_refused(&mut editor);
    paint.resume_segment(&mut editor, point(4));
    let mut reference = fresh(Depth::Sixteen);
    assert!(reference.begin(paint.trails[0].spec.clone()));
    reference.push(point(2));
    reference.start_segment();
    reference.push(point(4));
    assert!(reference.end_at(point(5)));
    let (tx, inbox) = sync_channel(2);
    let (out, rx) = sync_channel(2);
    paint.lane = Some(Lane { tx, rx, redirect: None });
    paint.release_at(&mut editor, point(5), Instant::now());
    let stale = inbox.try_recv().unwrap();
    paint.cancel(&mut editor);
    assert!(paint.busy());
    drop((out, inbox));
    paint.poll(&mut editor, &mut Timing::default());
    assert!(!paint.busy() && !paint.worker_available());
    assert_eq!((paint.committed, editor.history_cursor(), paint.backlog()), (1, 1, 0));
    assert_eq!(stale.points, [point(2), point(4)]);
    assert_eq!(stale.gaps, [1]);
    assert_eq!(stale.up, Some(point(5)));
    same(&editor, &reference);
}
