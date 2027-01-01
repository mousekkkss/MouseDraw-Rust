use super::*;
pub(super) mod prune;
mod repeat;
mod trim;
mod wake_cost;
mod free_space;
use std::time::Instant;

#[test]
fn small_devices_keep_advisory_limits_separate_from_pressure_and_user_choices() {
    for android in [true, false] {
        let mut d = Desk::new(Default::default(), android, None);
        let pool = Scheduler::new(6, 8, d.resources.limits.bytes()).unwrap();
        d.resources.pool = Ok(pool.clone());
        let user = d.resources.limits.clone();
        let memory = |total_mib, available_mib, low| crate::Event::MemoryBudget {
            available_mib,
            total_mib,
            low,
        };
        d.event(memory(0, 0, false));
        assert!(!d.limit_previews());
        for (total, atlas, parallel, lanes, history) in [
            (4096, 64, 384, 2, 72),
            (3584, 64, 384, 2, 72),
            (3072, 48, 256, 2, 56),
            (2048, 32, 160, 1, 36),
            (1024, 24, 96, 1, 20),
            (512, 16, 48, 1, 12),
        ] {
            d.event(memory(total, total * 3 / 4, false));
            d.poll_resources();
            assert!(d.limit_previews() && !d.low_memory() && !d.resources.adaptive.limited());
            assert_eq!(d.resources.active_budget(false), atlas << 20);
            assert_eq!(d.resources.hot_history(128 * MIB, false), history * MIB);
            let s = pool.stats();
            assert_eq!(s.memory_limit, user.bytes());
            assert_eq!((s.parallel_limit, s.background_limit), (parallel * MIB, lanes));
            assert_eq!(d.resources.limits, user);
            d.resources.trim_gpu = false;
            d.event(memory(total, total * 3 / 4, false));
            d.event(memory(0, 0, false));
            assert!(!d.resources.trim_gpu);
            assert_eq!(d.resources.active_budget(false), atlas << 20);
        }
        d.event(memory(4096, 120, true));
        d.poll_resources();
        assert!(d.low_memory());
        assert_eq!(d.resources.active_budget(d.low_memory()), 24 << 20);
        d.now += 16.;
        d.event(memory(4096, 1800, false));
        d.poll_resources();
        assert_eq!(d.resources.active_budget(d.low_memory()), 64 << 20);
        d.event(memory(4097, 1800, false));
        d.poll_resources();
        assert!(!d.limit_previews());
        assert_eq!(d.resources.limits, user);
        assert_eq!(pool.stats().parallel_limit, user.bytes());
        assert_eq!(pool.stats().background_limit, 5);
        d.event(memory(4096, 1800, false));
        let mut smaller = user;
        smaller.ram = 128;
        smaller.vram = 16;
        smaller.scratch = 0;
        d.resources.configure(smaller.clone());
        assert_eq!(pool.stats().parallel_limit, 128 * MIB);
        assert_eq!(d.resources.active_budget(false), 16 << 20);
        d.event(memory(1024, 600, false));
        assert_eq!(d.resources.hot_history(96 * MIB, false), 64 * MIB);
        assert_eq!(d.resources.hot_history(16 * MIB, false), 16 * MIB);
        assert_eq!(d.resources.limits, smaller);
    }
}
fn drain(d: &mut Desk) {
    let start = Instant::now();
    while d.resources.cold.busy() {
        d.poll_resources();
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "history task stalled"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn newest_large_step_can_park_during_the_next_contact_and_cancel_restores_both() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 192, low: false });
    d.editor = Editor::new(Document::new(128 * EDGE, EDGE, Depth::Sixteen).unwrap());
    let keys: BTreeSet<_> = (0..128).map(|x| [x, 0]).collect();
    let color = [13051, 4493, 0, 711];
    let tile = Tile::from_pixels(vec![color; PIXELS]).unwrap();
    let page = Arc::new(tile.compact_rows().unwrap());
    let mut plane = Tiles::default();
    for &key in &keys { plane.set(key, Some(page.clone())); }
    d.editor.edit_plane("row", plane, keys).unwrap();
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 0);
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 14, color: [113, 12, 4, 65535],
    }));
    d.poll_resources();
    drain(&mut d);
    assert!(d.editor.drawing());
    assert_eq!(d.editor.parked().count(), 1);
    assert_eq!(d.editor.history_bytes(), 0);
    d.editor.cancel();
    assert_eq!(d.editor.doc().current_plane().pixel(17, 5), color);
    d.step_history(false);
    drain(&mut d);
    assert!(d.editor.doc().current_plane().is_empty());
    d.step_history(true);
    drain(&mut d);
    assert_eq!(d.editor.doc().current_plane().pixel(17, 5), color);
    assert!(d.resources.warning.is_empty());
}

