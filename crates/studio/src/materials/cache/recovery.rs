use super::{tests::decoded, *};

#[test]
fn visible_thumbnails_survive_thermal_idle_suspension_and_return_after_graphics_reset() {
    let ctx = Context::default();
    let mut desk = Desk::new(PathBuf::new(), true, None);
    let pool = Scheduler::new(1, 8, 128 * MIB).unwrap();
    pool.adapt(mousedraw_workset::Load { thermal: 5, ..Default::default() });
    desk.resources.pool = Ok(pool.clone());
    let cards = Library::samples(&Book::default());
    desk.materials.cards = cards.clone();
    desk.materials.reindex();
    for frame in [1, 3] {
        desk.materials.cache.begin_frame(false, true, 4096, frame, false);
        for card in &cards[..4] {
            assert!(desk.materials.cache.show(&ctx, card, 300).is_none());
        }
        desk.schedule_material_previews(&ctx);
        assert_eq!(desk.materials.cache.waiting.len(), 2);
        // A single-worker FIFO barrier; an Idle job would still be pending.
        pool.submit(Priority::Background, 1, |_| Ok(())).unwrap().join().unwrap();
        desk.materials.cache.begin_frame(false, true, 4096, frame + 1, false);
        assert!(desk.materials.cache.show(&ctx, &cards[0], 300).is_some());
        assert_eq!(desk.materials.cache.uploads.remaining, 1);
        // Scrolling away should discard the other completed thumbnail.
        desk.schedule_material_previews(&ctx);
        assert!(desk.materials.cache.waiting.is_empty());
        assert_eq!(desk.materials.cache.ready.len(), 1);
        desk.materials.reset_graphics();
        assert!(desk.materials.cache.ready.is_empty());
    }
}

#[test]
fn a_new_large_local_reference_starts_with_the_prefix_and_upgrades_after_pressure() {
    let ctx = Context::default();
    let pool = Scheduler::new(1, 4, 4096).unwrap();
    let mut cache = Cache::default();
    let mut card = Library::samples(&Book::default()).remove(0);
    card.origin = Origin::Local;
    card.meta.width = 4096;
    cache.begin_frame(false, true, 4096, 1, false);
    let thumb = cache.key(&card, 300);
    let full = cache.key(&card, 960);
    assert!(cache.show(&ctx, &card, 960).is_none());
    assert_eq!(cache.requests, [thumb.clone()]);
    cache.waiting.insert(thumb, decoded(&pool, 14));
    cache.begin_frame(false, true, 4096, 2, false);
    assert!(cache.show(&ctx, &card, 960).unwrap().thumbnail);
    assert_eq!(cache.requests, [full.clone()]);
    cache.failed.insert(full.clone(), Failure::Budget(120 * MIB));
    cache.begin_frame(false, true, 4096, 3, false);
    cache.restore_budget(&ctx, 80 * MIB);
    assert!(cache.show(&ctx, &card, 960).unwrap().thumbnail);
    assert!(cache.requests.is_empty());
    cache.restore_budget(&ctx, 130 * MIB);
    assert!(cache.show(&ctx, &card, 960).unwrap().thumbnail);
    assert_eq!(cache.requests, [full.clone()]);
    cache.waiting.insert(full, decoded(&pool, 211));
    cache.begin_frame(false, true, 4096, 4, false);
    let image = cache.show(&ctx, &card, 960).unwrap();
    assert!(!image.thumbnail);
    assert_eq!(image.color(pos2(0., 0.)), Some([211, 24, 42]));
}

#[test]
fn a_failed_visible_preview_retries_once_and_a_reimport_clears_old_results() {
    let ctx = Context::default();
    let pool = Scheduler::new(1, 4, 4096).unwrap();
    let mut cache = Cache::default();
    let card = Library::samples(&Book::default()).remove(0);
    let key = cache.key(&card, 300);
    let error = || {
        let task = pool.submit(Priority::Interactive, 64, |_| {
            Err::<Decoded, _>("损坏的合成预览".to_string())
        }).unwrap();
        pool.submit(Priority::Interactive, 1, |_| Ok(())).unwrap().join().unwrap();
        task
    };
    for (frame, seconds, failed, requests) in [
        (1, 1., true, 0), (2, 1.1, false, 0), (3, 1.4, false, 1),
        (4, 1.5, true, 0), (5, 9., false, 0),
    ] {
        if failed {
            cache.waiting.insert(key.clone(), error());
        }
        let _ = ctx.run(egui::RawInput { time: Some(seconds), ..Default::default() }, |ctx| {
            cache.begin_frame(false, true, 4096, frame, false);
            assert!(cache.show(ctx, &card, 300).is_none());
            assert_eq!(cache.requests.len(), requests);
        });
    }
    assert_eq!(cache.failure(&card, 300), Some("损坏的合成预览"));
    let large = cache.key(&card, 960);
    cache.waiting.insert(large, decoded(&pool, 48));
    cache.invalidate(card.id());
    assert!(cache.waiting.is_empty());
    assert!(cache.failure(&card, 300).is_none());
    assert!(cache.show(&ctx, &card, 300).is_none());
    assert_eq!(cache.requests, [key]);
}

