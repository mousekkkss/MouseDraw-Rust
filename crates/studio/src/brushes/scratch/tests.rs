//! Drive the real packet processor manually to hold replies at the exact
//! cancellation boundary. A slow machine cannot change test ordering.
use super::*;
use std::time::Instant;

struct Harness {
    inbox: Receiver<Command>,
    out: SyncSender<Reply>,
    target: Target,
}

impl Harness {
    fn pause(sheet: &mut Sheet) -> Self {
        let (tx, inbox) = mpsc::sync_channel(2);
        let (out, rx) = mpsc::sync_channel(1);
        sheet.lane = Some(Worker { tx, rx, in_flight: false });
        Self { inbox, out, target: Target::default() }
    }
    fn next(&mut self) -> Box<Packet> {
        loop {
            match self.inbox.try_recv().unwrap() {
                Command::Draw(packet) => return packet,
                Command::Reset => self.target.clear(),
            }
        }
    }
    fn post(&mut self, sheet: &mut Sheet, reply: Reply) {
        assert!(self.out.try_send(reply).is_ok());
        sheet.pump();
    }
    fn drain(&mut self, sheet: &mut Sheet) {
        while sheet.needs_poll() {
            sheet.pump();
            if !sheet.needs_poll() { break; }
            let packet = self.next();
            assert!(packet.finish || packet.samples.len() <= 16);
            let reply = self.target.apply(packet);
            self.post(sheet, reply);
        }
        assert!(!sheet.failed);
    }
}

fn path(index: u64, count: u64) -> Vec<InkPoint> {
    (0..=count).map(|i| {
        let t = i as f32 / count as f32;
        let mut p = InkPoint::new(
            52.61 + 389.82 * t,
            75.5 + 25.25 * index as f32 + 44.9 * (5.73 * t).cos(),
            if i < count { 0.12 + 0.74 * (3.1 * t).sin() } else { 0. },
            index * 2_000_000 + i * 1937,
        );
        p.tilt_x = 0.31 * t;
        p.tilt_y = -0.73;
        p.azimuth = 5.21 * t;
        p
    }).collect()
}

fn enqueue(sheet: &mut Sheet, trial: Trial, brush: &Brush, raw: &[InkPoint]) {
    assert!(sheet.begin(trial, brush.clone(), Tool::Brush, 0.73));
    for (i, &p) in raw.iter().enumerate() { sheet.push(p, i + 1 == raw.len()); }
}

fn serial(target: &mut Editor, trial: Trial, brush: &Brush, seed: u64, points: &[InkPoint]) {
    assert!(target.begin(trial.spec(brush.clone(), Tool::Brush, seed, 0.73)));
    let (&up, moves) = points.split_last().unwrap();
    let mut dabs = Vec::new();
    for &p in moves {
        dabs.clear();
        target.push_into(p, &mut dabs);
    }
    target.end_at(up);
}

fn identical(a: &Document, b: &Document) {
    for y in 0..H {
        let mut x = 0;
        while x < W {
            let row = a.current_plane().row(x, y, W);
            assert_eq!(row, b.current_plane().row(x, y, W));
            x += row.len() as u32;
        }
    }
}

#[test]
fn a_stalled_worker_keeps_every_contact_and_only_one_packet_in_flight() {
    let trial = Trial::default();
    let mut sheet = Sheet::new(Tool::Brush, trial);
    let mut worker = Harness::pause(&mut sheet);
    let mut expected = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
    let paths = [path(0, 194), path(1, 68), path(2, 147)];
    for (i, raw) in paths.iter().enumerate() {
        let brush = Brush {
            size: [19., 143., 37.][i], opacity: 0.73, hardness: 0.68, spacing: 0.23,
            size_jitter: if i == 1 { 0. } else { 0.21 },
            ..Brush::studio_default(Tool::Brush)
        };
        let trial = Trial { sixteen: i != 1, rgb: [127, 43 + i as u8 * 31, 159], ..trial };
        enqueue(&mut sheet, trial, &brush, raw);
        serial(&mut expected, trial, &brush, sheet.seed, raw);
    }
    assert_eq!(sheet.queue.len(), 3);
    assert_eq!(sheet.cursor, 0);
    let first = worker.next();
    assert_eq!(first.samples.len(), 1);
    assert!(worker.inbox.try_recv().is_err());
    let reply = worker.target.apply(first);
    worker.post(&mut sheet, reply);
    for (i, raw) in paths.iter().enumerate() {
        let tail = worker.next();
        assert!(tail.finish && !tail.replay);
        assert_eq!(tail.start, usize::from(i == 0));
        assert_eq!(tail.initial.is_some(), i > 0);
        assert!(Arc::ptr_eq(&tail.samples, &sheet.queue[0].trace.samples));
        assert_eq!(tail.samples.as_slice(), raw.as_slice());
        let reply = worker.target.apply(tail);
        worker.post(&mut sheet, reply);
        assert_eq!(sheet.cursor, i + 1);
    }
    assert!(!sheet.needs_poll());
    assert_eq!(sheet.cursor, 3);
    assert!(sheet.queue.is_empty());
    for (i, path) in paths.iter().enumerate() {
        let trace = sheet.history[i+1].trace.as_ref().unwrap();
        assert!(trace.samples.as_slice() == path.as_slice());
        assert_eq!(trace.seed, trial.seed + i as u64 + 1);
    }
    identical(sheet.editor.doc(), expected.doc());
    sheet.step(false);
    sheet.step(true);
    identical(sheet.editor.doc(), expected.doc());
}