#[test]
fn urgent_spill_can_enter_a_queue_full_of_paused_previews() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tool};
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), true, None);
    let mut doc = Document::new(512, 256, Depth::Sixteen).unwrap();
    let color = [1345, 2416, 4321, 0];
    doc.active_mut().pixels.row_mut(2, 4, 512)[0] = color;
    d.editor = Editor::new(doc);
    d.editor.add_layer().unwrap();
    let id = d.editor.cold_candidate(0).unwrap().0;
    let pool = d.resources.queue().unwrap();
    pool.set_drawing(true);
    let mut held = Vec::new();
    loop {
        match pool.submit(Priority::Idle, 1, |_| Ok(())) {
            Ok(ticket) => held.push(ticket),
            Err(error) => { assert!(Scheduler::queue_full(&error)); break; }
        }
        assert!(held.len() <= 128);
    }
    assert!(!held.is_empty());
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 23, color: [1, 2, 3, 65535],
    }));
    d.resources.begin_spill(&d.editor, &d.data, 0).unwrap();
    assert!(d.resources.cold.saving.as_ref().unwrap().expedited);
    // The other reserved admission remains available to real input.
    let pen = pool.submit(Priority::Interactive, 1, |_| Ok(17)).unwrap();
    drain(&mut d);
    assert_eq!(pen.join().unwrap(), 17);
    assert!(held.iter().all(|ticket| !ticket.is_finished()));
    assert!(d.resources.cold.archive(id).is_some());
    drop(held);
    d.editor.cancel();
    pool.set_drawing(false);
    d.step_history(false);
    drain(&mut d);
    assert_eq!(d.editor.doc().current_plane().pixel(2, 4), color);
}

#[test]
fn queued_spill_makes_progress_while_the_next_stroke_is_live() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), true, None);
    d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 256, low: false });
    let mut doc = Document::new(32 * EDGE, EDGE, Depth::Sixteen).unwrap();
    let description: Arc<str> = "{}".into();
    doc.active_mut().metadata.insert("description".into(), description.clone());
    d.editor = Editor::new(doc);
    let keys: BTreeSet<_> = (0..32).map(|x| [x, 0]).collect();
    for i in 1..=9 {
        let tile = Tile::from_pixels(vec![[i, 16387, 1, 45678]; PIXELS]).unwrap();
        let page = Arc::new(tile.compact_rows().unwrap());
        let mut plane = Tiles::default();
        for &key in &keys { plane.set(key, Some(page.clone())); }
        d.editor.edit_plane("row", plane, keys.clone()).unwrap();
    }
    let pool = d.resources.queue().unwrap();
    pool.set_drawing(true);
    // Idle work cannot start yet. Enqueueing must not duplicate the directory.
    let references = Arc::strong_count(&description);
    d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
    assert_eq!(Arc::strong_count(&description), references);
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 42, color: [12, 9, 5, 65535],
    }));
    d.poll_resources();
    drain(&mut d);
    assert!(d.editor.drawing());
    assert_eq!(d.editor.parked().count(), 3);
    assert_eq!(d.editor.history_bytes(), 24 * MIB);
    d.editor.cancel();
    d.poll_resources();
    drain(&mut d);
    assert!(d.resources.warning.is_empty());
    for expected in (0..9).rev() {
        d.step_history(false);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0)[0], expected);
    }
    for expected in 1..=9 {
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0)[0], expected);
    }
}

