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
    // Leave room for one more move, so a lifted gap alone vetoes the join.
    for i in 1..=3 { paint.point(&mut ui, point(i)); }
    paint.dispatch(&ui);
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
        for i in 1..=4 { paint.point(&mut ui, point(i)); }
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        let eligible = init == serial && queue == serial;
        assert_eq!(next.offer.is_some(), eligible);
        paint.set_workload(true, lift.0, lift.1);
        release_queued(&mut paint, &mut ui, &inbox, &first, next, eligible && lift == serial);
    }
}

#[test]
fn long_tails_check_the_limit_before_allocating_and_again_before_handoff() {
    for (queued, extra) in [
        (1, 3), (2, 2), (3, 1), (3, 2), (4, 0), (4, 1), (5, 0),
        (4, 44), (4, 251), (4, 252), (4, 253),
        (48, 0), (252, 4), (252, 5), (255, 0), (256, 0), (256, 1), (257, 0),
    ] {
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
        assert_eq!(tail.offer.is_some(), queued <= 4);
        for n in start + queued..start + queued + extra { paint.point(&mut ui, point(n as u64)); }
        release_queued(&mut paint, &mut ui, &inbox, &second, tail, queued + extra <= 4);
    }
}

#[cfg(feature = "diagnostics")]
#[test]
fn diagnostics_lift_handoff_publishes_only_the_added_suffix_at_release() {
    for (queued, moves, lift) in [
        (1, 4, false), (1, 4, true), (2, 4, true), (3, 4, true), (4, 4, true),
        (3, 5, true), (4, 48, true), (4, 255, true), (4, 257, true),
    ] {
        let (mut paint, mut ui, inbox) = opening(Depth::Sixteen, 1024., true, true);
        let _down = inbox.try_recv().unwrap();
        for i in 1..=queued { paint.point(&mut ui, point(i)); }
        paint.dispatch(&ui);
        let mut batch = inbox.try_recv().unwrap();
        assert_eq!(batch.points.len(), queued as usize);
        for i in queued+1..=moves { paint.point(&mut ui, point(i)); }
        let joined = lift && moves <= 4;
        let through = batch.offset + batch.points.len();
        let submitted = batch.submitted;
        assert_eq!(through, 1 + queued as usize);
        let before = Instant::now();
        if lift { paint.release_at(&mut ui, point(moves+1), before); }
        let after = Instant::now();
        let work = Offer::start(&mut batch);
        assert_eq!(work.submitted, submitted);
        assert_eq!(batch.end, joined);
        if joined && moves > queued {
            let (original, published) = work.lift_suffix.unwrap();
            assert_eq!(original, through);
            assert!(submitted <= before && before <= published && published <= after);
            assert!(after <= work.started);
        } else {
            assert!(work.lift_suffix.is_none());
        }
    }
}

fn same(a: &Tiles, b: &Tiles) {
    assert_eq!(a.len(), b.len());
    for (k, tile) in a.iter() {
        assert!(tile.same_pixels(b.tile(k).unwrap()), "mismatched tile {k:?}");
    }
}