#[test]
fn trial_glaze_uses_the_last_completed_contact_and_replay_can_remove_it() {
    for sixteen in [false, true] {
        let red = Trial { sixteen, rgb: [255,0,0], ..Trial::default() };
        let green = Trial { rgb: [0,255,0], ..red };
        let mut brush = Brush { size: 8., hardness: 1., opacity: 0.5, pressure_size: false,
            ..Brush::studio_default(Tool::Brush) };
        brush.controls.deposition = Some(mousedraw_ink::Deposition { adhesion: 0.4, glaze: 1. });
        let points = [InkPoint::new(7.5,9.5,1.,1),InkPoint::new(7.5,9.5,0.,9000)];
        let mut sheet = Sheet::new(Tool::Brush, red);
        let mut worker = Harness::pause(&mut sheet);
        enqueue(&mut sheet, red, &brush, &points);
        enqueue(&mut sheet, green, &brush, &points);
        worker.drain(&mut sheet);
        let pixel = |s: &Sheet| s.editor.doc().current_plane().pixel(7,9);
        assert_eq!(pixel(&sheet), [65535,0,0,32768]);
        brush.controls.deposition = None;
        sheet.replay(green, brush);
        worker.drain(&mut sheet);
        let mixed = pixel(&sheet);
        assert_eq!(mixed[3],49152);
        assert!(mixed[0] > 0 && mixed[1] > mixed[0]);
        sheet.step(false);
        assert_eq!(pixel(&sheet), [65535,0,0,32768]);
        sheet.step(true);
        assert_eq!(pixel(&sheet), mixed);
    }
}

#[test]
fn stale_replay_is_discarded_after_edit_or_pen_down_and_never_replaces_history() {
    let trial = Trial::default();
    let brush = Brush::studio_default(Tool::Brush);
    let mut sheet = Sheet::new(Tool::Brush, trial);
    let mut worker = Harness::pause(&mut sheet);
    let points = path(0, 133);
    enqueue(&mut sheet, trial, &brush, &points);
    worker.drain(&mut sheet);
    let before = sheet.editor.doc().clone();
    let log = sheet.history[1].trace.as_ref().unwrap().samples.clone();
    let altered = Trial { rgb: [49, 253, 17], ..trial };
    sheet.replay(altered, brush.clone());
    let first = worker.next();
    assert!(first.replay && first.finish && Arc::ptr_eq(&first.samples, &log));
    let stale = worker.target.apply(first);
    assert!(stale.frame.is_some());
    sheet.check_replay(trial, &brush);
    worker.post(&mut sheet, stale);
    assert_eq!(sheet.cursor, 1);
    identical(sheet.editor.doc(), &before);

    sheet.replay(altered, brush.clone());
    let obsolete = worker.next();
    let aborted = path(1, 117);
    assert!(sheet.begin(trial, brush.clone(), Tool::Brush, 0.73));
    sheet.push(aborted[0], false);
    assert_eq!(obsolete.ticket.strong_count(), 0);
    let result = worker.target.apply(obsolete);
    assert!(result.frame.is_none());
    worker.post(&mut sheet, result);
    for &p in &aborted[1..] { sheet.push(p, false); }
    let current = worker.next();
    let partial = worker.target.apply(current);
    worker.post(&mut sheet, partial);
    sheet.cancel();
    worker.drain(&mut sheet);
    identical(sheet.editor.doc(), &before);
    assert_eq!(sheet.history.len(), 2);

    sheet.replay(altered, brush.clone());
    worker.drain(&mut sheet);
    let mut expected = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
    serial(&mut expected, altered, &brush, trial.seed + 1, &points);
    identical(sheet.editor.doc(), expected.doc());
    assert_eq!(sheet.history.len(), 2);
    assert!(Arc::ptr_eq(&sheet.history[1].trace.as_ref().unwrap().samples, &log));
}

