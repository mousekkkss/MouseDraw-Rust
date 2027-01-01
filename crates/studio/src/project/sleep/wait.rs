//! Use a real project switch and real completion notifications. Only
//! the display period and the extra device latency are synthetic.
use super::*;
use mousedraw_canvas::Depth;
use std::{sync::{Arc, mpsc}, thread, time::Instant};

fn wait(
    d: &mut Desk,
    pool: &Scheduler,
    hz: u32,
    signal: &mpsc::Receiver<()>,
    published: mpsc::Receiver<Instant>,
) -> [u64; 4] {
    let ctx = egui::Context::default();
    let frame = Duration::from_nanos(1_000_000_000 / u64::from(hz));
    let start = Instant::now();
    let mut ticks = 0;
    let mut events = 0;
    loop {
        d.wake.begin();
        d.now = start.elapsed().as_secs_f64();
        d.tick_hibernation(pool);
        if !d.projects.tabs.iter().any(Tab::busy) { break; }
        assert!(start.elapsed() < Duration::from_secs(5));
        let out = ctx.run(egui::RawInput {
            predicted_dt: frame.as_secs_f32(),
            ..Default::default()
        }, |ctx| d.project_wake(ctx));
        let delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        match signal.recv_timeout(delay.max(frame).min(Duration::from_secs(1))) {
            Ok(()) => events += 1,
            Err(mpsc::RecvTimeoutError::Timeout) => ticks += 1,
            Err(_) => panic!("closed test channel"),
        }
    }
    let end = published.recv_timeout(Duration::from_secs(1)).unwrap();
    [ticks, events, end.elapsed().as_micros() as u64, start.elapsed().as_micros() as u64]
}

#[test]
#[ignore = "clocked hibernation and activation of an inactive large document"]
fn dormant_tab_wake_cost() {
    for hz in [60, 90, 120, 144, 240] {
        for notify in [false, true] {
            for rep in 0..3 {
                let dir = tempfile::tempdir().unwrap();
                let mut d = Desk::new(dir.path().to_owned(), true, None);
                d.projects.recovering_scanned = true;
                d.event(crate::Event::MemoryBudget {
                    available_mib: 620, total_mib: 1024, low: false,
                });
                d.poll_resources();
                let pool = d.resources.queue().unwrap();
                let (send, receive) = mpsc::channel();
                if notify {
                    let tx = send.clone();
                    d.wake.bind(Arc::new(move || { let _ = tx.send(()); }));
                    receive.recv_timeout(Duration::from_secs(2)).unwrap();
                }
                let file = Project::blank(&d.projects.root, &d.projects.store);
                let key = file.key;
                let mut doc = Document::new(8192, 8192, Depth::Sixteen).unwrap();
                let pixel = [17, 29, 3002, 0];
                doc.active_mut().pixels.row_mut(8018, 22, 8192)[0] = pixel;
                let mut tab = Tab::background(file, Editor::new(doc.clone()), 0.);
                let revision = tab.body.editor_mut().unwrap().revision();
                tab.view.mirror = true;
                let root = d.resources.limits.root(&d.data).unwrap();
                let spool = Spool::new(&root, 64 << 20).unwrap();
                let cap = d.resources.limits.bytes();
                let (tx, rx) = mpsc::channel();
                let task = pool.submit(Priority::Background, 2 << 20, move |ctx| {
                    thread::sleep(Duration::from_millis(315));
                    let snap = spool.freeze_history(&doc, None, cap - (1 << 20), ctx)?;
                    tx.send(Instant::now()).unwrap();
                    Ok((spool, SavedVersions::Active(revision, snap)))
                }).unwrap();
                tab.pending = Some(Freeze { root, task, idle: false });
                d.projects.tabs.push(tab);
                let write = wait(&mut d, &pool, hz, &receive, rx);
                let tab = &mut d.projects.tabs[0];
                let Body::OnDisk(_, archive) = &tab.body else { panic!("still resident"); };
                let archive = archive.clone();
                let (tx, rx) = mpsc::channel();
                tab.reading = Some(pool.submit(Priority::Interactive,
                    archive.restore_bytes() + (1 << 20), move |ctx| {
                        thread::sleep(Duration::from_millis(170));
                        let doc = archive.thaw_with_limit(ctx, cap)?;
                        tx.send(Instant::now()).unwrap();
                        Ok(doc)
                    }).unwrap());
                d.projects.activate = Some(key);
                let read = wait(&mut d, &pool, hz, &receive, rx);
                assert_eq!(d.projects.current.key, key);
                assert!(d.projects.activate.is_none() && d.view.mirror);
                assert_eq!(d.editor.doc().current_plane().pixel(8018, 22), pixel);
                println!("idle_tab {hz} {notify} {rep} {write:?} {read:?}");
                drop(send);
            }
        }
    }
}

#[test]
fn inactive_tab_watchdog_never_delays_new_actions_or_dirty_documents() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = Desk::new(dir.path().to_owned(), true, None);
    let pool = d.resources.queue().unwrap();
    d.wake.bind(Arc::new(|| {}));
    let project = Project::blank(&d.projects.root, &d.projects.store);
    let doc = Document::new(96, 96, Depth::Sixteen).unwrap();
    let mut t = Tab::background(project, Editor::new(doc), 0.);
    let key = t.file.key;
    let (release, wait) = mpsc::channel();
    t.pending = Some(Freeze {
        root: dir.path().to_owned(),
        idle: true,
        task: pool.submit(Priority::Background, 1, move |_| {
            let _ = wait.recv_timeout(Duration::from_secs(10));
            Err("synthetic".into())
        }).unwrap(),
    });
    d.projects.tabs.push(t);
    let delay = |d: &Desk| {
        let ctx = egui::Context::default();
        (0..4).map(|_| {
            ctx.run(egui::RawInput::default(), |ctx| d.project_wake(ctx))
                .viewport_output[&egui::ViewportId::ROOT].repaint_delay
        }).last().unwrap()
    };
    assert!(delay(&d) >= Duration::from_millis(200));
    d.projects.activate = Some(key);
    assert!(delay(&d) <= Duration::from_millis(32));
    d.projects.activate = None;
    d.editor.mark_dirty();
    assert!(delay(&d) <= Duration::from_millis(32));
    release.send(()).unwrap();
}