fn check_lift(depth: Depth, queued: usize, moves: usize, constrained: bool) {
    let size = if constrained { 2048. } else { 1024. };
    let (mut paint, mut ui, inbox) = opening(depth, size, true, true);
    if constrained { paint.opening_budget(Some((192, 512, false))); }
    let samples: Vec<_> = (0..=moves).map(|i| point(i as u64)).collect();
    let mut up = point((moves + 1) as u64);
    up.pressure = 0.;
    for &p in &samples[1..=queued] { paint.point(&mut ui, p); }
    // Dispatching a short native callback can leave only 1..3 moves queued.
    paint.dispatch(&ui);
    let start = inbox.try_recv().unwrap();
    let mut next = inbox.try_recv().unwrap();
    assert_eq!(start.points, samples[..1]);
    assert_eq!(next.points, samples[1..=queued]);
    assert_eq!(next.offset, 1);
    assert!(next.offer.is_some());
    for &p in &samples[queued+1..] { paint.point(&mut ui, p); }
    let joined = moves <= 4;
    // A four-move extension should have its original timestamp even
    // when the up attaches before the worker takes the payload.
    let queued = if constrained && moves >= 4 { 4 } else { queued };
    assert_eq!(paint.trails[0].sent, 1 + queued);
    paint.release_at(&mut ui, up, Instant::now());
    assert_eq!(paint.backlog(), moves + 2);
    assert_eq!(paint.trails[0].in_flight, 2);
    assert_eq!(paint.trails[0].seal_sent, joined);
    assert_eq!(paint.trails[0].points, samples);
    assert_eq!(paint.trails[0].up, Some(up));
    assert!(inbox.try_recv().is_err());
    Offer::start(&mut next);
    assert_eq!(next.end, joined);
    assert_eq!(next.up, joined.then_some(up));
    let through = if joined { moves } else { queued };
    assert_eq!(next.points, samples[1..=through]);

    let (doc, spec, _) = start.init.as_deref().unwrap();
    let mut worker = Editor::new(doc.clone());
    let mut scalar = Editor::new(doc.clone());
    assert!(worker.begin(spec.clone()) && scalar.begin(spec.clone()));
    worker.pack_large_on_release();
    worker.push(start.points[0]);
    scalar.push(samples[0]);
    let mut timing = Timing::default();
    let first = report(&mut worker, &start, None);
    let held = first.pixels.clone();
    paint.acknowledge(&mut ui, &mut timing, first);
    assert_eq!(paint.backlog(), moves + 1);
    same(ui.doc().current_plane(), scalar.doc().current_plane());
    let prior = scalar.doc().current_plane().clone();
    paint.dispatch(&ui);
    let mut processed = start.points.clone();
    let mut prefix = None;
    if !joined {
        let mut seal = inbox.try_recv().unwrap();
        Offer::start(&mut seal);
        assert_eq!(seal.offset, 1 + queued);
        assert_eq!(seal.points, samples[1 + queued..]);
        assert!(seal.end && seal.offer.is_none());
        assert_eq!(seal.up, Some(up));
        if !worker.try_push_batch_into(&next.points, &mut Vec::new()) {
            for &p in &next.points { worker.push(p); }
        }
        processed.extend_from_slice(&next.points);
        for &p in &samples[1..=queued] { scalar.push(p); }
        paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &next, None));
        assert_eq!(paint.trails[0].ack, 1 + queued);
        assert_eq!(paint.backlog(), moves + 1 - queued);
        assert_eq!(paint.committed, 0);
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        prefix = Some((ui.doc().current_plane().clone(), scalar.doc().current_plane().clone()));
        next = seal;
    }
    assert!(inbox.try_recv().is_err());
    assert_eq!(paint.trails[0].sent, samples.len());
    assert_eq!(paint.trails[0].in_flight, 1);
    for &p in &samples[processed.len()..] { scalar.push(p); }
    processed.extend_from_slice(&next.points);
    assert_eq!(processed, samples);
    assert!(scalar.end_at(up));
    let raw = next.up.unwrap();
    let changed = worker.try_end_batch_at(&next.points, raw, &mut Vec::new()).unwrap_or_else(|| {
        for &p in &next.points { worker.push(p); }
        worker.end_at(raw)
    });
    assert!(changed);
    paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &next, Some(changed)));
    assert_eq!(paint.backlog(), 0);
    assert_eq!(paint.committed, 1);
    assert_eq!(timing.commit.count(), 1);
    assert!(!paint.busy() && !ui.drawing() && inbox.try_recv().is_err());
    same(&held, &prior);
    if let Some((image, expected)) = prefix { same(&image, &expected); }
    same(ui.doc().current_plane(), scalar.doc().current_plane());
    assert!(ui.undo() && !ui.can_undo());
    same(ui.doc().current_plane(), doc.current_plane());
    assert!(ui.redo() && !ui.can_redo());
    same(ui.doc().current_plane(), scalar.doc().current_plane());
}

#[test]
fn a_lift_that_arrives_first_retains_every_sample_one_undo_and_the_original_prefix() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for (queued, moves) in [
            (1, 4), (2, 4), (3, 4), (4, 4), (3, 5), (4, 5), (4, 28),
            (4, 48), (4, 255), (4, 256), (4, 257),
        ] {
            check_lift(depth, queued, moves, false);
        }
    }
}

#[test]
fn a_queued_motion_can_publish_four_original_moves_once_with_or_without_a_lift() {
    for queued in 1..=3 {
        for moves in [3, 4, 5, 35] {
            check_lift(Depth::Sixteen, queued, moves, true);
        }
    }
}

