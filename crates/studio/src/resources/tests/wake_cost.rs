//! Replay a delayed scratch device with a real pool, a real archive,
//! and the application completion latch. Only the panel tick is modelled.
use super::*;
use mousedraw_canvas::{Depth, Tiles};
use std::{collections::BTreeSet, sync::{Arc, mpsc}, thread};

fn wait_for_io(d: &mut Desk, signals: &mpsc::Receiver<()>, hz: u32,
               finished: mpsc::Receiver<Instant>) -> [u64; 4] {
    let start = Instant::now();
    let ctx = egui::Context::default();
    let refresh = Duration::from_nanos(1_000_000_000 / u64::from(hz));
    let mut timers = 0;
    let mut wakes = 0;
    loop {
        d.wake.begin();
        d.now = start.elapsed().as_secs_f64();
        d.poll_resources();
        if !d.resources.cold.busy() { break; }
        assert!(start.elapsed() < Duration::from_secs(6), "missing scratch completion");
        let output = ctx.run(egui::RawInput {
            predicted_dt: refresh.as_secs_f32(),
            ..Default::default()
        }, |ctx| d.resource_wake(ctx));
        let next = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        let delay = next.max(refresh).min(Duration::from_secs(1));
        match signals.recv_timeout(delay) {
            Ok(()) => wakes += 1,
            Err(mpsc::RecvTimeoutError::Timeout) => timers += 1,
            Err(_) => panic!("test channel disconnected"),
        }
    }
    let completed = finished.recv_timeout(Duration::from_secs(1)).unwrap();
    [timers, wakes, completed.elapsed().as_micros() as u64, start.elapsed().as_micros() as u64]
}

#[test]
#[ignore = "clocked wait on a delayed synthetic local history archive"]
fn history_wake_cost() {
    for hz in [60, 90, 120, 144, 240] {
        for enabled in [false, true] {
            for rep in 0..if enabled { 4 } else { 3 } {
                let dir = tempfile::tempdir().unwrap();
                let mut d = Desk::new(dir.path().to_owned(), true, None);
                d.event(crate::Event::MemoryBudget {
                    available_mib: 335, total_mib: 512, low: false,
                });
                d.poll_resources();
                let pool = d.resources.queue().unwrap();
                let (send, receive) = mpsc::channel();
                if enabled {
                    let enqueue = send.clone();
                    d.wake.bind(Arc::new(move || { let _ = enqueue.send(()); }));
                    receive.recv_timeout(Duration::from_secs(1)).unwrap();
                    if rep == 3 {
                        // Simulate a window that no longer relays the native callback.
                        d.wake.bind(Arc::new(|| {}));
                    }
                }
                let mut doc = Document::new(4096,4096,Depth::Sixteen).unwrap();
                let original = [9123,4132,34975,0];
                let edit = [34234,1023,9,51111];
                doc.active_mut().pixels.row_mut(5,3,4096)[0] = original;
                d.editor = Editor::new(doc);
                let mut pixels = Tiles::default();
                pixels.row_mut(5,3,4096)[0] = edit;
                d.editor.edit_plane("Test",pixels,BTreeSet::from([[0,0]])).unwrap();
                let (id, saved) = d.editor.cold_candidate(0).unwrap();
                let root = d.resources.limits.root(&d.data).unwrap();
                let disk = Spool::new(root.clone(),64 << 20).unwrap();
                let cap = d.resources.limits.bytes();
                let (publish, done) = mpsc::channel();
                let task = pool.submit(Priority::Save, 2*MIB, move |ctx| {
                    thread::sleep(Duration::from_millis(390));
                    let record = disk.freeze_history(&saved,None,cap-MIB,ctx)?;
                    publish.send(Instant::now()).unwrap();
                    Ok((disk,record))
                }).unwrap();
                d.resources.cold.saving = Some(Spill { id,root,task,expedited:true,early:false,before_read:None });
                let write = wait_for_io(&mut d,&receive,hz,done);
                assert!(d.resources.warning.is_empty());
                assert_eq!(d.editor.waiting_for(false),Some(id));
                let archive = d.resources.cold.older[&id].history_read(d.editor.doc());
                let (publish, done) = mpsc::channel();
                let task = pool.submit(Priority::Interactive, archive.restore_bytes()+MIB, move |ctx| {
                    thread::sleep(Duration::from_millis(265));
                    let restored = archive.thaw_with_limit(ctx,cap)?;
                    publish.send(Instant::now()).unwrap();
                    Ok(restored)
                }).unwrap();
                d.resources.cold.reading = Some(Retrieve {
                    origin:d.editor.revision(), redo:false, id, task,
                });
                let read = wait_for_io(&mut d,&receive,hz,done);
                assert_eq!(d.editor.doc().current_plane().pixel(5,3), original);
                assert!(d.editor.redo());
                assert_eq!(d.editor.doc().current_plane().pixel(5,3), edit);
                assert!(!d.resources.cold.busy());
                if rep == 3 {
                    assert_eq!(write[1] + read[1], 0);
                    assert!(write[0] > 0 && read[0] > 0);
                    println!("lost_history_wake {hz} {write:?} {read:?}");
                } else {
                    println!("idle_history {hz} {enabled} {rep} {write:?} {read:?}");
                }
                drop(send);
            }
        }
    }
}
