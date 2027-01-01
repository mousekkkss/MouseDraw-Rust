//! Native completion delivery without a swap chain or a simulated stylus.
use super::*;
use std::sync::{Arc, mpsc};

mod budgeted;

#[test]
fn first_contact_observes_heat_and_recovers_after_idle_before_the_next_frame() {
    use crate::{App, Event, Phase, Pointer, Source};

    // Use the real input route and inspect what the worker receives at
    // init, before another poll can change the desk's advertised policy.
    let first = |hot_frame: bool, changes: &[u8], idle_ms: u64, scarce: bool, late_budget: Option<(u32, bool)>| {
        let mut app = App::new(Default::default(), true, None);
        let (tx, work) = sync_channel(2);
        let (_reply, rx) = sync_channel(2);
        app.desk.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        app.resize(1024, 720, 1.);
        app.event(Event::MemoryBudget {
            available_mib: if scarce { 160 } else { 1900 }, total_mib: 4096, low: false,
        });
        if hot_frame { app.event(Event::ThermalLevel(3)); }
        for n in 1..=3 {
            let _ = app.desk.run(Duration::from_millis(16 * n));
        }
        if hot_frame {
            app.event(Event::ThermalLevel(0));
            let _ = app.desk.run(Duration::from_millis(64));
        }
        assert_eq!(app.desk.paint.parallel, !hot_frame && !scarce);
        let frame = app.desk.frame_count;
        for &level in changes {
            app.event(Event::ThermalLevel(level));
        }
        if let Some((available_mib, low)) = late_budget {
            app.event(Event::MemoryBudget { available_mib, total_mib: 4096, low });
        }
        // Advance only the app's monotonic clock. Keep the last submitted
        // frame time fixed, exactly as on an idle or blocked swap chain.
        app.start = Instant::now() - Duration::from_millis(64 + idle_ms);
        let center = app.desk.view.rect.center() * app.desk.ppp;
        let pen = Pointer {
            id: 31, source: Source::Pen, phase: Phase::Down,
            x: center.x - 46., y: center.y, time_us: 100_000,
            pressure: 0.96, tilt_x: 0.17, tilt_y: -0.25, azimuth: 0.5, buttons: 1,
        };
        app.pointer_at(pen, Instant::now());
        let down = work.try_recv().expect("first pen batch must not wait for a frame");
        assert!(down.init.is_some() && down.points.len() == 1 && !down.retry);
        if !hot_frame && changes.is_empty() {
            app.event(Event::ThermalLevel(3));
            app.pointer_at(Pointer {
                source: Source::Finger, id: 32, time_us: 104_167, ..pen
            }, Instant::now());
            assert_eq!(app.desk.input.contact, Some((Source::Pen, pen.id)));
            assert_eq!(app.desk.paint.parallel, down.parallel);
            assert!(work.try_recv().is_err());
        }
        assert_eq!(app.desk.frame_count, frame);
        down.parallel
    };
    let parallel = [
        first(false, &[], 0, false, None),
        first(false, &[3], 0, false, None),
        first(false, &[3, 0], 0, false, None),
        first(true, &[], 400, false, None),
        first(true, &[], 3000, false, None),
        first(true, &[], 3000, true, None),
    ];
    assert_eq!(parallel, [true, false, false, false, true, false],
        "normal, severe, severe then cool without a frame, cooling, recovered, critical memory");
    // The latest budget must win even if no resource poll has seen it yet.
    assert!(!first(true, &[], 3000, false, Some((0, false))));
    assert!(!first(true, &[], 3000, false, Some((1900, true))));
}

#[test]
fn compact_contacts_match_the_reference_through_undo_redo_and_a_change_of_worker_count() {
    use mousedraw_canvas::tiles::BYTES;
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut d = crate::desk::Desk::new(Default::default(), true, None);
        d.event(crate::Event::MemoryBudget { available_mib: 940, total_mib: 2048, low: false });
        d.paint = Paint::paired_worker(3);
        let mut doc = Document::new(518, 259, depth).unwrap();
        doc.active_mut().pixels.row_mut(7, 45, 518)[0] = [257, 514, 771, 0];
        d.editor = Editor::new(doc.clone());
        let mut reference = Editor::new(doc);
        let compare = |a: &Editor, b: &Editor| {
            let actual = a.doc().current_plane();
            let expected = b.doc().current_plane();
            assert_eq!(actual.len(), expected.len());
            for (key, page) in actual.iter() {
                assert!(expected.tile(key).is_some_and(|p| page.read_pixels() == p.read_pixels()));
            }
        };
        for (i, size) in [12., 254., 18.].into_iter().enumerate() {
            d.event(crate::Event::ThermalLevel(if i == 2 { 3 } else { 0 }));
            d.now += 3.;
            d.poll_resources();
            assert!(d.paint.compact);
            assert_eq!(d.paint.parallel, i != 2);
            let spec = StrokeSpec {
                brush: Brush {
                    size, hardness: 0.71, opacity: 0.65, spacing: 0.15, stabilization: 0.,
                    ..Brush::studio_default(Tool::Brush)
                },
                seed: 98 + i as u64,
                color: [311, 60703, 404, 65535],
                tool: Tool::Brush,
            };
            let at = |t: u64| InkPoint::new(
                7. + t as f32 * 25., [44., 151., 229.][i], 0.75, t * 4167,
            );
            assert!(reference.begin(spec.clone()));
            assert!(d.paint.start(&mut d.editor, spec, at(0)));
            reference.push(at(0));
            for t in 1..20 {
                reference.push(at(t));
                d.paint.point(&mut d.editor, at(t));
            }
            assert!(reference.end_at(at(20)));
            d.paint.release_at(&mut d.editor, at(20), Instant::now());
            d.paint.finish_all(&mut d.editor, &mut d.timing);
            compare(&d.editor, &reference);
            if i == 0 {
                assert!(d.editor.doc().current_plane().iter().all(|(_, p)| p.buffer_bytes() < BYTES / 3));
            }
        }
        assert!(d.paint.worker_available());
        for _ in 0..3 {
            assert!(d.editor.undo() && reference.undo());
            compare(&d.editor, &reference);
        }
        for _ in 0..3 {
            assert!(d.editor.redo() && reference.redo());
            compare(&d.editor, &reference);
        }
    }
}