// The fourth synthetic 240 Hz contact, translated to a small canvas.
// Pressure, spacing, timing and the size of the tip are unchanged.
fn wide(i: u64) -> InkPoint {
    InkPoint::new(
        32. + 48. * i as f32,
        40. + ((i as i32 % 16 - 8).abs() - 8) as f32 * 28.,
        0.6 + (i % 7) as f32 * 0.063,
        600_000 + i * 4167,
    )
}

fn wide_spec() -> StrokeSpec {
    StrokeSpec {
        tool: Tool::Brush, seed: 4004, color: [1751, 32133, 24084, 65535],
        brush: Brush {
            size: 4096., spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
            stabilization: 0., minimum_size: 0.41, angle: 0.43, ratio: 0.82,
            tip: Texture::colored(17, 11, (0..187u16).map(|i| {
                [i * 89, i * 191, i * 304, 30000 + i * 180]
            }).collect()),
            texture: Texture::new(7, 5, (0..35u16).map(|i| 18000 + i * 1250).collect()),
            texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
            paper: Some(mousedraw_ink::Paper { depth: 0.71, stretch: 1.25 }),
            ..Brush::studio_default(Tool::Brush)
        },
    }
}

fn partition_request(depth: Depth, size: f32, parallel: bool, free: u32, total: u32) -> bool {
    let (tx, inbox) = sync_channel(2);
    let (_reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.set_workload(true, !parallel, true);
    paint.opening_budget(Some((free, total, false)));
    let mut spec = wide_spec();
    spec.brush.size = size;
    let mut ui = Editor::new(Document::new(260, 130, depth).unwrap());
    assert!(paint.start(&mut ui, spec, wide(0)));
    let packet = inbox.try_recv().unwrap();
    assert!(packet.init.is_some());
    assert_eq!(packet.parallel, parallel);
    packet.return_partitions
}

#[test]
fn only_the_largest_tight_dual_writer_returns_both_halves() {
    assert!(partition_request(Depth::Sixteen, 4096., true, 352, 512));
    assert!(!partition_request(Depth::Sixteen, 2048., true, 224, 512));
    assert!(!partition_request(Depth::Sixteen, 4096., false, 352, 512));
    assert!(!partition_request(Depth::Sixteen, 4096., true, 1536, 4096));
    assert!(!partition_request(Depth::Eight, 4096., true, 352, 512));
}

fn wide_lane(spec: StrokeSpec, depth: Depth, low: bool) -> (Paint, Editor, Receiver<Batch>) {
    let mut doc = Document::new(160, 80, depth).unwrap();
    doc.active_mut().pixels.row_mut(3, 5, 160)[0] = [257, 771, 1028, 0];
    let mut ui = Editor::new(doc);
    let (tx, inbox) = sync_channel(2);
    let (_reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.set_workload(true, true, true);
    if low { paint.opening_budget(Some((192, 512, false))); }
    paint.sharing = true;
    assert!(paint.start(&mut ui, spec, wide(0)));
    (paint, ui, inbox)
}

#[test]
fn a_slow_down_allows_one_real_moving_stamp_before_a_separate_wide_lift() {
    for (queued, moves) in [(1, 5), (1, 31), (2, 31), (3, 31), (4, 31)] {
        let (mut paint, mut ui, inbox) = wide_lane(wide_spec(), Depth::Sixteen, true);
        let down = inbox.try_recv().unwrap();
        let (doc, spec, _) = down.init.as_deref().unwrap();
        let samples: Vec<_> = (0..=moves).map(wide).collect();
        let up = wide(moves + 1);
        for &p in &samples[1..=queued] { paint.point(&mut ui, p); }
        paint.dispatch(&ui);
        let mut motion = inbox.try_recv().unwrap();
        assert_eq!(motion.points, samples[1..=queued]);
        for &p in &samples[queued + 1..5] { paint.point(&mut ui, p); }
        assert_eq!(paint.trails[0].sent, 1 + queued);
        #[cfg(feature = "diagnostics")]
        let before = Instant::now();
        paint.point(&mut ui, samples[5]);
        #[cfg(feature = "diagnostics")]
        let after = Instant::now();
        assert_eq!(paint.trails[0].sent, 6);
        for &p in &samples[6..] { paint.point(&mut ui, p); }
        paint.release_at(&mut ui, up, Instant::now());
        assert_eq!(paint.trails[0].sent, 6);
        assert!(!paint.trails[0].seal_sent);
        let _work = Offer::take(&mut motion, false);
        assert_eq!(motion.points, samples[1..6]);
        assert!(!motion.end && motion.up.is_none());
        #[cfg(feature = "diagnostics")]
        {
            let (start, published) = _work.lift_suffix.unwrap();
            assert_eq!(start, 1 + queued);
            assert!(before <= published && published <= after);
        }

        let mut worker = Editor::new(doc.clone());
        let mut scalar = Editor::new(doc.clone());
        worker.take_change();
        assert!(worker.begin(spec.clone()) && scalar.begin(spec.clone()));
        worker.publish_raster_only();
        worker.pack_large_on_release();
        worker.enable_opening_replay();
        let mut timing = Timing::default();
        worker.push(samples[0]);
        scalar.push(samples[0]);
        paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &down, None));
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        let held = scalar.doc().current_plane().clone();
        paint.dispatch(&ui);
        let tail = inbox.try_recv().unwrap();
        assert_eq!(tail.offset, 6);
        assert_eq!(tail.points, samples[6..]);
        assert!(tail.end && tail.up == Some(up) && tail.offer.is_none());
        for &p in &samples[1..5] { scalar.push(p); }
        same(&held, scalar.doc().current_plane());
        scalar.push(samples[5]);
        assert!(held.iter().any(|(k, p)| !p.same_pixels(scalar.doc().current_plane().tile(k).unwrap())));
        if !worker.try_push_batch_into(&motion.points, &mut Vec::new()) {
            for &p in &motion.points { worker.push(p); }
        }
        paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &motion, None));
        assert!(ui.drawing() && paint.committed == 0);
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        let moving = ui.doc().current_plane().clone();
        let expected = scalar.doc().current_plane().clone();
        for &p in &samples[6..] { scalar.push(p); }
        assert!(scalar.end_at(up));
        let changed = worker.try_end_batch_at(&tail.points, up, &mut Vec::new()).unwrap_or_else(|| {
            for &p in &tail.points { worker.push(p); }
            worker.end_at(up)
        });
        assert!(changed && !worker.stroke_refused());
        paint.acknowledge(&mut ui, &mut timing, report(&mut worker, &tail, Some(changed)));
        assert!(!paint.busy() && paint.committed == 1 && inbox.try_recv().is_err());
        let (_, _, replay) = paint.recorded.pop_front().unwrap();
        assert_eq!(replay.points, samples);
        assert_eq!(replay.up, Some(up));
        same(&moving, &expected);
        same(ui.doc().current_plane(), scalar.doc().current_plane());
        assert!(ui.undo() && !ui.can_undo());
        same(ui.doc().current_plane(), doc.current_plane());
        assert!(ui.redo() && !ui.can_redo());
        same(ui.doc().current_plane(), scalar.doc().current_plane());
    }
}

