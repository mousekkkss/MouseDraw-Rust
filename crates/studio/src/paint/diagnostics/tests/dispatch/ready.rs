//! Factorial comparison. Independently toggle resubmission on a worker
//! wake and deferral of intermediate dispatches in a known history packet.
//! The host harness waits instead of the Android Looper. Its callback
//! never waits. The packet has already arrived; no timer groups samples.
use super::*;
use crate::paint::{Lane as WorkerLane, Packet};
use crate::wake::Wake;
use mousedraw_canvas::Change;
use std::sync::{Arc, mpsc::{Receiver, sync_channel}};
mod queued_lift;

pub(super) struct Notifications {
    pub(super) wake: Wake,
    receiver: Receiver<()>,
    replenish: bool,
    grouped: bool,
    extended: bool,
    pub(super) terminal: bool,
    pub(super) fixed_lift: bool,
    pub(super) lifts: usize,
    groups: usize,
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
        Self { wake, receiver, replenish, grouped: false, extended: false, terminal: false, fixed_lift: false, lifts: 0, groups: 0,
            events: 0, forwarded: 0, callback_us: Vec::new() }
    }
    pub(super) fn hold_packet(&mut self, records: usize) -> bool {
        let hold = self.grouped && (6..=if self.extended {48} else {12}).contains(&records);
        self.groups += usize::from(hold);
        hold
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
    // Compare the actual sensor words sent. Recomputing sin/cos at a
    // constant index can differ by one ULP from runtime Windows libm.
    let input: [InkPoint; 8] = std::array::from_fn(point);
    assert!(paint.start(&mut editor, spec, input[0]));
    for &sample in &input[1..7] { paint.point(&mut editor, sample); }
    paint.release_at(&mut editor, input[7], Instant::now());
    let first = inbox.try_recv().unwrap();
    let moves = inbox.try_recv().unwrap();
    assert_eq!((first.points.len(), moves.points.len()), (1, 4));
    // A callback without an available packet cannot wait on the worker.
    notifications.ready(&mut paint, &mut editor, &mut timing);
    assert!(inbox.try_recv().is_err());
    let pixels = editor.doc().current_plane().clone();
    let reply = |ack, sealed| {
        assert!(out.try_send(Packet { refused: false, id: first.id, ack, sealed,
            change: Change::None, pixels: pixels.clone(), work: None, completed: Instant::now()
        }).is_ok());
    };
    reply(1, None);
    for _ in 0..10 { notifications.wake.notify(); }
    notifications.receiver.try_recv().unwrap();
    assert!(notifications.receiver.try_recv().is_err());
    notifications.ready(&mut paint, &mut editor, &mut timing);
    let final_batch = inbox.try_recv().unwrap();
    assert_eq!(final_batch.points, [input[5], input[6]]);
    assert_eq!(final_batch.up, Some(input[7]));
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
fn resident_history_preserves_11_moves_and_uses_the_second_slot_for_the_real_lift() {
    let (tx, inbox) = sync_channel(2);
    let (_out, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(WorkerLane { tx, rx, redirect: None }));
    let mut n = Notifications::new(true);
    n.grouped = true;
    assert!(!n.hold_packet(2) && !n.hold_packet(5) && !n.hold_packet(13));
    for count in [0, 5, 13, 24, 65] { assert!(!paint.begin_native_history(count)); }
    let mut editor = Editor::new(Document::new(640, 384, Depth::Sixteen).unwrap());
    assert!(n.hold_packet(12) && paint.begin_native_history(12));
    let input: [InkPoint; 13] = std::array::from_fn(point);
    assert!(paint.start(&mut editor, stroke(), input[0]));
    assert_eq!(inbox.try_recv().unwrap().points, [input[0]]);
    for &sample in &input[1..12] { paint.point(&mut editor, sample); }
    assert!(inbox.try_recv().is_err());
    // The down is still unacknowledged. Do not wait for its reply.
    paint.release_at(&mut editor, input[12], Instant::now());
    let batch = inbox.try_recv().unwrap();
    assert_eq!(batch.offset, 1);
    assert_eq!(batch.points.as_slice(), &input[1..12]);
    assert_eq!(batch.up, Some(input[12]));
    assert!(batch.end && inbox.try_recv().is_err());
}

#[test]
#[ignore = "separate release A/B for a simulated Android notification loop, real host worker"]
fn real_worker_wake_16bit_ab() {
    let doc = Document::new(640, 384, Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    for packet in [2, 12] {
        let variants = [(false, false), (true, false), (false, true), (true, true)];
        // Two-point traffic has no history group to defer.
        let count = if packet < 6 { 2 } else { 4 };
        let mut arms = variants[..count].iter().map(|&(replenish, grouped)| {
            let mut n = Notifications::new(replenish);
            n.grouped = grouped;
            let mut worker = Paint::with_wake(n.wake.clone());
            scheduled(&mut worker, &doc, &reference, packet, Some(&mut n));
            n.groups = 0;
            n.events = 0;
            n.forwarded = 0;
            n.callback_us.clear();
            worker.diagnostics.begin();
            (worker, n)
        }).collect::<Vec<_>>();
        for round in 0..TRIALS {
            for step in 0..count {
                // Reverse each pair and rotate the leader. Every large-packet
                // arm occupies each position the same number of times.
                let offset = if round % 2 == 0 { step } else { count - 1 - step };
                let arm = (round / 2 + offset) % count;
                let (worker, n) = &mut arms[arm];
                scheduled(worker, &doc, &reference, packet, Some(n));
            }
        }
        for (worker, n) in &mut arms {
            let run = worker.diagnostics.session().unwrap();
            run.stop();
            let row = &run.stats.lanes[0];
            assert_eq!(n.groups > 0, n.grouped);
            assert_eq!(row.point_worker.n, (MOVES * TRIALS) as u64);
            assert_eq!(row.point_dispatch.n, row.point_worker.n);
            assert_eq!(row.point_start.n, row.point_worker.n);
            assert_eq!(row.point_adoption.n, row.point_worker.n);
            assert_eq!(row.point_progress_dropped, 0);
            assert_eq!(row.batch_seal_compute.n, TRIALS as u64);
            assert_eq!(row.changes, TRIALS as u64);
            n.callback_us.sort_unstable();
            let p99 = n.callback_us.get((99 * n.events).div_ceil(100).saturating_sub(1));
            println!("wake_ab replenish={} packet={packet} coalesced={} groups={} events={} refills={} callback_p99_us={p99:?} host_clock=true simulated_android_loop=true gpu=false exact_pixels=true {}",
                n.replenish, n.grouped, n.groups, n.events, n.forwarded, serde_json::to_string(row).unwrap());
        }
    }
}

#[test]
#[ignore = "release paired same-clock comparison of resident history bursts"]
fn real_worker_cadence_16bit_ab() {
    let doc = Document::new(640, 384, Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    for hz in [60, 90, 120, 144, 165, 240] {
        for packet in [6, 8, 12] {
            let mut arms = [false, true].map(|grouped| {
                let mut notify = Notifications::new(true);
                notify.grouped = grouped;
                let mut worker = Paint::with_wake(notify.wake.clone());
                at_refresh(&mut worker, &doc, &reference, packet, Some(&mut notify), hz);
                worker.diagnostics.begin();
                (worker, notify)
            });
            for round in 0..TRIALS {
                for arm in [round % 2, 1 - round % 2] {
                    let (worker, notify) = &mut arms[arm];
                    at_refresh(worker, &doc, &reference, packet, Some(notify), hz);
                }
            }
            for (worker, notify) in &mut arms {
                let run = worker.diagnostics.session().unwrap();
                run.stop();
                let row = &run.stats.lanes[0];
                assert_eq!(row.point_worker.n, (MOVES * TRIALS) as u64);
                assert_eq!(row.point_adoption.n, row.point_worker.n);
                assert_eq!(row.point_progress_dropped, 0);
                assert_eq!(row.changes, TRIALS as u64);
                assert_eq!(row.batch_seal_compute.n, row.changes);
                println!("latency_ab hz={hz} packet={packet} group={} host_clock=true simulated_frame=true gpu=false exact=true {}",
                    notify.grouped, serde_json::to_string(row).unwrap());
            }
        }
    }
}

// Compare a full synchronous hardware callback with the same points
// sent through the ordinary opportunistic dispatch path. The second
// variant permits the normal prefix policy at packet completion.
#[test]
#[ignore="release 16-bit input above the normal history window"]
fn long_packet_cadence_ab() { replay_long(false, false); }

#[test]
#[ignore="paired delivery with only verified final packets grouped"]
fn released_packet_cadence_ab() { replay_long(true, false); }

#[test]
#[ignore="exact terminal size, one real seal and every pixel checked"]
fn fixed_lift_cadence_ab() { replay_long(true, true); }

fn replay_long(terminal:bool, fixed:bool) {
    let doc = Document::new(640,384,Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    for hz in [60,90,120,144,240] {
        for packet in [13,16,24,32,48] {
            let mut arms=[false,true].map(|extended| {
                let mut notify = Notifications::new(true);
                notify.grouped = true;
                notify.extended = extended && !terminal;
                notify.terminal = extended && terminal;
                notify.fixed_lift = fixed;
                let mut worker = Paint::with_wake(notify.wake.clone());
                at_refresh(&mut worker,&doc,&reference,packet,Some(&mut notify),hz);
                notify.groups=0;
                notify.lifts=0;
                worker.diagnostics.begin();
                (worker,notify)
            });
            for round in 0..TRIALS {
                for arm in [round%2,1-round%2] {
                    let (worker,n) = &mut arms[arm];
                    at_refresh(worker,&doc,&reference,packet,Some(n),hz);
                }
            }
            for (worker,n) in &mut arms {
                let run=worker.diagnostics.session().unwrap();
                run.stop();
                let row=&run.stats.lanes[0];
                assert_eq!(row.point_worker.n,(MOVES*TRIALS) as u64);
                assert_eq!(row.point_adoption.n,row.point_worker.n);
                assert_eq!(row.point_progress_dropped,0);
                assert_eq!(row.changes,TRIALS as u64);
                assert_eq!(row.batch_seal_compute.n,row.changes);
                if fixed { assert_eq!(n.lifts, if n.terminal { TRIALS } else { 0 }); }
                println!("latency_ab hz={hz} packet={packet} group={} callbacks={} lifts={} fixed={fixed} host_clock=true simulated_frame=true gpu=false exact=true {}",
                    n.extended||n.terminal,n.groups,n.lifts,serde_json::to_string(row).unwrap());
            }
        }
    }
}

#[test]
fn already_delivered_terminal_history_keeps_all_points_and_seals_once() {
    let (tx,inbox) = sync_channel(2);
    let (_out,rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(WorkerLane { tx,rx,redirect:None }));
    let mut editor=Editor::new(Document::new(640,384,Depth::Sixteen).unwrap());
    assert!(paint.start(&mut editor,stroke(),point(0)));
    assert_eq!(inbox.try_recv().unwrap().points,[point(0)]);
    assert!(!paint.begin_lift_history(49));
    assert!(paint.begin_lift_history(48));
    for i in 1..48 { paint.point(&mut editor,point(i)); }
    assert!(inbox.try_recv().is_err());
    paint.release_at(&mut editor,point(48),Instant::now());
    let batch=inbox.try_recv().unwrap();
    assert_eq!(batch.offset,1);
    assert_eq!(batch.points,(1..48).map(point).collect::<Vec<_>>());
    assert_eq!(batch.up,Some(point(48)));
    assert!(batch.end && inbox.try_recv().is_err());
}

#[test]
#[ignore = "real compact worker vs ordinary storage on a simulated display clock"]
fn compact_worker_delivery_ab() {
    let doc = Document::new(640, 384, Depth::Sixteen).unwrap();
    let reference = expected(&doc);
    for single in [true, false] {
        for hz in [60, 90, 120, 144, 240] {
            // Timely moves, an ordinary hardware burst, or a held suffix.
            for packet in [1, 8, 32] {
                let mut arms = [false, true].map(|compact| {
                    let mut n = Notifications::new(true);
                    n.grouped = true;
                    n.terminal = packet == 32;
                    n.fixed_lift = n.terminal;
                    let mut worker = Paint::with_wake(n.wake.clone());
                    worker.set_workload(false, single, compact);
                    at_refresh(&mut worker, &doc, &reference, packet, Some(&mut n), hz);
                    worker.diagnostics.begin();
                    (worker, n)
                });
                for round in 0..TRIALS {
                    for arm in [round % 2, 1 - round % 2] {
                        let (worker, n) = &mut arms[arm];
                        at_refresh(worker, &doc, &reference, packet, Some(n), hz);
                    }
                }
                for (worker, _) in &mut arms {
                    let run = worker.diagnostics.session().unwrap();
                    run.stop();
                    let row = &run.stats.lanes[0];
                    assert_eq!(row.point_worker.n, (MOVES * TRIALS) as u64);
                    assert_eq!(row.point_adoption.n, row.point_worker.n);
                    assert_eq!(row.point_progress_dropped, 0);
                    assert_eq!(row.changes, TRIALS as u64);
                    assert_eq!(row.batch_seal_compute.n, row.changes);
                    println!("latency_ab hz={hz} packet={packet} single={single} compact={} host_clock=true simulated_frame=true gpu=false exact=true {}",
                        worker.compact, serde_json::to_string(row).unwrap());
                }
            }
        }
    }
}
