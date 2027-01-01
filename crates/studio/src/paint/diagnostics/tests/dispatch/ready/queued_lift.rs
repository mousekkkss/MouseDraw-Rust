//! Same real compact worker in both arms, with a reproducible scheduling
//! boundary before the second packet starts. This measures a queued burst,
//! not the likelihood of that burst, a hardware pen, or panel scanout.
use super::*;
use crate::paint::diagnostics::matrix::Series;
use mousedraw_canvas::{Tiles, rgba8};
use mousedraw_ink::{Brush, Texture};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const WIDTH: u32 = 384;
const HEIGHT: u32 = 256;
const STAGES: [&str; 4] = ["blank", "down", "first_four", "final"];

fn rows(plane: &Tiles) -> impl Iterator<Item = &[[u16; 4]]> {
    (0..HEIGHT).flat_map(move |y| {
        (0..WIDTH).step_by(128).map(move |x| plane.row(x, y, WIDTH))
    })
}

fn digest(plane: &Tiles) -> String {
    let mut hash = Sha256::new();
    for row in rows(plane) {
        assert_eq!(row.len(), 128);
        hash.update(bytemuck::cast_slice::<_, u8>(row));
    }
    format!("{:x}", hash.finalize())
}

fn visible_change(a: &Tiles, b: &Tiles) -> bool {
    rows(a).flatten().zip(rows(b).flatten()).any(|(&a, &b)| {
        let (a, b) = (rgba8(a), rgba8(b));
        a != b && (a[3] != 0 || b[3] != 0)
    })
}

struct Case {
    doc: Document,
    spec: StrokeSpec,
    input: Vec<InkPoint>,
    planes: [Tiles; 4],
    hashes: [String; 4],
}

impl Case {
    fn new(depth: Depth, moves: usize) -> Self {
        let doc = Document::new(WIDTH, HEIGHT, depth).unwrap();
        let spec = StrokeSpec {
            tool: Tool::Brush, seed: 727, color: [14088, 9344, 452, 61579],
            brush: Brush {
                size: 1024., opacity: 0.79, spacing: 0.12, stabilization: 0.,
                tip: Texture::colored(17, 11, (0..187u16).map(|i| {
                    [i * 89, i * 191, i * 304, i.wrapping_mul(4221)]
                }).collect()),
                ..Brush::studio_default(Tool::Brush)
            },
        };
        // Generate the actual sensor words once. Both arms and the scalar
        // oracle use these exact values, including the independent up.
        let input: Vec<_> = (0..=moves + 1).map(|i| InkPoint {
            x: 35.5 + ((i * 37) % 480).abs_diff(240) as f32 * 1.2,
            y: 42.25 + ((i * 17) % 288).abs_diff(144) as f32,
            pressure: if i > moves { 0. } else { 0.57 + (i % 7) as f32 * 0.052 },
            tilt_x: -0.11, tilt_y: (i % 13) as f32 * 0.016,
            azimuth: (i % 9) as f32 * 0.31, time_us: 1000 + i as u64 * 4167,
        }).collect();
        let mut reference = Editor::new(doc.clone());
        assert!(reference.begin(spec.clone()));
        reference.push(input[0]);
        let down = reference.doc().current_plane().clone();
        for &p in &input[1..=4] { reference.push(p); }
        let prefix = reference.doc().current_plane().clone();
        for &p in &input[5..moves + 1] { reference.push(p); }
        assert!(reference.end_at(input[moves + 1]));
        let end = reference.doc().current_plane().clone();
        let blank = doc.current_plane().clone();
        assert!(visible_change(&blank, &down));
        assert!(visible_change(&down, &prefix) && visible_change(&down, &end));
        let planes = [blank, down, prefix, end];
        let hashes = planes.each_ref().map(digest);
        Self { doc, spec, input, planes, hashes }
    }