#[test]
fn adaptive_limits_leave_history_and_user_budgets_intact_and_recover_on_idle() {
    let mut d = crate::desk::Desk::new(Default::default(), true, None);
    d.editor
        .edit("色点", |doc| {
            doc.active_mut().pixels.row_mut(16, 31, 1920)[0] = [99, 88, 77, 65535];
            Ok(())
        })
        .unwrap();
    let limits = d.resources.limits.clone();
    let usage = d.editor.history_bytes();
    d.now = 1.;
    d.event(crate::Event::RefreshHz(144.));
    d.event(crate::Event::MemoryBudget {
        available_mib: 320,
        total_mib: 6144,
        low: false,
    });
    d.poll_resources();
    assert!(!d.low_memory() && d.limit_previews() && d.resources.trim_gpu);
    assert_eq!(d.resources.active_budget(false), 48 << 20);
    d.resources.trim_gpu = false;
    d.now += 0.01;
    d.poll_resources();
    assert!(!d.resources.trim_gpu);
    assert!(d.paint.parallel && !d.paint.urgent);
    d.event(crate::Event::MemoryBudget {
        available_mib: 1800,
        total_mib: 6144,
        low: false,
    });
    d.resources.frame_ms = 9.;
    for _ in 0..2 {
        d.now += 0.01;
        d.poll_resources();
    }
    assert!(d.paint.urgent && d.paint.parallel && !d.limit_previews());
    d.event(crate::Event::PowerSaver(true));
    d.poll_resources();
    assert!(d.resources.adaptive.busy() && !d.paint.urgent && d.paint.parallel);
    assert!(!d.limit_previews() && !d.resources.trim_gpu);
    d.event(crate::Event::PowerSaver(false));
    d.poll_resources();
    assert!(d.paint.urgent);
    d.event(crate::Event::ThermalLevel(3));
    d.poll_resources();
    assert!(!d.paint.parallel && !d.paint.urgent);
    d.event(crate::Event::ThermalLevel(0));
    d.now += 5.;
    d.poll_resources();
    assert!(d.paint.parallel && !d.paint.urgent);
    assert_eq!(
        d.resources.active_budget(false),
        u64::from(limits.vram) << 20
    );
    assert_eq!(d.resources.limits, limits);
    assert_eq!(d.editor.history_bytes(), usage);
    assert_eq!(
        d.editor.doc().active_layer().pixels.pixel(16, 31),
        [99, 88, 77, 65535]
    );
    assert!(d.editor.undo());
}

#[test]
fn heating_and_cooling_during_a_split_contact_preserve_every_tile_and_undo() {
    let mut d = crate::desk::Desk::new(Default::default(), true, None);
    d.paint = Paint::paired_worker(3);
    d.editor = Editor::new(Document::new(315, 186, Depth::Sixteen).unwrap());
    let mut reference = Editor::new(d.editor.doc().clone());
    let spec = StrokeSpec {
        brush: Brush {
            size: 256.,
            hardness: 0.53,
            opacity: 0.71,
            spacing: 0.14,
            stabilization: 0.,
            ..Brush::studio_default(Tool::Brush)
        },
        seed: 7501,
        color: [531, 49037, 782, 65535],
        tool: Tool::Brush,
    };
    assert!(spec.brush.supports_tile_workers(spec.color));
    for (stroke, parallel) in [true, false, true].into_iter().enumerate() {
        let mut spec = spec.clone();
        if stroke == 2 {
            // A fully opaque fine contact can still use both workers.
            spec.brush.opacity = 1.;
            spec.brush = spec.brush.for_precision(true);
            assert!(spec.brush.supports_tile_workers(spec.color));
        }
        let p = |i: u64| {
            InkPoint::new(
                15. + i as f32 * 23.,
                28. + 45. * stroke as f32 + 3. * i as f32,
                0.56 + i as f32 * 0.03,
                i * 4167,
            )
        };
        assert_eq!(d.paint.parallel, parallel);
        assert!(reference.begin(spec.clone()));
        assert!(d.paint.start(&mut d.editor, spec.clone(), p(0)));
        reference.push(p(0));
        // The down has already been submitted on the old policy.
        d.event(crate::Event::ThermalLevel(if stroke == 0 { 3 } else { 0 }));
        d.now += 3.;
        d.poll_resources();
        assert_eq!(d.paint.parallel, stroke != 0);
        for i in 1..12 {
            reference.push(p(i));
            d.paint.point(&mut d.editor, p(i));
        }
        assert!(reference.end_at(p(12)));
        d.paint.release_at(&mut d.editor, p(12), Instant::now());
        d.paint.finish_all(&mut d.editor, &mut d.timing);
        assert!(d.paint.worker_available());
        for y in 0..186 {
            for x in [0, 128, 256] {
                assert_eq!(
                    d.editor.doc().current_plane().row(x, y, 315),
                    reference.doc().current_plane().row(x, y, 315)
                );
            }
        }
    }
    for _ in 0..3 {
        assert!(d.editor.undo());
    }
    assert!(d.editor.doc().current_plane().is_empty());
}

