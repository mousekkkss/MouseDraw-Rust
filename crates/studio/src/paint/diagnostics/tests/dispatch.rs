//! Opt-in host measurements. The production raster lane and clocks are
//! real. Input packets, 120 Hz frame opportunities and the brush are
//! generated. No preview GPU path, surface, display or hardware input.
use super::*;
mod ready;

const MOVES: usize = 48;
const TRIALS: usize = 8;

fn point(n: usize) -> InkPoint {
    let angle = n as f32 * 0.17;
    let mut p = InkPoint::new(
        210.25 + 4.125 * n as f32,
        192.5 + 15.5 * angle.sin(),
        if n == MOVES { 0.02 } else { 0.63 + 0.13 * angle.cos() },
        10_000 + n as u64 * 4167,
    );
    p.tilt_x = 0.18 * angle.cos();
    p.tilt_y = 0.29 * angle.sin();
    p
}

fn stroke() -> StrokeSpec {
    let brush = mousedraw_ink::Brush {
        size: 480., opacity: 0.83, hardness: 0.53, flow: 0.24, spacing: 0.012,
        stabilization: 0.04, pressure_size: true, texture_strength: 0.71,
        texture_angle: 0.25,
        texture: mousedraw_ink::Texture::new(7, 5,
            (0..35u16).map(|i| i.wrapping_mul(8819)).collect()),
        ..Default::default()
    };
    StrokeSpec { brush: brush.at_contact(Tool::Brush, true),
        tool: Tool::Brush, seed: 307, color: [26773, 47466, 120, 65535] }
}

fn expected(doc: &Document) -> Editor {
    let mut reference = Editor::new(doc.clone());
    assert!(reference.begin(stroke()));
    for n in 0..MOVES { reference.push(point(n)); }
    assert!(reference.end_at(point(MOVES)));
    reference
}

fn run(worker: &mut Paint, doc: &Document, reference: &Editor, packet: usize) {
    scheduled(worker, doc, reference, packet, None);
}

fn scheduled(worker: &mut Paint, doc: &Document, reference: &Editor, packet: usize,
             notifications: Option<&mut ready::Notifications>) {
    at_refresh(worker, doc, reference, packet, notifications, 120);
}