    fn check(&self, stage: usize, image: &Tiles) {
        for (actual, expected) in rows(image).zip(rows(&self.planes[stage])) {
            assert_eq!(actual, expected, "stage {}", STAGES[stage]);
        }
        assert_eq!(digest(image), self.hashes[stage]);
    }
}

#[derive(Default)]
struct Samples {
    down: Vec<u64>,
    motion: Vec<u64>,
    lift: Vec<u64>,
    total: Vec<u64>,
    callback: Vec<u64>,
    frames: [usize; 4],
    first_on_prefix: usize,
    joined: usize,
}

fn observe(paint: &mut Paint, p: InkPoint, phase: Phase, at: Instant) {
    paint.observe_input(Pointer {
        phase, source: Source::Pen, id: 182, time_us: p.time_us, x: p.x, y: p.y,
        pressure: p.pressure, tilt_x: p.tilt_x, tilt_y: p.tilt_y, azimuth: p.azimuth,
        buttons: u32::from(phase != Phase::Up),
    }, at, 1);
}

fn run_case(case: &Case, hz: u32, enabled: bool, worker: &mut Paint, notify: &mut Notifications,
            samples: &mut Samples) {
    let mut editor = Editor::new(case.doc.clone());
    let mut timing = Timing::default();
    let frame = Duration::from_nanos(1_000_000_000 / u64::from(hz));
    let (held, inbox) = sync_channel(1);
    let input = &case.input;
    let previous = worker.diagnostics.session().unwrap().stats.lanes[0].motion.n;
    let down = Instant::now();
    assert!(worker.start(&mut editor, case.spec.clone(), input[0]));
    observe(worker, input[0], Phase::Down, down);
    worker.packet_complete(&mut editor, &mut timing, Instant::now());
    assert!(!worker.trails[0].display.preview);
    // Down already went to the actual worker. Hold just the next packet in
    // an identical one-entry mailbox until the complete burst is delivered.
    let sender = std::mem::replace(&mut worker.lane.as_mut().unwrap().tx, held);
    assert!(!worker.begin_lift_history(input.len() - 1));
    let motion = Instant::now();
    for (index, &p) in input[1..input.len() - 1].iter().enumerate() {
        let at = if index == 0 { motion } else { Instant::now() };
        worker.point(&mut editor, p);
        observe(worker, p, Phase::Move, at);
    }
    let packet = inbox.try_recv().unwrap();
    assert_eq!((packet.offset, packet.points.len()), (1, 4));
    assert_eq!(packet.points.as_slice(), &input[1..5]);
    assert!(packet.offer.is_some() && worker.trails[0].offer.is_some());
    // The only intervention in the control arm: leave the original packet
    // untouched but withdraw the producer's ability to extend it.
    if !enabled { drop(worker.trails[0].offer.take()); }
    worker.lane.as_mut().unwrap().tx = sender;
    let up = *input.last().unwrap();
    let lifted = Instant::now();
    worker.release_at(&mut editor, up, lifted);
    let callback = lifted.elapsed();
    observe(worker, up, Phase::Up, lifted);
    // The second slot is still held. Only a successful handoff can have
    // sealed the trail before the down acknowledgement frees a slot.
    let trail = &worker.trails[0];
    let joined = trail.seal_sent;
    assert_eq!(joined, enabled && input.len() == 6);
    assert_eq!((trail.sent, trail.in_flight, trail.up), (5, 2, Some(up)));
    assert!(trail.offer.is_none());
    samples.joined += usize::from(joined);
    assert!(worker.lane.as_ref().unwrap().tx.try_send(packet).is_ok());
    worker.packet_complete(&mut editor, &mut timing, Instant::now());

    let mut images: [Option<Tiles>; 4] = Default::default();
    let mut first_down = None;
    let mut first_motion = None;
    let mut last_stage = 0;
    let mut deadline = down + frame;
    let finished = loop {
        assert!(down.elapsed() < Duration::from_secs(20), "stalled stroke");
        notify.wait_until(deadline, worker, &mut editor, &mut timing);
        let now = Instant::now();
        worker.before_acquire(&mut editor, &mut timing);
        notify.wake.begin();
        worker.poll(&mut editor, &mut timing);
        worker.before_canvas(&mut editor, &mut timing);
        worker.diagnostics.canvas(1, editor.revision(), editor.doc().active);
        let end = Instant::now();
        worker.diagnostics.present(Frame {
            start: now, acquiring: now, acquired: now, rendered: end, submitted: end,
            returned: end, active: true, refresh: hz as f32,
        });
        let stage = match worker.trails.front().map(|t| t.ack) {
            Some(0) => 0, Some(1) => 1, Some(5) if !joined => 2, None => 3,
            other => panic!("unexpected visible prefix {other:?}"),
        };
        assert!(stage >= last_stage);
        last_stage = stage;
        samples.frames[stage] += 1;
        images[stage].get_or_insert_with(|| editor.doc().current_plane().clone());
        if stage > 0 { first_down.get_or_insert(end); }
        let advanced = worker.diagnostics.session().unwrap().stats.lanes[0].motion.n > previous;
        assert_eq!(advanced, stage >= 2);
        if advanced && first_motion.is_none() {
            first_motion = Some(end);
            samples.first_on_prefix += usize::from(stage == 2);
        }
        if stage == 3 { break end; }
        deadline += frame;
        while deadline + frame <= end { deadline += frame; }
    };
    // Never hash or scan full rows during the measured loop. The plane
    // cannot change between acknowledgements from this one raster lane.
    for (stage, image) in images.iter().enumerate() {
        if let Some(image) = image { case.check(stage, image); }
    }
    assert!(worker.worker_available() && !worker.busy());
    assert_eq!(timing.commit.count(), 1);
    assert!(editor.undo() && !editor.can_undo());
    case.check(0, editor.doc().current_plane());
    assert!(editor.redo() && !editor.can_redo());
    case.check(3, editor.doc().current_plane());
    samples.down.push(first_down.unwrap().duration_since(down).as_micros() as u64);
    samples.motion.push(first_motion.unwrap().duration_since(motion).as_micros() as u64);
    samples.lift.push(finished.duration_since(lifted).as_micros() as u64);
    samples.total.push(finished.duration_since(down).as_micros() as u64);
    samples.callback.push(callback.as_micros() as u64);
}

