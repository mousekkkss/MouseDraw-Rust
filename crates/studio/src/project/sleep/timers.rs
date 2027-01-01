//! Only project timers are measured. Pointer packets, spray, view gestures
//! and completion notifications have independent wake paths.
use super::*;
use mousedraw_canvas::{Depth, InkPoint, StrokeSpec, Tool};
use mousedraw_workset::{Context, Load};

fn desk(path: &Path, android: bool) -> (Desk, Scheduler) {
    let mut d = Desk::new(path.to_owned(), android, None);
    let pool = Scheduler::new(1, 16, 128 << 20).unwrap();
    d.resources.pool = Ok(pool.clone());
    d.projects.recovering_scanned = true;
    d.projects.delay_ms = 650;
    d.editor = Editor::new(Document::new(96, 64, Depth::Sixteen).unwrap());
    (d, pool)
}

fn hold(d: &mut Desk) {
    assert!(d.editor.begin(StrokeSpec {
        brush: Default::default(),
        tool: Tool::Brush,
        color: [3001, 4041, 5111, 65535],
        seed: 7,
    }));
    d.editor.push(InkPoint::new(55.5, 32.5, 1., 1));
    assert_ne!(d.editor.doc().current_plane().pixel(55, 32), [0; 4]);
}

fn mark(e: &mut Editor) {
    e.edit("合成色块", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 96)[0] = [137, 9, 273, 65535];
        Ok(())
    }).unwrap();
}

// Drain a single FIFO save lane without advancing the simulated clock.
fn settle(d: &mut Desk, pool: &Scheduler) {
    for _ in 0..10 {
        d.tick_writes(pool);
        if !d.projects.io_pending() {
            assert!(d.projects.current.io.warning().is_none(), "{}", d.message);
            return;
        }
        pool.submit(Priority::Save, 1, |_| Ok(())).unwrap().join().unwrap();
    }
    panic!("writer did not settle: {}", d.message);
}

fn delay(d: &Desk) -> Duration {
    let ctx = egui::Context::default();
    let mut wait = Duration::ZERO;
    for _ in 0..5 {
        let out = ctx.run(egui::RawInput::default(), |ctx| d.project_wake(ctx));
        wait = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    }
    wait
}

fn saved(project: &Project) -> Document {
    mds::load(project.path.as_ref().unwrap(), &Context::standalone()).unwrap().0
}

#[test]
fn uncommitted_contact_has_no_save_timer_but_release_starts_the_normal_deadline() {
    for android in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut d, pool) = desk(root.path(), android);
        hold(&mut d);
        d.now = 12.;
        settle(&mut d, &pool);
        assert!(d.editor.unsaved() && !d.editor.committed_unsaved());
        assert!(!d.projects.current.io.log_path.exists());
        assert!(delay(&d) > Duration::from_secs(300));
        let pixel = d.editor.doc().current_plane().pixel(55, 32);
        assert!(d.editor.end());
        settle(&mut d, &pool);
        assert!(d.projects.current.io.log_path.exists());
        assert!((Duration::from_millis(500)..=Duration::from_millis(650)).contains(&delay(&d)));
        d.now = 12.64;
        d.tick_writes(&pool);
        assert!(d.projects.current.path.is_none() && !d.projects.current.io.writing());
        d.now = 12.651;
        settle(&mut d, &pool);
        assert_eq!(saved(&d.projects.current).current_plane().pixel(55, 32), pixel);
        assert!(!d.editor.unsaved());
    }
}