#[test]
fn small_memory_spills_after_contact_then_restores_the_entire_chain() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 384, low: false });
    d.editor = Editor::new(Document::new(24 * EDGE, EDGE, Depth::Sixteen).unwrap());
    let keys: BTreeSet<_> = (0..24).map(|x| [x, 0]).collect();
    for i in 1..=7 {
        let tile = Tile::from_pixels(vec![[i, 61376, 158, 0]; PIXELS]).unwrap();
        let page = Arc::new(tile.compact_rows().unwrap());
        let mut pixels = Tiles::default();
        for &key in &keys { pixels.set(key, Some(page.clone())); }
        d.editor.edit_plane("行", pixels, keys.clone()).unwrap();
    }
    assert_eq!(d.editor.history_bytes(), 21 * MIB);
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 33, color: [113, 12, 4, 65535],
    }));
    d.poll_resources();
    assert!(!d.resources.cold.busy());
    d.editor.cancel();
    d.poll_resources();
    assert!(d.resources.cold.busy());
    drain(&mut d);
    assert!(!d.low_memory() && d.resources.warning.is_empty());
    assert_eq!(d.resources.cold.older.len(), 3);
    assert_eq!(d.editor.history_bytes(), 12 * MIB);
    assert_eq!(d.editor.history_len(), 8);
    // Disabling new writes must not invalidate an existing cold entry.
    let mut limits = d.resources.limits.clone();
    limits.scratch = 0;
    d.resources.configure(limits);
    for i in (0..7).rev() {
        d.step_history(false);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(3, 5)[0], i);
    }
    for i in 1..=7 {
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(3, 5), [i, 61376, 158, 0]);
    }
}

#[test]
fn continuous_history_pruning_does_not_fill_the_job_queue() {
    use mousedraw_canvas::{
        Depth, Tile, Tiles,
        tiles::{EDGE, PIXELS},
    };
    use mousedraw_workset::Context;
    use std::{collections::BTreeSet, sync::Arc};

    let temp = tempfile::tempdir().unwrap();
    let spool = Spool::new(temp.path(), 32 << 20).unwrap();
    let mut editor = Editor::new(Document::new(EDGE, EDGE, Depth::Sixteen).unwrap());
    let mut cold = ColdHistory::default();
    let pool = Scheduler::new(1, 8, 64 * MIB).unwrap();
    let ctx = Context::standalone();
    editor.set_history_limit(64 * MIB, 96);
    for value in 1..=96 {
        let page = Tile::from_pixels(vec![[value, 46, 712, u16::MAX]; PIXELS]).unwrap();
        let mut pixels = Tiles::default();
        pixels.set([0, 0], Some(Arc::new(page.compact_rows().unwrap())));
        editor
            .edit_plane("线", pixels, BTreeSet::from([[0, 0]]))
            .unwrap();
        let (id, doc) = editor.cold_candidate(0).unwrap();
        cold.accept(&mut editor, id, spool.freeze(&doc, &ctx).unwrap());
    }
    assert_eq!(cold.older.len(), 96);
    let initial = spool.used_bytes();
    prune::reset();
    for _ in 0..128 {
        cold.prune(&editor, &pool);
    }
    assert_eq!(prune::work(), (0, 0, 0));
    assert!(cold.releasing.is_none());

    // Hold the only worker to reproduce a burst of evictions without
    // depending on the machine's speed or the duration of a stroke.
    let (release, hold) = mpsc::channel();
    let (ready, started) = mpsc::channel();
    let blocker = pool
        .submit(Priority::Interactive, 1, move |_| {
            ready.send(()).unwrap();
            hold.recv_timeout(Duration::from_secs(15))
                .map_err(|e| e.to_string())
        })
        .unwrap();
    started.recv_timeout(Duration::from_secs(15)).unwrap();
    for steps in (1..96).rev() {
        editor.set_history_limit(64 * MIB, steps);
        cold.prune(&editor, &pool);
    }
    // One batch of exactly one archive per trim, irrespective of queue age.
    assert_eq!(prune::work(), (95, 95 * 96 / 2, 95));
    let pending = pool.stats();
    release.send(()).unwrap();
    blocker.join().unwrap();
    assert_eq!(pending.rejected, 0);
    assert_eq!(pending.queued, 1);

    // A FIFO barrier on the same worker includes receiver destruction.
    let flush = || {
        pool.submit(Priority::Background, 1, |_| Ok(()))
            .unwrap()
            .join()
            .unwrap()
    };
    flush();
    assert_eq!(cold.older.len(), 1);
    assert!((1..initial).contains(&spool.used_bytes()));
    let id = editor.parked().next().unwrap();
    let last = cold.older[&id].thaw(&ctx).unwrap();
    assert_eq!(last.current_plane().pixel(3, 5), [95, 46, 712, u16::MAX]);

    // Releasing another entry after the first receiver closed needs a new job.
    let fresh = Editor::new(Document::new(EDGE, EDGE, Depth::Sixteen).unwrap());
    cold.prune(&fresh, &pool);
    flush();
    assert!(cold.older.is_empty());
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(pool.stats().rejected, 0);
}