#[test]
fn channel_loss_retries_from_the_committed_base_and_cancel_only_drops_the_live_contact() {
    let trial = Trial::default();
    let brush = Brush::studio_default(Tool::Brush);
    let mut sheet = Sheet::new(Tool::Brush, trial);
    let mut worker = Harness::pause(&mut sheet);
    let raw = path(0, 48);
    enqueue(&mut sheet, trial, &brush, &raw);
    let initial = worker.next();
    let reply = worker.target.apply(initial);
    worker.post(&mut sheet, reply);
    assert!(sheet.begin(trial, brush.clone(), Tool::Brush, 0.73));
    sheet.push(InkPoint::new(4., 7., 0.71, 40_000), false);
    sheet.cancel();
    assert_eq!(sheet.queue.len(), 1);
    assert!(sheet.queue[0].released);
    drop(worker);
    sheet.pump();
    assert!(sheet.failed);
    let mut second = Harness::pause(&mut sheet);
    sheet.retry();
    second.drain(&mut sheet);
    let mut expected = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
    serial(&mut expected, trial, &brush, trial.seed + 1, &raw);
    assert_eq!(sheet.cursor, 1);
    identical(sheet.editor.doc(), expected.doc());
}

fn wide_image() -> Brush {
    let mut brush = Brush {
        size: 360., opacity: 0.79, spacing: 0.14,
        ..Brush::studio_default(Tool::Brush)
    };
    brush.tip = mousedraw_ink::Texture::colored(237, 169, (0..237*169).map(|i| {
        let a = (i as u16).wrapping_mul(2119);
        [!a, a.rotate_left(1), a, a]
    }).collect());
    assert!(brush.tip.is_some());
    brush
}

#[test]
#[ignore = "synthetic foreground dispatch vs synchronous rendering, release only"]
fn paired_tryout_dispatch() {
    let trial = Trial::default();
    let brush = wide_image();
    let raw = path(0, 512);
    let mut times = [Vec::new(), Vec::new(), Vec::new()];
    for cycle in 0..13 {
        let mut sheet = Sheet::new(Tool::Brush, trial);
        let mut worker = Harness::pause(&mut sheet);
        let mut expected = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
        let clock = Instant::now();
        serial(&mut expected, trial, &brush, trial.seed + 1, &raw);
        let synchronous = clock.elapsed().as_nanos();
        let clock = Instant::now();
        enqueue(&mut sheet, trial, &brush, &raw);
        let queued = clock.elapsed().as_nanos();
        worker.drain(&mut sheet);
        identical(sheet.editor.doc(), expected.doc());
        let clock = Instant::now();
        sheet.replay(trial, brush.clone());
        let replay = clock.elapsed().as_nanos();
        worker.drain(&mut sheet);
        identical(sheet.editor.doc(), expected.doc());
        if cycle >= 2 {
            for (series, ns) in times.iter_mut().zip([synchronous, queued, replay]) { series.push(ns); }
        }
    }
    for series in &mut times { series.sort_unstable(); }
    println!("measurement tryout_dispatch samples={} repetitions=11 sync_render_p50_ns={} queued_input_p50_ns={} replay_request_p50_ns={} sync_render_p95_ns={} queued_input_p95_ns={} replay_request_p95_ns={}",
        raw.len(), times[0][5], times[1][5], times[2][5], times[0][10], times[1][10], times[2][10]);
}

fn observe(sheet: &Sheet, lifts: &[Instant], accepted: &mut Vec<u128>) {
    assert!(!sheet.failed);
    if sheet.cursor == accepted.len() { return; }
    // pump() consumes at most one reply. This records the first instant
    // that history exposes this contact, even during the next pen-down.
    assert_eq!(sheet.cursor, accepted.len() + 1);
    accepted.push(lifts[accepted.len()].elapsed().as_nanos());
}