#[test]
fn a_prior_edit_keeps_its_hard_deadline_during_pressure_and_a_long_contact() {
    for action in ["cancel", "lift", "hold"] {
        let root = tempfile::tempdir().unwrap();
        let (mut d, pool) = desk(root.path(), true);
        d.memory = Some((32, 512, true));
        pool.adapt(Load { low_memory: true, ..Default::default() });
        mark(&mut d.editor);
        settle(&mut d, &pool);
        hold(&mut d);
        let pixel = d.editor.doc().current_plane().pixel(55, 32);
        d.now = 1.;
        settle(&mut d, &pool);
        assert!(delay(&d) > Duration::from_secs(1));
        d.now = 8.6;
        settle(&mut d, &pool);
        assert!((Duration::from_millis(300)..=Duration::from_millis(400)).contains(&delay(&d)));
        assert!(d.projects.current.path.is_none());
        if action == "cancel" {
            d.editor.cancel();
            // The release frame immediately sees the expired quiet period.
            d.tick_writes(&pool);
            assert!(d.projects.current.io.writing());
        } else {
            if action == "lift" {
                assert!(d.editor.end());
            }
            settle(&mut d, &pool);
            d.now = 8.99;
            d.tick_writes(&pool);
            assert!(!d.projects.current.io.writing());
            d.now = 9.;
            d.tick_writes(&pool);
            assert!(d.projects.current.io.writing());
        }
        settle(&mut d, &pool);
        let checked = saved(&d.projects.current);
        assert_eq!(checked.current_plane().pixel(0, 0), [137, 9, 273, 65535]);
        assert_eq!(checked.current_plane().pixel(55, 32), if action == "lift" { pixel } else { [0; 4] });
        if action == "hold" {
            assert!(d.editor.drawing() && d.editor.unsaved());
            assert_eq!(d.editor.doc().current_plane().pixel(55, 32), pixel);
            assert!(d.editor.end());
            settle(&mut d, &pool);
            d.now = 9.651;
            settle(&mut d, &pool);
            assert_eq!(saved(&d.projects.current).current_plane().pixel(55, 32), pixel);
        }
        assert!(!d.editor.unsaved());
    }
}

#[test]
fn an_inactive_writer_keeps_its_quiet_deadline_during_a_foreground_contact() {
    let root = tempfile::tempdir().unwrap();
    let (mut d, pool) = desk(root.path(), false);
    let file = Project::blank(&d.projects.root, &d.projects.store);
    let mut e = Editor::new(Document::new(96, 64, Depth::Sixteen).unwrap());
    mark(&mut e);
    d.projects.tabs.push(Tab::background(file, e, 0.));
    hold(&mut d);
    settle(&mut d, &pool);
    assert!((Duration::from_millis(500)..=Duration::from_millis(650)).contains(&delay(&d)));
    d.now = 0.651;
    settle(&mut d, &pool);
    assert_eq!(saved(&d.projects.tabs[0].file).current_plane().pixel(0, 0)[0], 137);
    assert!(d.editor.drawing() && d.projects.current.path.is_none());
    d.editor.cancel();
}

#[test]
fn a_paired_canvas_stays_quiet_after_pressure_and_unpairing_rearms_sleep() {
    let root = tempfile::tempdir().unwrap();
    let (mut d, pool) = desk(root.path(), true);
    let file = Project::blank(&d.projects.root, &d.projects.store);
    let id = file.key;
    let e = Editor::new(Document::new(96, 64, Depth::Sixteen).unwrap());
    d.projects.tabs.push(Tab::background(file, e, 0.));
    assert!(d.tabs_command(17));
    assert_eq!(d.projects.tabs_ui.visible_key(), Some(id));
    for (now, low) in [(1., true), (120., false)] {
        d.now = now;
        d.event(crate::Event::MemoryBudget {
            available_mib: if low { 32 } else { 1500 },
            total_mib: 3072,
            low,
        });
        d.poll_resources();
        d.tick_hibernation(&pool);
        assert_eq!(d.low_memory(), low);
        assert!(d.projects.tabs[0].resident() && !d.projects.tabs[0].busy());
        assert!(delay(&d) > Duration::from_secs(300));
    }
    assert!(d.tabs_command(19));
    assert!(d.projects.tabs_ui.visible_key().is_none());
    assert!(delay(&d) <= Duration::from_secs(30));
    d.tick_hibernation(&pool);
    assert!(d.projects.tabs[0].busy());
    pool.submit(Priority::Idle, 1, |_| Ok(())).unwrap().join().unwrap();
    d.tick_hibernation(&pool);
    assert!(!d.projects.tabs[0].resident());
}