#[test]
fn automatic_spill_never_parks_an_entry_that_cannot_fit_a_later_restore() {
    use mousedraw_canvas::{Depth, Selection, tiles::BYTES};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    let mut doc = Document::new(192, 130, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(3, 5, 192)[0] = [513, 15, 21, 0];
    let mut selection = Selection::new(doc.dimensions(), 0);
    selection.row_mut(11, 12)[0] = 37;
    let charge = BYTES + selection.bytes() + MIB;
    doc.selection = Some(selection);
    assert!(ColdHistory::check_restore(&doc, charge).is_ok());
    assert!(ColdHistory::check_restore(&doc, charge - 1).is_err());
    d.editor = Editor::new(doc);
    for _ in 0..5 { d.editor.add_layer().unwrap(); }
    // Hold a previous request while its restore budget is changed.
    let pool = d.resources.queue().unwrap();
    pool.set_drawing(true);
    d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
    assert!(d.resources.cold.busy());
    let mut smaller = d.resources.limits.clone();
    smaller.ram = 128;
    d.resources.configure(smaller.clone());
    assert!(!d.resources.cold.busy());
    d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
    smaller.scratch = 0;
    d.resources.configure(smaller);
    assert!(!d.resources.cold.busy());
    assert!(d.editor.parked().next().is_none());
    for _ in 0..5 { assert!(d.editor.undo()); }
    assert_eq!(d.editor.doc().current_plane().pixel(3, 5), [513, 15, 21, 0]);
}

#[test]
fn old_steps_survive_while_the_document_stays_editable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), false, None);
    d.editor
        .edit("色点", |doc| {
            doc.active_mut().pixels.row_mut(16, 31, 1920)[0] = [99, 88, 77, 65535];
            Ok(())
        })
        .unwrap();
    for _ in 0..6 {
        d.editor.add_layer().unwrap();
    }
    for _ in 0..2 {
        d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
        drain(&mut d);
    }
    assert_eq!(d.resources.cold.older.len(), 2);
    for _ in 0..5 {
        d.undo();
    }
    d.undo();
    assert!(d.resources.cold.busy());
    d.undo();
    drain(&mut d);
    assert_eq!(d.editor.revision(), 0);
    assert_eq!(d.editor.doc().stored_tiles(), 0);
    d.redo();
    assert_eq!(
        d.editor.doc().active_layer().pixels.pixel(16, 31),
        [99, 88, 77, 65535]
    );
    assert!(!d.resources.cold.busy());
}
#[test]
fn disk_budget_failure_keeps_the_original_state() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), true, None);
    for _ in 0..5 {
        d.editor.add_layer().unwrap();
    }
    d.resources.limits.path = "relative".into();
    assert!(d.resources.begin_spill(&d.editor, &d.data, 4).is_err());
    assert!(d.editor.parked().next().is_none());
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(), 5);
}
#[test]
fn interrupted_thaw_cannot_overwrite_newer_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), false, None);
    for _ in 0..5 {
        d.editor.add_layer().unwrap();
    }
    d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
    drain(&mut d);
    for _ in 0..5 {
        d.undo();
    }
    assert!(d.resources.cold.reading.is_some());
    d.editor.add_layer().unwrap();
    let wanted = d.editor.revision();
    drain(&mut d);
    assert_eq!(d.editor.revision(), wanted);
    assert!(!d.editor.can_redo());
}
#[test]
fn android_does_not_share_or_honor_external_scratch_paths() {
    let mut b = Budget::default_for(true);
    b.path = "/custom".into();
    b.ram = 0;
    b.steps = 50000;
    let b = b.validated(true);
    assert_eq!((b.ram, b.steps), (128, 2048));
    assert!(b.path.is_empty());
}

