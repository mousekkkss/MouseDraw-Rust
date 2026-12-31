use super::*;
use std::sync::{Arc, mpsc};

fn message(d: &mut Desk, text: &str) {
    for size in [[360., 720.], [1280., 720.]] {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        let ctx = d.context.clone();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| d.gallery_ui(ctx),
        );
        let visible = output.shapes.iter().any(|s| {
            if let egui::Shape::Text(t) = &s.shape {
                let area = egui::Rect::from_min_size(t.pos, t.galley.size());
                t.galley.text().contains(text)
                    && rect.contains_rect(area)
                    && s.clip_rect.contains_rect(area)
            } else {
                false
            }
        });
        assert!(visible, "missing {text:?} at {size:?}");
    }
}

#[test]
fn gallery_tracks_writes_until_committed_and_reports_failure() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.android = true;
    d.gallery.open = false;
    ink(&mut d, 52113);
    d.show_gallery();
    assert!(d.gallery.open);
    message(&mut d, "正在保存工程，请勿退出");
    settle(&mut d);
    assert_eq!(d.projects.gallery_progress(), None);
    let path = d.projects.current.path.clone().unwrap();
    assert_eq!(
        pixel(&mds::load(&path, &Context::standalone()).unwrap().0),
        52113
    );

    // Advance the same file externally. The stale save must fail and
    // the UI must make that visible even after all jobs have stopped.
    let ctx = Context::standalone();
    let (doc, stamp) = mds::load(&path, &ctx).unwrap();
    mds::save(&path, &doc, Some(&stamp), 9000, &ctx).unwrap();
    ink(&mut d, 12);
    d.show_gallery();
    settle(&mut d);
    assert!(d.editor.committed_unsaved());
    message(&mut d, "保存失败，请返回工作台查看");
    assert_eq!(pixel(&mds::load(&path, &ctx).unwrap().0), 52113);

    // A write in a different tab must not hide this failure.
    d.open_generated(
        Document::new(16, 16, Depth::Eight).unwrap(),
        "新工程".into(),
    );
    assert!(d.projects.current.io.writing());
    assert!(d.projects.tabs[0].file.io.failed.is_some());
    assert_eq!(
        d.projects.gallery_progress(),
        Some("保存失败，请返回工作台查看")
    );
}

fn repaint(d: &Desk) -> Duration {
    let ctx = egui::Context::default();
    let mut last = Duration::ZERO;
    for _ in 0..5 {
        let out = ctx.run(egui::RawInput::default(), |ctx| d.project_wake(ctx));
        last = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    }
    last
}

#[test]
fn sleeping_gallery_wakes_on_open_completion() {
    let dir = tempfile::tempdir().unwrap();
    let mut d = desk(&dir);
    d.event(Event::MemoryBudget {
        total_mib: 2048,
        available_mib: 900,
        low: false,
    });
    d.poll_resources();
    let (release, hold) = mpsc::channel();
    let pool = d.resources.queue().unwrap();
    d.projects.opening = Some(
        pool.submit(Priority::Interactive, 1, move |_| {
            hold.recv_timeout(Duration::from_secs(30))
                .map_err(|e| e.to_string())?;
            Err("测试结束".into())
        })
        .unwrap(),
    );
    assert!(repaint(&d) <= Duration::from_millis(32));
    let (signal, wake) = mpsc::channel();
    d.wake.bind(Arc::new(move || {
        let _ = signal.send(());
    }));
    wake.recv_timeout(Duration::from_secs(2)).unwrap();
    d.wake.begin();
    assert!(repaint(&d) >= Duration::from_millis(200));
    message(&mut d, "正在打开工程…");
    release.send(()).unwrap();
    wake.recv_timeout(Duration::from_secs(10)).unwrap();
    // Poll exactly as a woken native frame would. A worker publishes its
    // result before notifying the UI and only sets its finish flag later.
    d.wake.begin();
    d.tick_projects();
    assert!(d.projects.opening.is_none());
    assert_eq!(d.projects.gallery_progress(), None);
    assert_eq!(d.message, "测试结束");
}
