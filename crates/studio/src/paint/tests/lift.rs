//! Deterministic races at the worker's take boundary. No clock sleeps.
use super::*;
use super::super::lift::Offer;
use mousedraw_ink::Texture;

fn point(i: u64) -> InkPoint {
    let mut p = InkPoint::new((i as f32 * 53.5) % 269., (i as f32 * 17.3) % 93.,
                              0.37 + (i % 7) as f32 * 0.08, 1000 + i * 4167);
    p.tilt_x = -0.11;
    p.tilt_y = i as f32 * 0.002;
    p.azimuth = (i % 9) as f32 * 0.31;
    p
}

fn opening(depth: Depth, size: f32, single: bool, compact: bool) -> (Paint, Editor, Receiver<Batch>) {
    let mut doc = Document::new(281, 99, depth).unwrap();
    doc.active_mut().pixels.row_mut(3, 5, 281)[0] = [257, 771, 1028, 0];
    let mut ui = Editor::new(doc);
    let (tx, inbox) = sync_channel(2);
    let (_reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.set_workload(true, single, compact);
    let spec = StrokeSpec {
        tool: Tool::Brush, seed: 727, color: [14088, 9344, 452, 61579],
        brush: Brush {
            size, opacity: 0.79, spacing: 0.12, stabilization: 0.,
            tip: Texture::colored(17, 11, (0..187u16).map(|i| {
                [i * 89, i * 191, i * 304, i.wrapping_mul(4221)]
            }).collect()),
            ..Brush::studio_default(Tool::Brush)
        },
    };
    assert!(paint.start(&mut ui, spec, point(0)));
    (paint, ui, inbox)
}

fn fixture(depth: Depth, size: f32, single: bool, compact: bool) -> (Paint, Editor, Batch, Batch) {
    let (mut paint, mut ui, inbox) = opening(depth, size, single, compact);
    for i in 1..29 { paint.point(&mut ui, point(i)); }
    let start = inbox.try_recv().unwrap();
    let queued = inbox.try_recv().unwrap();
    assert!(start.offer.is_none() && !start.end);
    assert_eq!(start.points, [point(0)]);
    assert_eq!(queued.offset, 1);
    assert!(inbox.try_recv().is_err());
    (paint, ui, start, queued)
}

fn report(worker: &mut Editor, batch: &Batch, sealed: Option<bool>) -> Packet {
    Packet { refused: false, work: None, id: batch.id,
        ack: batch.offset + batch.points.len(), sealed,
        pixels: worker.doc().current_plane().clone(), change: worker.take_change(),
        completed: Instant::now() }
}

// Complete the older packet without touching any pixels. Check the actual
// mailbox and all remaining point indices, including a separate up-only seal.
fn release_queued(paint: &mut Paint, ui: &mut Editor, inbox: &Receiver<Batch>,
                  older: &Batch, mut queued: Batch, joined: bool) {
    let count = paint.trails[0].points.len();
    let up = point(count as u64);
    let original = queued.points.len();
    let expected: Vec<_> = (queued.offset..count).map(|n| point(n as u64)).collect();
    paint.release_at(ui, up, Instant::now());
    assert_eq!(paint.trails[0].seal_sent, joined);
    assert!(paint.trails[0].offer.is_none());
    let acknowledged = report(ui, older, None);
    paint.acknowledge(ui, &mut Timing::default(), acknowledged);
    paint.dispatch(ui);
    Offer::start(&mut queued);
    assert_eq!(queued.end, joined);
    assert_eq!(queued.up, joined.then_some(up));
    if joined {
        assert_eq!(queued.points, expected);
    } else {
        assert_eq!(queued.points, expected[..original]);
        let seal = inbox.try_recv().unwrap();
        assert_eq!(seal.offset, queued.offset + original);
        assert_eq!(seal.points, expected[original..]);
        assert!(seal.end && seal.offer.is_none());
        assert_eq!(seal.up, Some(up));
    }
    assert!(inbox.try_recv().is_err());
    assert_eq!(paint.trails[0].sent, count);
}

#[test]
fn writer_policy_must_match_at_init_queue_and_lift() {
    let serial = (true, true);
    let parallel = (false, true);
    let ordinary = (true, false);
    for (init, queue, lift) in [
        (serial, serial, serial),
        (parallel, serial, serial), (ordinary, serial, serial),
        (serial, parallel, serial), (serial, ordinary, serial),
        (serial, serial, parallel), (serial, serial, ordinary),
    ] {
        let (mut paint, mut ui, inbox) = opening(Depth::Sixteen, 1024., init.0, init.1);
        let first = inbox.try_recv().unwrap();
        assert_eq!((!first.parallel, first.compact), init);
        paint.set_workload(true, queue.0, queue.1);
        for i in 1..29 { paint.point(&mut ui, point(i)); }
        let next = inbox.try_recv().unwrap();
        let eligible = init == serial && queue == serial;
        assert_eq!(next.offer.is_some(), eligible);
        paint.set_workload(true, lift.0, lift.1);
        release_queued(&mut paint, &mut ui, &inbox, &first, next, eligible && lift == serial);
    }
}

#[test]
fn long_tails_check_the_limit_before_allocating_and_again_before_handoff() {
    for (queued, extra) in [(252, 4), (252, 5), (256, 0), (256, 1), (257, 0)] {
        let (mut paint, mut ui, inbox) = opening(Depth::Eight, 1024., true, true);
        let first = inbox.try_recv().unwrap();
        for n in 1..=4 { paint.point(&mut ui, point(n)); }
        let mut second = inbox.try_recv().unwrap();
        Offer::start(&mut second);
        // Both slots are occupied while a new suffix accumulates. Free
        // only the first slot, as a real reply to the down packet would.
        let start = second.offset + second.points.len();
        for n in start..start + queued { paint.point(&mut ui, point(n as u64)); }
        let down = report(&mut ui, &first, None);
        paint.acknowledge(&mut ui, &mut Timing::default(), down);
        paint.dispatch(&ui);
        let tail = inbox.try_recv().unwrap();
        assert_eq!((tail.offset, tail.points.len()), (start, queued));
        assert_eq!(tail.offer.is_some(), queued <= 256);
        for n in start + queued..start + queued + extra { paint.point(&mut ui, point(n as u64)); }
        release_queued(&mut paint, &mut ui, &inbox, &second, tail, queued + extra <= 256);
    }
}

#[cfg(feature = "diagnostics")]
#[test]
fn diagnostics_lift_handoff_publishes_only_the_added_suffix_at_release() {
    for joined in [false, true] {
        let (mut paint, mut ui, _, mut batch) = fixture(Depth::Sixteen, 1024., true, true);
        let through = batch.offset + batch.points.len();
        let submitted = batch.submitted;
        assert!(through > batch.offset && through < paint.trails[0].points.len());
        let before = Instant::now();
        if joined { paint.release_at(&mut ui, point(29), before); }
        let after = Instant::now();
        let work = Offer::start(&mut batch);
        assert_eq!(work.submitted, submitted);
        assert_eq!(batch.end, joined);
        if joined {
            let (original, published) = work.lift_suffix.unwrap();
            assert_eq!(original, through);
            assert!(submitted <= before && before <= published && published <= after);
            assert!(after <= work.started);
        } else {
            assert!(work.lift_suffix.is_none());
        }
    }
}

#[test]
fn a_lift_that_arrives_first_retains_every_sample_one_undo_and_the_original_prefix() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let (mut paint, mut ui, start, mut next) = fixture(depth, 1024., true, true);
        let mut timing = Timing::default();
        let mut up = point(29);
        up.pressure = 0.;
        paint.release_at(&mut ui, up, Instant::now());
        assert_eq!(paint.backlog(), 30);
        assert_eq!(paint.trails[0].in_flight, 2);
        assert!(paint.trails[0].seal_sent);
        Offer::start(&mut next);
        assert!(next.end);
        assert_eq!(next.up, Some(up));
        assert_eq!(next.points, (1..29).map(point).collect::<Vec<_>>());
        let (doc, spec, _) = start.init.as_deref().unwrap();
        let mut worker = Editor::new(doc.clone());
        let mut scalar = Editor::new(doc.clone());
        assert!(worker.begin(spec.clone()) && scalar.begin(spec.clone()));
        worker.pack_large_on_release();
        worker.push(point(0));
        scalar.push(point(0));
        let first = report(&mut worker, &start, None);
        let held = first.pixels.clone();
        paint.acknowledge(&mut ui, &mut timing, first);
        assert_eq!(paint.backlog(), 29);
        let same = |a: &Tiles, b: &Tiles| {
            assert_eq!(a.len(), b.len());
            for (k, tile) in a.iter() { assert!(tile.same_pixels(b.tile(k).unwrap())); }
        };
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        let prior = scalar.doc().current_plane().clone();
        for i in 1..29 { scalar.push(point(i)); }
        assert!(scalar.end_at(up));
        let changed = worker.try_end_batch_at(&next.points, up, &mut Vec::new()).unwrap_or_else(|| {
            for &p in &next.points { worker.push(p); }
            worker.end_at(up)
        });
        assert!(changed);
        paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &next, Some(changed)));
        assert_eq!(paint.backlog(), 0);
        assert_eq!(paint.committed, 1);
        same(&held, &prior);
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        assert!(ui.undo());
        same(ui.doc().current_plane(), doc.current_plane());
        assert!(ui.redo());
        same(ui.doc().current_plane(), scalar.doc().current_plane());
    }
}