#[test]
fn a_transient_trim_keeps_the_complete_ram_only_history_chain() {
    use mousedraw_canvas::{Depth, Tile, Tiles, EDGE, PIXELS};
    use std::{collections::BTreeSet, sync::Arc};
    for android in [true, false] {
        let mut d = Desk::new(Default::default(), android, None);
        let mut limits = d.resources.limits.clone();
        limits.ram = 128;
        limits.scratch = 0;
        d.resources.configure(limits);
        d.editor = Editor::new(Document::new(32 * EDGE, EDGE, Depth::Sixteen).unwrap());
        d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 384, low: false });
        d.poll_resources();
        let keys: BTreeSet<_> = (0..32).map(|x| [x, 0]).collect();
        for i in 1..=11 {
            let tile = Tile::from_pixels(vec![[i, 231, 940, 0]; PIXELS]).unwrap();
            let mut pixels = Tiles::default();
            let page = Arc::new(tile.compact_rows().unwrap());
            for &key in &keys { pixels.set(key, Some(page.clone())); }
            d.editor.edit_plane("generated", pixels, keys.clone()).unwrap();
        }
        for _ in 0..3 { assert!(d.editor.undo()); }
        assert_eq!(d.editor.history_bytes(), 44 * MIB);
        for (available_mib, low) in [(90, true), (380, false)] {
            d.now += 20.;
            d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib, low });
            d.poll_resources();
            assert_eq!(d.editor.history_bytes(), 44 * MIB);
            assert_eq!(d.editor.history_len(), 12);
            assert!(!d.resources.cold.busy());
        }
        for i in (0..8).rev() {
            assert!(d.editor.undo());
            assert_eq!(d.editor.doc().current_plane().pixel(31 * EDGE, 2)[0], i);
        }
        for i in 1..=11 {
            assert!(d.editor.redo());
            assert_eq!(d.editor.doc().current_plane().pixel(7, 3), [i, 231, 940, 0]);
        }
    }
}

#[test]
fn early_history_receipts_survive_immediate_undo_pause_and_budget_changes() {
    use mousedraw_canvas::Depth;
    let temp = tempfile::tempdir().unwrap();
    for mode in 0..5 {
        let mut d = Desk::new(temp.path().join(format!("sub-{mode}")), true, None);
        let mut doc = Document::new(1920, 256, Depth::Sixteen).unwrap();
        let color = [128, 21001, 63879, 0];
        doc.active_mut().pixels.row_mut(16, 31, 1920)[0] = color;
        d.editor = Editor::new(doc);
        d.editor.add_layer().unwrap();
        let id = d.editor.cold_candidate(0).unwrap().0;
        d.resources.begin_spill(&d.editor, &d.data, 0).unwrap();
        let mut notice = d.resources.cold.notice().unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        if mode == 3 {
            // Exchange the proposed revision before permitting adoption.
            assert!(d.editor.undo());
        }
        if mode == 4 {
            // The detached job can still finish, but not release this page.
            d.resources.cold.pause();
        }
        while notice.poll(&mut d.editor) {
            assert!(Instant::now() < deadline, "verified archive did not arrive");
            std::thread::sleep(Duration::from_millis(1));
        }
        if mode >= 3 {
            drain(&mut d);
            assert!(d.editor.parked().next().is_none());
            assert!(d.resources.cold.archive(id).is_none());
            if mode == 4 { assert!(d.editor.undo()); }
        } else {
            assert_eq!(d.editor.waiting_for(false), Some(id));
            assert!(d.resources.cold.archive(id).is_some());
            assert!(!d.resources.cold.older.contains_key(&id));
            if mode == 1 { d.resources.cold.pause(); }
            if mode == 2 {
                let mut limits = d.resources.limits.clone();
                limits.scratch = 0;
                d.resources.configure(limits);
            }
            assert!(d.resources.cold.archive(id).is_some());
            d.step_history(false);
            drain(&mut d);
        }
        assert_eq!(d.editor.doc().layers.len(), 1);
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(16, 31), color);
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().layers.len(), 2);
    }
}

#[test]
fn large_next_step_does_not_need_os_pressure_to_protect_the_history_budget() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    d.event(crate::Event::MemoryBudget { total_mib: 4096, available_mib: 2800, low: false });
    d.poll_resources();
    d.editor = Editor::new(Document::new(64 * EDGE, 16 * EDGE, Depth::Sixteen).unwrap());
    let keys: BTreeSet<_> = (0..1024).map(|i| [i % 64, i / 64]).collect();
    let tile = Tile::from_pixels(vec![[9, 2, 31, 111]; PIXELS]).unwrap();
    let page = Arc::new(tile.compact_rows().unwrap());
    let mut plane = Tiles::default();
    for &key in &keys { plane.set(key, Some(page.clone())); }
    d.editor.edit_plane("previous", plane, keys).unwrap();
    assert_eq!(d.editor.history_bytes(), d.resources.limits.bytes()/4);
    assert!(d.editor.begin(StrokeSpec {
        brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
        seed: 7, color: [113, 11, 34, 65535],
    }));
    d.poll_resources();
    assert!(d.resources.cold.busy());
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 1);
    d.editor.cancel();
    d.step_history(false);
    drain(&mut d);
    assert!(d.editor.doc().current_plane().is_empty());
    d.step_history(true);
    drain(&mut d);
    assert_eq!(d.editor.doc().current_plane().len(), 1024);
}