fn burst(
    trial: Trial, brush: &Brush, paths: &[Vec<InkPoint>], expected: &[Document],
    worker: &mut Option<Worker>,
) -> Vec<u128> {
    let mut sheet = Sheet::new(Tool::Brush, trial);
    sheet.lane = worker.take();
    let mut lifts = Vec::with_capacity(paths.len());
    let mut accepted = Vec::with_capacity(paths.len());
    for raw in paths {
        assert!(sheet.begin(trial, brush.clone(), Tool::Brush, 0.73));
        let (&up, moves) = raw.split_last().unwrap();
        for &p in moves {
            sheet.push(p, false);
            observe(&sheet, &lifts, &mut accepted);
        }
        lifts.push(Instant::now());
        sheet.push(up, true);
        observe(&sheet, &lifts, &mut accepted);
    }
    // The benchmark emulates immediate wake handling. Include all
    // queueing, worker draws and history updates but no display refresh.
    while sheet.needs_poll() {
        sheet.pump();
        observe(&sheet, &lifts, &mut accepted);
        if let Some(w) = &sheet.lane && w.in_flight {
            let reply = w.rx.recv_timeout(Duration::from_secs(30)).unwrap();
            sheet.accept(reply);
            observe(&sheet, &lifts, &mut accepted);
        }
    }
    assert_eq!(accepted.len(), paths.len());
    assert_eq!(sheet.history.len(), paths.len() + 1);
    for (i, log) in sheet.history.iter().skip(1).enumerate() {
        let t = log.trace.as_ref().unwrap();
        assert_eq!(t.seed, trial.seed + i as u64 + 1);
        assert_eq!(t.samples.as_slice(), paths[i].as_slice());
        identical(&log.document, &expected[i]);
    }
    *worker = sheet.lane.take();
    accepted
}

fn reference_burst(trial: Trial, brush: &Brush, paths: &[Vec<InkPoint>]) -> Vec<Document> {
    let mut serial_sheet = make_base(W, H, Tool::Brush, trial.bg, trial.rgb);
    paths.iter().enumerate().map(|(i, raw)| {
        serial(&mut serial_sheet, trial, brush, trial.seed + i as u64 + 1, raw);
        serial_sheet.doc().clone()
    }).collect()
}

fn burst_paths(count: u64) -> Vec<Vec<InkPoint>> {
    (0..8).map(|i| {
        let mut raw = path(i, count);
        for p in &mut raw {
            if i >= 4 { p.y -= 93.625; }
            if i % 2 != 0 { p.x = W as f32 - p.x; }
        }
        raw
    }).collect()
}

#[test]
fn eight_contacts_retain_each_actual_release_and_exact_history_snapshot() {
    let paths = burst_paths(96);
    let trial = Trial::default();
    let brush = Brush {
        size: 23., opacity: 0.79, pressure_smoothing: 0.54, stabilization: 0.71,
        size_jitter: 0.17, spacing: 0.27,
        ..Brush::studio_default(Tool::Brush)
    };
    let expected = reference_burst(trial, &brush, &paths);
    let mut worker = Some(Worker::start().unwrap());
    assert_eq!(burst(trial, &brush, &paths, &expected, &mut worker).len(), 8);
}

#[test]
#[ignore = "synthetic lift to scratch history with real worker, release only"]
fn paired_tryout_dispatch_delivery() {
    let paths = burst_paths(512);
    let brush = wide_image();
    let trial = Trial::default();
    let expected = reference_burst(trial, &brush, &paths);
    let mut workers = [false, true].map(|on| Some(Worker::launch(Some(on)).unwrap()));
    let mut series = [(); 2].map(|_| vec![Vec::new(); paths.len()]);
    for cycle in 0..13 {
        for index in [cycle % 2, 1 - cycle % 2] {
            let times = burst(trial, &brush, &paths, &expected, &mut workers[index]);
            if cycle >= 2 {
                for (row, ns) in series[index].iter_mut().zip(times) { row.push(ns); }
            }
        }
    }
    for (index, per_contact) in series.iter_mut().enumerate() {
        for (i, row) in per_contact.iter_mut().enumerate() {
            row.sort_unstable();
            println!("measurement tryout_delivery contact={} burst=8 samples={} repetitions={} up_to_accept_p50_ns={} up_to_accept_p95_ns={} lanes={}",
                i + 1, paths[i].len(), row.len(), row[5], row[10], index + 1);
        }
    }
}
