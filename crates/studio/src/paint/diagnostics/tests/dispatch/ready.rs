//! The two arms have identical packet splitting, wake coalescing and input
//! cadence. Only the handling of a worker notification differs. The host
//! harness waits instead of the Android Looper. Its callback never waits.
use super::*;
use crate::paint::{Lane as WorkerLane, Packet};
use crate::wake::Wake;
use mousedraw_canvas::Change;
use std::sync::{Arc, mpsc::{Receiver, sync_channel}};

pub(super) struct Notifications {
    pub(super) wake: Wake,
    receiver: Receiver<()>,
    replenish: bool,
    events: usize,
    forwarded: usize,
    callback_us: Vec<u128>,
}
impl Notifications {
    fn new(replenish: bool) -> Self {
        let (sender, receiver) = sync_channel(1);
        let wake = Wake::default();
        wake.bind(Arc::new(move || { let _ = sender.try_send(()); }));
        // Drop the initial bind notification, not a worker reply.
        receiver.try_recv().unwrap();
        wake.begin();
        Self { wake, receiver, replenish, events: 0, forwarded: 0, callback_us: Vec::new() }
    }
    fn ready(&mut self, worker: &mut Paint, editor: &mut Editor, timing: &mut Timing) {
        let start = Instant::now();
        let previous = worker.trails.front().map_or(0, |t| t.sent);
        if self.replenish {
            worker.packet_complete(editor, timing, start);
        }
        let elapsed = start.elapsed();
        self.events += 1;
        self.forwarded += usize::from(worker.trails.front().is_some_and(|t| t.sent > previous));
        self.callback_us.push(elapsed.as_micros());
    }
    pub(super) fn wait_until(&mut self, deadline: Instant, worker: &mut Paint, editor: &mut Editor,
                             timing: &mut Timing) {
        while let Some(delay) = deadline.checked_duration_since(Instant::now()) {
            if self.receiver.recv_timeout(delay).is_err() { break; }
            // A due input packet (including the real lift) is delivered
            // first. The frame then drains the pending replies as usual.
            if Instant::now() >= deadline { break; }
            self.ready(worker, editor, timing);
        }
    }
}

#[test]
fn coalesced_wake_sends_a_waiting_hardware_lift_once_without_a_mid_callback_commit() {
    let (tx, inbox) = sync_channel(2);
    let (out, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(WorkerLane { tx, rx, redirect: None }));
    let mut notifications = Notifications::new(true);
    let mut editor = Editor::new(Document::new(640, 384, Depth::Sixteen).unwrap());
    let mut timing = Timing::default();
    let mut spec = stroke();
    spec.brush.shape = mousedraw_ink::Program::Pencil.shape();
    assert!(paint.start(&mut editor, spec, point(0)));
    for i in 1..7 { paint.point(&mut editor, point(i)); }
    paint.release_at(&mut editor, point(7), Instant::now());
    let first = inbox.try_recv().unwrap();
    let moves = inbox.try_recv().unwrap();
    assert_eq!((first.points.len(), moves.points.len()), (1, 4));
    // A callback without an available packet cannot wait on the worker.
    notifications.ready(&mut paint, &mut editor, &mut timing);
    assert!(inbox.try_recv().is_err());
    let pixels = editor.doc().current_plane().clone();
    let reply = |ack, sealed| {
        assert!(out.try_send(Packet { id: first.id, ack, sealed,
            change: Change::None, pixels: pixels.clone(), work: None, completed: Instant::now()
        }).is_ok());
    };
    reply(1, None);
    for _ in 0..10 { notifications.wake.notify(); }
    notifications.receiver.try_recv().unwrap();
    assert!(notifications.receiver.try_recv().is_err());
    notifications.ready(&mut paint, &mut editor, &mut timing);
    let final_batch = inbox.try_recv().unwrap();
    assert_eq!(final_batch.points, [point(5), point(6)]);
    assert_eq!(final_batch.up, Some(point(7)));
    assert!(final_batch.end);
    reply(5, None);
    reply(7, Some(false));
    notifications.ready(&mut paint, &mut editor, &mut timing);
    assert!(inbox.try_recv().is_err());
    assert!(editor.drawing() && paint.busy() && paint.committed == 0);
    paint.poll(&mut editor, &mut timing);
    assert_eq!((paint.committed, timing.commit.count()), (1, 1));
    assert!(!paint.busy() && !editor.drawing());
}

#[test]
#[ignore = "separate release A/B for a simulated Android notification loop, real host worker"]
fn real_worker_wake_16bit_ab() {
    let doc = Document::new(640, 384, Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    for packet in [2, 24] {
        let mut arms = [false, true].map(|replenish| {
            let mut n = Notifications::new(replenish);
            let mut worker = Paint::with_wake(n.wake.clone());
            scheduled(&mut worker, &doc, &reference, packet, Some(&mut n));
            n.events = 0;
            n.forwarded = 0;
            n.callback_us.clear();
            worker.diagnostics.begin();
            (worker, n)
        });
        for round in 0..TRIALS {
            for arm in [round % 2, 1 - round % 2] {
                let (worker, n) = &mut arms[arm];
                scheduled(worker, &doc, &reference, packet, Some(n));
            }
        }
        for (worker, n) in &mut arms {
            let run = worker.diagnostics.session().unwrap();
            run.stop();
            let row = &run.stats.lanes[0];
            assert_eq!(row.point_worker.n, (MOVES * TRIALS) as u64);
            assert_eq!(row.point_adoption.n, row.point_worker.n);
            assert_eq!(row.batch_seal_compute.n, TRIALS as u64);
            assert_eq!(row.changes, TRIALS as u64);
            n.callback_us.sort_unstable();
            let p99 = n.callback_us.get((99 * n.events).div_ceil(100).saturating_sub(1));
            println!("wake_ab replenish={} packet={packet} events={} refills={} callback_p99_us={p99:?} host_clock=true simulated_android_loop=true gpu=false exact_pixels=true {}",
                n.replenish, n.events, n.forwarded, serde_json::to_string(row).unwrap());
        }
    }
}