#[test]
fn trim_can_spill_a_single_large_idle_edit_and_redo_without_losing_either() {
    use mousedraw_canvas::{Depth, Tile, Tiles, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    let budget = |low| crate::Event::MemoryBudget { total_mib: 512, available_mib: 192, low };
    d.event(budget(false));
    d.editor = Editor::new(Document::new(16 * EDGE, 10 * EDGE, Depth::Sixteen).unwrap());
    let keys: BTreeSet<_> = (0..160).map(|i| [i % 16, i / 16]).collect();
    let color = [385, 11, 65001, 72];
    let tile = Tile::from_pixels(vec![color; PIXELS]).unwrap();
    let page = Arc::new(tile.compact_rows().unwrap());
    let mut plane = Tiles::default();
    for &key in &keys { plane.set(key, Some(page.clone())); }
    d.editor.edit_plane("blocks", plane, keys).unwrap();
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 0);
    d.event(budget(true));
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 0);
    d.event(budget(false));
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 1);
    d.step_history(false);
    drain(&mut d);
    assert!(d.editor.doc().current_plane().is_empty());
    assert!(d.editor.waiting_for(true).is_some());
    d.step_history(true);
    drain(&mut d);
    assert_eq!(d.editor.doc().current_plane().len(), 160);
    assert_eq!(d.editor.doc().current_plane().pixel(21, 9), color);
    assert!(d.editor.waiting_for(false).is_some());
    assert!(d.resources.warning.is_empty());
}

#[test]
fn repeated_cold_reads_can_outlast_the_trim_clock() {
    use mousedraw_canvas::{Depth, Tile, Tiles, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    let budget = |available_mib| crate::Event::MemoryBudget {
        total_mib: 512, available_mib, low: false,
    };
    d.event(budget(224));
    d.editor = Editor::new(Document::new(16 * EDGE, 10 * EDGE, Depth::Sixteen).unwrap());
    for i in 1..=3 {
        let keys: BTreeSet<_> = (0..160).map(|p| [p % 16, p / 16]).collect();
        let tile = Tile::from_pixels(vec![[i, 23, 65000, 991]; PIXELS]).unwrap();
        let page = Arc::new(tile.compact_rows().unwrap());
        let mut pixels = Tiles::default();
        for &key in &keys { pixels.set(key, Some(page.clone())); }
        d.editor.edit_plane("paint", pixels, keys).unwrap();
    }
    d.event(crate::Event::MemoryPressure);
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 3);
    d.now += 20.;
    d.poll_resources();
    assert!(!d.low_memory() && d.resources.adaptive.limited());
    for (redo, word) in [(false, 2), (false, 1), (true, 2), (true, 3)] {
        d.step_history(redo);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(5, 2)[0], word);
        assert_eq!(d.editor.parked().count(), 3);
        assert_eq!(d.editor.history_bytes(), 0);
    }
    d.event(budget(400));
    d.poll_resources();
    d.step_history(false);
    drain(&mut d);
    assert_eq!(d.editor.doc().current_plane().pixel(5, 2)[0], 2);
    assert_eq!(d.editor.history_bytes(), 20 * MIB);
    assert!(d.resources.warning.is_empty());
}