#[test]
fn the_wide_probe_stops_at_the_first_stamp_or_the_eighth_move() {
    // First pitch is 4096 * (0.41 + 0.59 * 0.6) * 0.085, about 266 px.
    for (step, first, through) in [
        (110., 3, 4), (56., 5, 5), (48., 6, 6), (40., 7, 7), (35., 8, 8),
        (30., 9, 1), (20., 14, 1),
    ] {
        let spec = wide_spec();
        let mut probe = PreviewSampler::new(spec.brush.clone(), spec.tool, spec.color, spec.seed, [160, 80]);
        let (mut paint, mut ui, inbox) = wide_lane(spec, Depth::Sixteen, true);
        let _down = inbox.try_recv().unwrap();
        let path: Vec<_> = (0..=14).map(|i| {
            InkPoint::new(32. + step * i as f32, 40., 0.6, 600_000 + i * 4167)
        }).collect();
        let mut marks = Vec::new();
        probe.push_into(path[0], &mut marks);
        assert_eq!(marks.len(), 1);
        for (i, &point) in path.iter().enumerate().skip(1) {
            probe.push_into(point, &mut marks);
            if i <= first { assert_eq!(marks.len(), if i < first { 1 } else { 2 }); }
            paint.point(&mut ui, point);
            if i == 1 { paint.dispatch(&ui); }
            assert_eq!(paint.trails[0].sent, if i < through { 2 } else { through + 1 });
        }
        let mut motion = inbox.try_recv().unwrap();
        Offer::take(&mut motion, false);
        assert_eq!(motion.points, path[1..=through]);
        assert!(motion.up.is_none() && !motion.end);
    }
}