fn at_refresh(worker: &mut Paint, doc: &Document, reference: &Editor, packet: usize,
              mut notifications: Option<&mut ready::Notifications>, hz: usize) {
    worker.set_refresh(hz as f32);
    let frame = Duration::from_nanos(1_000_000_000 / hz as u64);
    let mut editor = Editor::new(doc.clone());
    let mut timing = Timing::default();
    let spec = stroke();
    let start = Instant::now();
    let mut deadline = start;
    let mut next = 0;
    let mut tick = 0;
    while next <= MOVES || worker.busy() {
        assert!(start.elapsed() < Duration::from_secs(20), "stalled raster lane");
        if let Some(n) = notifications.as_deref_mut() {
            n.wait_until(deadline, worker, &mut editor, &mut timing);
        } else if let Some(wait) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(wait);
        }
        let prior = next;
        let available = tick * 240 / hz;
        // A nominal dispatch threshold does not determine how many
        // records are left when the lift arrives. The controlled arm
        // explicitly keeps the last k samples in that hardware callback.
        let fixed = notifications.as_ref().is_some_and(|n| n.fixed_lift);
        let available = if fixed && (available < MOVES || next <= MOVES - packet) {
            available.min(MOVES - packet)
        } else { available };
        if next == 0 || (fixed && available >= next) || available >= next + packet - 1 || available >= MOVES {
            let records = (available.min(MOVES) + 1).saturating_sub(next);
            if available >= MOVES && notifications.as_ref().is_some_and(|n|n.terminal)
                && (13..=48).contains(&records)
            {
                assert!(worker.begin_lift_history(records));
                let notify = notifications.as_deref_mut().unwrap();
                notify.lifts += 1;
                if fixed { assert_eq!(records, packet); }
            } else if notifications.as_deref_mut().is_some_and(|n| n.hold_packet(records)) {
                if records <= 12 {
                    assert!(worker.begin_native_history(records));
                } else {
                    // Experimental long-packet arm, only in this replay.
                    worker.native_history = records;
                }
            }
            while next <= available.min(MOVES) {
                let p = point(next);
                let received = Instant::now();
                let phase = match next {
                    0 => {
                        assert!(worker.start(&mut editor, spec.clone(), p));
                        Phase::Down
                    }
                    MOVES => {
                        worker.release_at(&mut editor, p, received);
                        Phase::Up
                    }
                    _ => {
                        worker.point(&mut editor, p);
                        Phase::Move
                    }
                };
                worker.observe_input(event(phase, next as u64), received, 1);
                next += 1;
            }
        }
        if next != prior {
            worker.packet_complete(&mut editor, &mut timing, Instant::now());
        }
        let now = Instant::now();
        worker.before_acquire(&mut editor, &mut timing);
        if let Some(n) = notifications.as_deref_mut() {
            n.wake.begin();
        }
        worker.poll(&mut editor, &mut timing);
        worker.before_canvas(&mut editor, &mut timing);
        // The editor revision is available for submission. No GPU command
        // or panel scanout is implied by this synthetic frame boundary.
        worker.diagnostics.canvas(1, editor.revision(), editor.doc().active);
        let end = Instant::now();
        worker.diagnostics.present(Frame {
            start: now, acquiring: now, acquired: now, rendered: end, submitted: end,
            returned: end, active: true, refresh: hz as f32,
        });
        tick += 1;
        deadline += frame;
        while deadline + frame <= end {
            tick += 1;
            deadline += frame;
        }
    }
    assert!(worker.worker_available());
    assert_eq!(timing.commit.count(), 1);
    for y in 0..384 {
        for x in (0..640).step_by(128) {
            assert_eq!(editor.doc().current_plane().row(x, y, 640),
                reference.doc().current_plane().row(x, y, 640));
        }
    }
    assert!(editor.undo() && !editor.can_undo());
    assert!(editor.doc().current_plane().is_empty());
}

#[test]
#[ignore = "release A/B: generated 16-bit input, real raster timing, synthetic display clock"]
fn real_worker_slow_16bit_dispatch_ab() {
    let doc = Document::new(640, 384, Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    let mut workers = [Paint::default(), Paint::default()];
    workers[0].legacy_dispatch = true;
    for packet in [2, 24] {
        for worker in &mut workers {
            run(worker, &doc, &reference, packet);
            worker.diagnostics.begin();
        }
        for round in 0..TRIALS {
            for arm in [round % 2, 1 - round % 2] {
                run(&mut workers[arm], &doc, &reference, packet);
            }
        }
        for (worker, mode) in workers.iter_mut().zip(["whole", "adaptive"]) {
            let session = worker.diagnostics.session().unwrap();
            session.stop();
            let row = &session.stats.lanes[0];
            assert_eq!(row.lifts, TRIALS as u64);
            assert_eq!(row.changes, row.lifts);
            assert_eq!(row.point_worker.n, (MOVES * TRIALS) as u64);
            assert_eq!(row.point_dispatch.n, row.point_worker.n);
            assert_eq!(row.point_start.n, row.point_worker.n);
            assert_eq!(row.point_adoption.n, row.point_worker.n);
            assert_eq!(row.batch_queue.n, row.worker_batches);
            assert_eq!(row.batch_seal_compute.n, row.lifts);
            assert_eq!(row.point_progress_dropped, 0);
            println!("worker_ab mode={mode} packet={packet} host_clock=true synthetic_frame_hz=120 gpu=false exact_pixels=true {}",
                serde_json::to_string(row).unwrap());
        }
    }
}