#[test]
fn a_trim_during_a_new_contact_can_park_the_previous_large_step_with_headroom() {
    use mousedraw_canvas::{Brush, Depth, StrokeSpec, Tile, Tiles, Tool, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    for (total_mib, available_mib, trim, allow) in [
        (512, 352, true, true), (512, 352, false, false),
        (512, 400, true, false), (2048, 1536, true, false),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), true, None);
        d.event(crate::Event::MemoryBudget { total_mib, available_mib, low: false });
        d.editor = Editor::new(Document::new(32 * EDGE, 16 * EDGE, Depth::Sixteen).unwrap());
        let keys: BTreeSet<_> = (0..512).map(|p| [p % 32, p / 32]).collect();
        let color = [81, 191, 2077, 12554];
        let page = Arc::new(Tile::from_pixels(vec![color; PIXELS]).unwrap().compact_rows().unwrap());
        let mut plane = Tiles::default();
        for &key in &keys { plane.set(key, Some(page.clone())); }
        d.editor.edit_plane("previous", plane, keys).unwrap();
        assert!(d.editor.begin(StrokeSpec {
            brush: Brush::studio_default(Tool::Brush), tool: Tool::Brush,
            seed: 13, color: [29, 117, 413, 62155],
        }));
        if trim { d.event(crate::Event::MemoryPressure); }
        d.poll_resources();
        drain(&mut d);
        assert!(d.editor.drawing());
        assert_eq!(d.editor.parked().count(), usize::from(allow));
        d.editor.cancel();
        d.step_history(false);
        drain(&mut d);
        assert!(d.editor.doc().current_plane().is_empty());
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.doc().current_plane().pixel(12, 3), color);
        assert!(d.resources.warning.is_empty());
    }
}

#[test]
fn even_a_majority_free_on_small_devices_can_need_both_history_directions_on_disk() {
    use mousedraw_canvas::{Depth, Tile, Tiles, tiles::{EDGE, PIXELS}};
    use std::{collections::BTreeSet, sync::Arc};
    for (total_mib, free) in [(384, 192), (512, 256), (512, 384)] {
        let temp = tempfile::tempdir().unwrap();
        let mut d = Desk::new(temp.path().to_owned(), true, None);
        let budget = |available_mib, low| crate::Event::MemoryBudget { total_mib, available_mib, low };
        d.event(budget(free, false));
        d.editor = Editor::new(Document::new(32 * EDGE, 8 * EDGE, Depth::Sixteen).unwrap());
        for value in 1..=3 {
            let keys: BTreeSet<_> = (0..256).map(|p| [p % 32, p / 32]).collect();
            let tile = Tile::from_pixels(vec![[value, 9001, 23, 0]; PIXELS]).unwrap();
            let page = Arc::new(tile.compact_rows().unwrap());
            let mut pixels = Tiles::default();
            for &key in &keys { pixels.set(key, Some(page.clone())); }
            d.editor.edit_plane("layers", pixels, keys).unwrap();
            if value == 1 {
                d.poll_resources();
                drain(&mut d);
                assert_eq!(d.editor.parked().count(), 0);
                d.event(budget(free, true));
                d.poll_resources();
                drain(&mut d);
                assert_eq!(d.editor.parked().count(), 0);
                d.event(budget(free, false));
            }
            d.poll_resources();
            drain(&mut d);
            assert_eq!(d.editor.parked().count(), value as usize);
        }
        d.now += 20.;
        d.poll_resources();
        assert!(!d.low_memory());
        for (redo, v) in [(false, 2), (false, 1), (true, 2), (true, 3)] {
            d.step_history(redo);
            drain(&mut d);
            assert_eq!(d.editor.doc().current_plane().pixel(3, 5), [v, 9001, 23, 0]);
            assert_eq!(d.editor.parked().count(), 3);
            assert_eq!(d.editor.history_bytes(), 0);
        }
        assert!(d.resources.warning.is_empty());
    }
}

#[test]
fn idle_history_can_be_adopted_by_the_very_next_contact() {
    let temp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(temp.path().to_owned(), true, None);
    for _ in 0..5 { d.editor.add_layer().unwrap(); }
    let id = d.editor.cold_candidate(4).unwrap().0;
    d.resources.begin_spill(&d.editor, &d.data, 4).unwrap();
    let mut notice = d.resources.cold.notice().expect("one receipt for the original task");
    let until = Instant::now() + Duration::from_secs(8);
    while notice.poll(&mut d.editor) {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(d.resources.cold.archive(id).is_some());
    d.resources.cold.pause();
    assert!(d.resources.cold.archive(id).is_some());
    for _ in 0..5 {
        d.step_history(false);
        drain(&mut d);
    }
    assert_eq!(d.editor.doc().layers.len(), 1);
    for _ in 0..5 {
        d.step_history(true);
        drain(&mut d);
    }
    assert_eq!(d.editor.doc().layers.len(), 6);
}