fn hatches(depth: Depth) -> (crate::App, mpsc::Receiver<()>, Editor) {
    let mut app = crate::App::new(Default::default(), false, None);
    let (tx, rx) = mpsc::channel();
    app.set_waker(Arc::new(move || {
        let _ = tx.send(());
    }));
    rx.try_recv().unwrap(); // initial notification from bind
    let d = &mut app.desk;
    d.wake.begin();
    d.editor = Editor::new(Document::new(192, 96, depth).unwrap());
    let mut direct = Editor::new(d.editor.doc().clone());
    let brush = StrokeSpec {
        brush: Brush {
            size: 15.,
            opacity: 0.82,
            ..Brush::studio_default(Tool::Brush)
        },
        seed: 95,
        color: [900, 19141, 43858, 65535],
        tool: Tool::Brush,
    };
    for i in 0..8 {
        let at = |t: u64| {
            InkPoint::new(
                (12 + 19 * i + 8 * t) as f32,
                (17 + t * 14) as f32,
                0.9 - t as f32 * 0.18,
                i * 20000 + t * 4167,
            )
        };
        assert!(direct.begin(brush.clone()));
        assert!(d.paint.start(&mut d.editor, brush.clone(), at(0)));
        direct.push(at(0));
        for t in 1..4 {
            direct.push(at(t));
            d.paint.point(&mut d.editor, at(t));
        }
        assert!(direct.end_at(at(4)));
        d.paint.release_at(&mut d.editor, at(4), Instant::now());
    }
    (app, rx, direct)
}

fn verify(app: &crate::App, direct: &Editor) {
    let d = &app.desk;
    assert_eq!((d.paint.committed, d.paint.backlog()), (8, 0));
    assert_eq!(d.editor.history_cursor(), 8);
    for y in 0..96 {
        for x in [0, 128] {
            assert_eq!(
                d.editor.doc().current_plane().row(x, y, 192),
                direct.doc().current_plane().row(x, y, 192)
            );
        }
    }
}

#[test]
fn completions_keep_queued_contacts_moving_without_a_frame_or_more_input() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let (mut app, ready, direct) = hatches(depth);
        let mut rearmed = 0;
        while app.desk.paint.queued_contact() {
            ready
                .recv_timeout(Duration::from_secs(8))
                .expect("lost worker notification");
            app.worker_ready(|| rearmed += 1);
        }
        assert!(rearmed >= 7);
        assert_eq!(app.desk.paint.committed, 7);
        app.worker_ready(|| panic!("last contact should stay coalesced"));
        let d = &mut app.desk;
        d.paint.finish_all(&mut d.editor, &mut d.timing);
        verify(&app, &direct);
    }
}

#[test]
#[ignore = "eight coalesced hatches, synthetic 60 Hz frame clock, real worker"]
fn synthetic_short_contact_queue() {
    let period = Duration::from_secs_f64(1. / 60.);
    for refill in [false, true] {
        let mut counts = Vec::new();
        for _ in 0..11 {
            let (mut app, ready, direct) = hatches(Depth::Sixteen);
            let mut frames = 0;
            let mut due = Instant::now() + period;
            while app.desk.paint.busy() {
                let now = Instant::now();
                if now < due && ready.recv_timeout(due - now).is_ok() {
                    if refill {
                        app.worker_ready(|| {});
                    }
                    continue;
                }
                let d = &mut app.desk;
                d.paint.before_acquire(&mut d.editor, &mut d.timing);
                d.wake.begin();
                d.paint.poll(&mut d.editor, &mut d.timing);
                frames += 1;
                assert!(frames < 300);
                due += period;
            }
            verify(&app, &direct);
            counts.push(frames);
        }
        counts.sort_unstable();
        println!(
            "measurement short_queue refill={refill} contacts=8 frames_p50={} frames_max={}",
            counts[5], counts[10]
        );
    }
}
