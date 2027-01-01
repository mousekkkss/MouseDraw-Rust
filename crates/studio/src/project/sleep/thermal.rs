use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Load;

#[test]
fn advisory_pressure_only_accelerates_enabled_hibernation_of_clean_inactive_tabs() {
    let root = tempfile::tempdir().unwrap();
    let mut d = Desk::new(root.path().to_owned(), true, None);
    let pool = d.resources.queue().unwrap();
    let project = Project::blank(&d.projects.root, &d.projects.store);
    let mut doc = Document::new(96, 48, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(3, 1, 96)[0] = [654, 3, 41, 0];
    d.projects.tabs.push(Tab::background(project, Editor::new(doc), 0.));
    d.now = 17.;
    let sample = |available_mib| crate::Event::MemoryBudget {
        available_mib, total_mib: 3072, low: false,
    };
    d.event(sample(1000));
    d.poll_resources();
    d.tick_hibernation(&pool);
    assert!(!d.projects.tabs[0].busy());
    d.event(sample(230));
    d.poll_resources();
    assert!(!d.low_memory() && d.resources.adaptive.limited());
    let original = d.projects.dormant_after;
    d.projects.dormant_after = 0;
    d.tick_hibernation(&pool);
    assert!(!d.projects.tabs[0].busy());
    d.projects.dormant_after = original;
    assert_eq!(d.idle_tab_delay(), 15);
    d.tick_hibernation(&pool);
    assert!(d.projects.tabs[0].busy());
    // A user disabling scratch while the task is in flight keeps the live tab.
    d.resources.limits.scratch = 0;
    d.tick_hibernation(&pool);
    assert!(!d.projects.tabs[0].busy() && d.projects.tabs[0].resident());
    d.event(sample(1000));
    d.poll_resources();
    assert_eq!(d.idle_tab_delay(), original);
}

#[test]
fn thermal_suspension_quiets_idle_tabs_but_keeps_force_pressure_and_cooldown() {
    for trigger in ["force", "pressure", "cooldown"] {
        let root = tempfile::tempdir().unwrap();
        let mut desk = Desk::new(root.path().to_owned(), true, None);
        let pool = Scheduler::new(1, 8, 128 << 20).unwrap();
        desk.resources.pool = Ok(pool.clone());
        desk.projects.recovering_scanned = true;
        let project = Project::blank(&desk.projects.root, &desk.projects.store);
        let mut doc = Document::new(80, 32, Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(0, 0, 80)[3] = [15227, 0, 0, 65535];
        desk.projects.tabs.push(Tab::background(project, Editor::new(doc), 0.));
        desk.now = desk.projects.dormant_after as f64 + 3.;
        // Hold the worker lane without making the editor itself busy.
        pool.set_drawing(true);
        desk.tick_hibernation(&pool);
        assert_eq!(pool.stats().queued_by_priority[Priority::Idle as usize], 1);

        desk.thermal = Some(5);
        pool.adapt(Load { thermal: 5, ..Default::default() });
        for _ in 0..4 {
            desk.tick_hibernation(&pool);
            assert_eq!(pool.stats().queued, 0);
            let tab = &desk.projects.tabs[0];
            assert!(tab.resident() && !tab.busy());
        }
        let ctx = egui::Context::default();
        let mut delay = Duration::ZERO;
        for _ in 0..5 {
            let out = ctx.run(egui::RawInput::default(), |ctx| desk.project_wake(ctx));
            delay = out.viewport_output.get(&egui::ViewportId::ROOT).unwrap().repaint_delay;
        }
        assert!(delay > Duration::from_secs(300), "timer remained active: {delay:?}");

        match trigger {
            "force" => desk.projects.tabs[0].force = true,
            "pressure" => desk.memory = Some((28, 512, true)),
            _ => {
                desk.thermal = Some(0);
                pool.adapt(Load::default());
            }
        }
        desk.tick_hibernation(&pool);
        let lane = if trigger == "cooldown" { Priority::Idle } else { Priority::Background };
        assert_eq!(pool.stats().queued_by_priority[lane as usize], 1);
        pool.set_drawing(false);
        pool.submit(lane, 1, |_| Ok(())).unwrap().join().unwrap();
        desk.tick_hibernation(&pool);
        let tab = &mut desk.projects.tabs[0];
        assert!(!tab.resident() && !tab.busy());
        // A short read can finish between enqueueing and the first poll.
        if !tab.hydrate(&pool, 128 << 20, &desk.projects.journal_cache).unwrap() {
            pool.submit(Priority::Interactive, 1, |_| Ok(())).unwrap().join().unwrap();
            assert!(tab.hydrate(&pool, 128 << 20, &desk.projects.journal_cache).unwrap());
        }
        let editor = tab.body.editor_mut().unwrap();
        assert_eq!(editor.doc().current_plane().pixel(3, 0)[0], 15227);
        assert!(!editor.unsaved());
    }
}