#[test]
fn a_wide_probe_preserves_the_original_on_take_gap_or_policy_change_and_bounds_long_jumps() {
    for variant in 0..9 {
        let mut spec = wide_spec();
        if variant == 5 { spec.brush.tip = Texture::new(2, 2, vec![49000; 4]); }
        if variant == 6 { spec.brush.size = 2048.; spec.brush.spacing *= 2.; }
        if variant == 7 { spec.brush.count = 2; }
        let depth = if variant == 4 { Depth::Eight } else { Depth::Sixteen };
        let mut path: Vec<_> = (0..=9).map(wide).collect();
        if variant == 8 {
            path[1].x += 1300.;
            let mut sampler = PreviewSampler::new(spec.brush.clone(), spec.tool, spec.color, spec.seed, [160, 80]);
            let mut marks = Vec::new();
            assert!(sampler.try_push_into(path[0], &mut marks, 1));
            marks.clear();
            assert!(!sampler.try_push_into(path[1], &mut marks, 1));
            assert!(marks.is_empty());
        }
        let (mut paint, mut ui, inbox) = wide_lane(spec, depth, variant != 3);
        let _down = inbox.try_recv().unwrap();
        paint.point(&mut ui, path[1]);
        paint.dispatch(&ui);
        let mut motion = inbox.try_recv().unwrap();
        for &p in &path[2..5] { paint.point(&mut ui, p); }
        if variant == 0 { Offer::take(&mut motion, false); }
        if variant == 1 { paint.set_workload(true, false, true); }
        if variant == 2 { paint.resume_segment(&mut ui, path[5]); }
        else { paint.point(&mut ui, path[5]); }
        for &p in &path[6..] { paint.point(&mut ui, p); }
        let through = if variant >= 6 { 4 } else { 1 };
        assert_eq!(paint.trails[0].points, path);
        assert_eq!(paint.trails[0].sent, through + 1);
        Offer::take(&mut motion, false);
        assert_eq!(motion.points, path[1..=through]);
        assert!(!motion.end && motion.up.is_none());
    }
}