fn exact(values: &[u64]) -> Value {
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let rank = |p: usize| sorted[(p * n).div_ceil(100) - 1];
    json!({
        "n": n, "p50": rank(50), "p95": (n >= 20).then(|| rank(95)),
        "p99": (n >= 100).then(|| rank(99)), "max": rank(100),
    })
}

fn histogram(series: &Series) -> Value {
    json!({
        "n": series.n, "p50": series.us(50), "p95": (series.n >= 20).then(|| series.us(95)),
        "p99": (series.n >= 100).then(|| series.us(99)), "max": series.max,
    })
}

fn compare(depth: Depth, moves: usize, hz: u32, rounds: usize) {
    let case = Case::new(depth, moves);
    let mut arms = [false, true].map(|enabled| {
        let mut notify = Notifications::new(true);
        let mut worker = Paint::with_wake(notify.wake.clone());
        worker.set_refresh(hz as f32);
        worker.set_workload(true, true, true);
        worker.diagnostics.begin();
        run_case(&case, hz, enabled, &mut worker, &mut notify, &mut Samples::default());
        // Discard the warm-up counters, retaining the same live raster lane.
        worker.diagnostics.begin();
        (worker, notify, Samples::default())
    });
    for round in 0..rounds {
        for arm in [round % 2, 1 - round % 2] {
            let (worker, notify, samples) = &mut arms[arm];
            run_case(&case, hz, arm == 1, worker, notify, samples);
        }
    }
    for (enabled, (mut worker, _, samples)) in [false, true].into_iter().zip(arms) {
        let run = worker.diagnostics.session().unwrap();
        run.stop();
        let row = &run.stats.lanes[0];
        let n = rounds as u64;
        let count = n * (moves + 1) as u64;
        let joined = samples.joined == rounds;
        assert_eq!(joined, enabled && moves == 4);
        assert_eq!(samples.joined, if joined { rounds } else { 0 });
        let packets = n * if joined { 2 } else { 3 };
        assert_eq!((row.strokes, row.lifts, row.changes, row.down.n), (n, n, n, n));
        assert_eq!((row.moves, row.motion.n), (count - n, count - n));
        assert_eq!((row.lift_worker.n, row.lift_projection.n, row.batch_seal_compute.n), (n, n, n));
        assert_eq!((row.point_dispatch.n, row.point_start.n, row.point_worker.n, row.point_adoption.n),
                   (count, count, count, count));
        assert_eq!((row.worker_batches, row.batch_queue.n, row.batch_compute.n, row.batch_delivery.n),
                   (packets, packets, packets, packets));
        assert_eq!((row.worker_points, row.drawn_by_raster, row.drawn_by_preview), (count, count, 0));
        assert_eq!((row.raw_merged, row.no_projection, row.raw_no_frame, row.point_progress_dropped),
                   (0, 0, 0, 0));
        let ops = &run.stats.operations;
        assert_eq!((ops.worker_resets, ops.dropped_observations, ops.unmatched_source), (0, 0, 0));
        assert_eq!((samples.motion.len(), samples.lift.len(), samples.frames[3]), (rounds, rounds, rounds));
        assert_eq!(run.stats.frames.all.n, samples.frames.iter().sum::<usize>() as u64);
        if joined { assert_eq!(samples.frames[2], 0); }
        assert!(samples.frames[2] >= samples.first_on_prefix);
        let stages = json!({
            "order": STAGES, "frames": samples.frames, "reference_sha256": case.hashes,
            "first_motion_on_prefix": samples.first_on_prefix,
            "first_motion_on_final": rounds - samples.first_on_prefix,
        });
        let points = json!({
            "dispatch": histogram(&row.point_dispatch), "start": histogram(&row.point_start),
            "worker": histogram(&row.point_worker), "adoption": histogram(&row.point_adoption),
        });
        let batches = json!({
            "queue": histogram(&row.batch_queue), "compute": histogram(&row.batch_compute),
            "delivery": histogram(&row.batch_delivery), "seal": histogram(&row.batch_seal_compute),
        });
        // The pair index is the same for A and B even when B ran first.
        let pairs: Vec<_> = samples.motion.iter().zip(&samples.lift).collect();
        let report = json!({
            "bits": if depth == Depth::Eight { 8 } else { 16 },
            "hz": hz, "moves": moves, "enabled": enabled, "joined": joined,
            "arm": if enabled { "policy" } else { "control" },
            "n": rounds, "order": "ABBA", "worker_batches": row.worker_batches,
            "host_worker": true, "held_second_packet": true, "simulated_frame": true,
            "gpu": false, "physical_pen": false, "exact_pixels": true,
            "stages": stages, "down_us": exact(&samples.down),
            "first_motion_us": exact(&samples.motion), "lift_projection_us": exact(&samples.lift),
            "down_to_final_us": exact(&samples.total), "release_callback_us": exact(&samples.callback),
            "point_histogram_us": points, "batch_histogram_us": batches,
            "first_motion_and_lift_us": pairs,
        });
        println!("lift_latency_ab {report}");
    }
}

#[test]
#[ignore = "paired release timing of generated lift bursts on a real host worker"]
fn queued_lift_latency_grid_ab() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for hz in [60, 120] {
            for moves in [4, 48, 255] {
                compare(depth, moves, hz, 2);
            }
        }
    }
}

#[test]
#[ignore = "100 contacts per arm for per-contact P95 and P99, generated input only"]
fn queued_lift_latency_repeat_ab() {
    compare(Depth::Sixteen, 48, 120, 100);
}
