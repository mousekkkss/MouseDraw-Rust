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
                Command::Reset => self.target.editor = None,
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
            assert!(packet.replay || packet.samples.len() <= 16);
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
    worker.drain(&mut sheet);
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

#[test]
#[ignore = "synthetic foreground dispatch vs synchronous rendering, release only"]
fn paired_tryout_dispatch() {
    let trial = Trial::default();
    let mut brush = Brush {
        size: 360., opacity: 0.79, spacing: 0.14,
        ..Brush::studio_default(Tool::Brush)
    };
    brush.tip = mousedraw_ink::Texture::colored(237, 169, (0..237*169).map(|i| {
        let a = (i as u16).wrapping_mul(2119);
        [!a, a.rotate_left(1), a, a]
    }).collect());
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