#[test]
fn thumbnail_density_change_keeps_the_previous_picture_until_the_new_one_arrives() {
    let ctx = Context::default();
    let pool = Scheduler::new(1, 4, 4096).unwrap();
    let card = Library::samples(&Book::default()).remove(0);
    let mut cache = Cache::default();
    cache.begin_frame(true, true, 4096, 1, false);
    cache.visible_grid(100);
    let small = cache.key(&card, 300);
    assert!(small.1 < 300);
    cache.waiting.insert(small, decoded(&pool, 26));
    assert!(cache.show(&ctx, &card, 300).is_some());
    cache.begin_frame(false, true, 4096, 2, false);
    let fallback = cache.show(&ctx, &card, 300).unwrap();
    assert_eq!(fallback.color(pos2(0., 0.)), Some([26, 24, 42]));
    assert_eq!(cache.requests, [cache.key(&card, 300)]);
    cache.invalidate(card.id());
    assert!(cache.ready.is_empty() && cache.requests.is_empty());
    assert_eq!(cache.used, 0);
}

#[test]
fn a_full_upload_quota_schedules_one_retry_without_waiting_on_the_worker_flag() {
    let ctx = Context::default();
    let pool = Scheduler::new(1, 4, 4096).unwrap();
    // Hold the job deterministically. An unfinished flag cannot distinguish
    // a pending job from one whose wake is already being serviced.
    pool.set_drawing(true);
    let mut ticket = pool.submit(Priority::Background, 1, |_| {
        Err::<Decoded, _>("unused".to_owned())
    }).unwrap();
    let mut uploads = Uploads::default();
    let mut run = |frame: u64, used: u8| {
        uploads.begin(frame, true, false);
        uploads.remaining -= used;
        let out = ctx.run(egui::RawInput::default(), |ctx| {
            assert!(uploads.take(ctx, &mut ticket, true).is_none());
        });
        out.viewport_output.get(&egui::ViewportId::ROOT).unwrap().repaint_delay
    };
    // First drain egui's own initial repaint(s).
    for frame in 0..4 {
        run(frame, 0);
    }
    assert!(!run(4, 0).is_zero());
    assert!(run(5, 1).is_zero());
    for frame in 6..10 {
        run(frame, 0);
    }
    assert!(!run(10, 0).is_zero());
}

#[test]
fn a_cancelled_loupe_crop_recovers_once_without_uploading_a_previous_window() {
    let ctx = Context::default();
    let mut desk = Desk::new(PathBuf::new(), true, None);
    let pool = Scheduler::new(1, 4, 128 * MIB).unwrap();
    desk.resources.pool = Ok(pool.clone());
    let card = Library::samples(&Book::default()).remove(0);
    desk.materials.cards = vec![card.clone()];
    desk.materials.reindex();
    let window = [2, 3, 8, 9];
    pool.set_drawing(true);
    let cancelled = pool.submit(Priority::Background, 64, |_| {
        Err::<Decoded, _>("unused".to_owned())
    }).unwrap();
    pool.set_memory_limit(1);
    pool.set_memory_limit(128 * MIB);
    assert!(cancelled.is_finished());
    let cache = &mut desk.materials.cache;
    cache.begin_frame(false, true, 4096, 1, false);
    assert!(cache.detail(&ctx, &card, window).is_none());
    cache.detail.ticket = Some(cancelled);
    assert!(cache.detail(&ctx, &card, window).is_none());
    let Some(Failure::RetryAt(at)) = cache.detail.failed.as_ref() else {
        panic!("cancelled crop must have a retry deadline");
    };
    let retry = *at;
    desk.request_material_region(&ctx, 128 * MIB, 4096);
    assert!(desk.materials.cache.detail.ticket.is_none());
    let _ = ctx.run(egui::RawInput { time: Some(retry + 1.), ..Default::default() }, |ctx| {
        desk.request_material_region(ctx, 128 * MIB, 4096);
    });
    assert!(desk.materials.cache.detail.ticket.is_some());
    pool.set_drawing(false);
    pool.submit(Priority::Background, 1, |_| Ok(())).unwrap().join().unwrap();
    let cache = &mut desk.materials.cache;
    cache.begin_frame(false, true, 4096, 2, false);
    let recovered = cache.detail(&ctx, &card, window).unwrap();
    assert_eq!(recovered.pixels.size, [6, 6]);
    assert!(cache.detail.failed.is_none());
    cache.invalidate(card.id());
    assert!(!cache.detail_ready(&card));
    assert!(cache.pick(&card, pos2(0.01, 0.01)).is_none());
}