#[test]
fn a_started_packet_a_break_or_a_long_suffix_cannot_steal_the_real_lift() {
    for variant in 0..3 {
        let (mut paint, mut ui, _, mut batch) = fixture(Depth::Sixteen, 1024., true, true);
        assert!(batch.offer.is_some());
        let sent = paint.trails[0].sent;
        match variant {
            0 => { Offer::start(&mut batch); }
            1 => paint.resume_segment(&mut ui, point(29)),
            _ => for i in 29..271 { paint.point(&mut ui, point(i)); },
        }
        let up = point(272);
        paint.release_at(&mut ui, up, Instant::now());
        Offer::start(&mut batch);
        assert!(!batch.end && batch.up.is_none());
        assert_eq!(paint.trails[0].sent, sent);
        assert!(!paint.trails[0].seal_sent);
        assert_eq!(paint.trails[0].up, Some(up));
    }
}

#[test]
fn a_cancelled_ticket_and_unconstrained_writers_never_join() {
    for (size, serial, compact) in [(128., true, true), (1024., false, true), (1024., true, false)] {
        let (_, _, _, batch) = fixture(Depth::Eight, size, serial, compact);
        assert!(batch.offer.is_none());
    }
    let (mut p, mut ui, _, mut packet) = fixture(Depth::Sixteen, 2048., true, true);
    p.cancel(&mut ui);
    Offer::start(&mut packet);
    assert!(packet.ticket.upgrade().is_none());
    assert!(!packet.end && !ui.drawing());
}