#[test]
fn no_extension_after_worker_take_on_a_gap_or_on_an_unconstrained_device() {
    for variant in 0..7 {
        let depth = if variant == 4 { Depth::Eight } else { Depth::Sixteen };
        let size = if variant == 5 { 1024. } else { 2048. };
        let (mut paint, mut ui, inbox) = opening(depth, size, true, true);
        if variant != 3 { paint.opening_budget(Some((192, 512, false))); }
        let _down = inbox.try_recv().unwrap();
        paint.point(&mut ui, point(1));
        paint.dispatch(&ui);
        let mut batch = inbox.try_recv().unwrap();
        if variant == 0 { Offer::start(&mut batch); }
        if variant == 1 { paint.set_workload(true, false, true); }
        paint.point(&mut ui, point(2));
        paint.point(&mut ui, point(3));
        if variant == 2 { paint.resume_segment(&mut ui, point(4)); }
        else { paint.point(&mut ui, point(4)); }
        let through = if variant == 6 { 5 } else { 2 };
        assert_eq!(paint.trails[0].sent, through);
        let _work = Offer::start(&mut batch);
        assert_eq!(batch.offset, 1);
        assert_eq!(batch.points, (1..through as u64).map(point).collect::<Vec<_>>());
        assert!(!batch.end && batch.up.is_none());
        #[cfg(feature = "diagnostics")]
        assert_eq!(_work.lift_suffix.map(|p| p.0), (variant == 6).then_some(2));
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
            1 => paint.resume_segment(&mut ui, point(4)),
            _ => for i in 4..271 { paint.point(&mut ui, point(i)); },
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

#[test]
fn blocking_flush_releases_only_invisible_wide_snapshots_and_keeps_the_final_edit() {
    for (size, compact, single) in [(1024., true, true), (256., true, true),
                                    (1024., false, true), (1024., true, false)] {
        let (mut paint, mut ui, start, mut next) = fixture(Depth::Sixteen, size, single, compact);
        let (doc, spec, _) = start.init.as_deref().unwrap();
        let mut writer = Editor::new(doc.clone());
        assert!(writer.begin(spec.clone()));
        writer.push(point(0));
        let reply = report(&mut writer, &start, None);
        let prefix = reply.pixels.clone();
        let mut timing = Timing::default();
        paint.acknowledge(&mut ui, &mut timing, reply);
        let original = doc.current_plane();
        assert!(!original.same(&prefix));
        paint.release_flush_prefix(&mut ui);
        assert!(ui.doc().current_plane().same(&prefix));
        let up = point(4);
        paint.release_at(&mut ui, up, Instant::now());
        // The normal release still shows the down, even if the up was joined.
        assert!(ui.doc().current_plane().same(&prefix));
        paint.release_flush_prefix(&mut ui);
        let release = compact && single && size >= 1024.;
        assert_eq!(ui.doc().current_plane().same(original), release);
        assert_eq!(ui.doc().current_plane().same(&prefix), !release);
        assert!(ui.drawing() && !ui.can_undo());
        if !release { continue; }
        Offer::start(&mut next);
        assert!(next.end && next.up == Some(up));
        for &p in &next.points { writer.push(p); }
        assert!(writer.end_at(up));
        paint.acknowledge(&mut ui, &mut timing, report(&mut writer, &next, Some(true)));
        same(ui.doc().current_plane(), writer.doc().current_plane());
        assert!(!ui.drawing() && paint.committed == 1);
        assert!(ui.undo() && !ui.can_undo());
        same(ui.doc().current_plane(), original);
        assert!(ui.redo() && !ui.can_redo());
        same(ui.doc().current_plane(), writer.doc().current_plane());
        let mut down = Editor::new(doc.clone());
        assert!(down.begin(spec.clone()));
        down.push(point(0));
        same(&prefix, down.doc().current_plane());
    }
}

#[test]
fn a_long_join_requires_visible_motion_and_reissues_unused_input_exactly_once() {
    for (queued, extra, changed) in [
        (21, 6, true), (21, 6, false), (27, 0, false), (32, 0, true),
        (32, 1, true), (33, 1, true), (2, 29, false), (2, 30, true),
    ] {
        let (mut paint, mut ui, inbox) = opening(Depth::Sixteen, 2048., true, true);
        paint.opening_budget(Some((192, 512, false)));
        let down = inbox.try_recv().unwrap();
        for n in 1..=4 { paint.point(&mut ui, point(n)); }
        let mut motion = inbox.try_recv().unwrap();
        Offer::start(&mut motion);
        assert_eq!(motion.points.len(), 4);
        let through = 5 + queued;
        let total = through + extra;
        for n in 5..through { paint.point(&mut ui, point(n as u64)); }
        let first = report(&mut ui, &down, None);
        let mut timing = Timing::default();
        paint.acknowledge(&mut ui, &mut timing, first);
        paint.dispatch(&ui);
        let mut tail = inbox.try_recv().unwrap();
        assert_eq!((tail.offset, tail.points.len()), (5, queued));
        assert_eq!(tail.offer.is_some(), queued <= 32);
        for n in through..total { paint.point(&mut ui, point(n as u64)); }
        let up = point(total as u64);
        paint.release_at(&mut ui, up, Instant::now());
        let offered = queued + extra <= 32;
        assert_eq!(paint.trails[0].seal_sent, offered);
        let prefix = report(&mut ui, &motion, None);
        paint.acknowledge(&mut ui, &mut timing, prefix);
        paint.dispatch(&ui);
        assert_eq!(paint.trails[0].in_flight, if offered { 1 } else { 2 });
        let _work = Offer::take(&mut tail, changed);
        let joined = offered && changed;
        assert_eq!(tail.end, joined);
        #[cfg(feature = "diagnostics")]
        assert_eq!(_work.lift_suffix.map(|x| x.0), (joined && extra > 0).then_some(through));
        let mut all = tail.points.clone();
        if !joined {
            assert!(tail.up.is_none());
            assert_eq!(tail.points.len(), queued);
            let original = report(&mut ui, &tail, None);
            paint.acknowledge(&mut ui, &mut timing, original);
            paint.dispatch(&ui);
            tail = inbox.try_recv().unwrap();
            assert_eq!(tail.offset, through);
            all.extend_from_slice(&tail.points);
        }
        assert!(tail.end && tail.up == Some(up));
        assert_eq!(all, (5..total as u64).map(point).collect::<Vec<_>>());
        assert_eq!(paint.trails[0].in_flight, 1);
        assert_eq!(paint.trails[0].sent, total);
        assert!(inbox.try_recv().is_err());
        let done = report(&mut ui, &tail, Some(false));
        paint.acknowledge(&mut ui, &mut timing, done);
        assert_eq!(paint.committed, 1);
        assert_eq!(timing.commit.count(), 1);
        assert!(!paint.busy() && inbox.try_recv().is_err());
    }
}
