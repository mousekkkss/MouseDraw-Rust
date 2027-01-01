//! Resolve a queued lift between the frame poll and canvas preparation.
//! Use the real offer and channels, with no worker scheduling assumptions.
use super::*;
use super::super::lift::Offer;
use mousedraw_ink::Texture;

fn paper_tip(rgb: bool) -> StrokeSpec {
    StrokeSpec {
        tool: Tool::Brush, seed: 73, color: [1700, 32000, 20100, 65535],
        brush: Brush {
            size: 1024., spacing: 0.085, opacity: 0.76, flow: 0.52, stabilization: 0.,
            paper: Some(mousedraw_ink::Paper { depth: 0.71, stretch: 1.25 }),
            texture: Texture::new(2, 2, vec![12000, 45000, 29000, 38000]),
            texture_strength: 0.81,
            tip: if rgb {
                Texture::colored(2, 2, vec![
                    [4000, 5015, 8500, 35000], [7000, 224, 181, 23000],
                    [892, 2005, 1842, 6500], [301, 3210, 6877, 47500],
                ])
            } else { Texture::new(2, 2, vec![35000, 23000, 6500, 47500]) },
            ..Brush::studio_default(Tool::Brush)
        },
    }
}

#[test]
fn a_late_paper_offer_stays_short_without_the_required_writer_and_material() {
    let mut ui = Editor::new(Document::new(128, 16, Depth::Sixteen).unwrap());
    let mut paint = Paint::with_lane(None);
    let point = InkPoint::new(19., 3., 0.6, 1000);
    assert!(paint.start(&mut ui, paper_tip(false), point));
    let t = &mut paint.trails[0];
    t.initial_compact_serial = true;
    t.in_flight = 1;
    t.sent = 15;
    t.points.resize(25, point);
    let eligible = |t: &Trail| Offer::queued(t, true, false, true).is_some();
    assert!(eligible(t));
    assert!(Offer::queued(t, true, false, false).is_none());
    assert!(Offer::queued(t, false, false, true).is_none());
    assert!(Offer::queued(t, true, true, true).is_none());
    let original = t.spec.brush.clone();
    for case in 0..5 {
        t.spec.brush = original.clone();
        match case {
            0 => t.spec.brush.size = 2048., // larger monochrome is outside this change
            1 => t.spec.brush.paper = None,
            2 => t.spec.brush.follow_direction = true,
            3 => t.spec.brush.sample_lower = true,
            _ => t.spec.brush.paint_mode = mousedraw_ink::PaintMode::Color(mousedraw_ink::blend::Blend::Multiply),
        }
        assert!(!eligible(t), "case {case}");
        t.points.truncate(19);
        assert!(eligible(t), "ordinary four-move offer {case}");
        t.points.resize(25, point);
    }
    t.spec.brush = original;
    t.retry = true;
    assert!(!eligible(t));
    t.retry = false;
    t.gaps.push(18);
    assert!(!eligible(t));
}

#[test]
fn constrained_mono_lift_only_joins_the_unstarted_15_to_25_packet() {
    // The 17-move suffix is the observed 15..25 packet plus 25..32.
    // A stationary prefix must still get its first moving frame, even
    // when the producer already published the longer terminal offer.
    for (started, moved, rgb, suffix) in [
        (true, true, false, 17), (false, true, false, 17),
        (false, false, false, 17), (false, true, true, 17),
        (false, true, false, 32), (false, true, false, 33),
    ] {
        let mut ui = Editor::new(Document::new(128, 16, Depth::Sixteen).unwrap());
        let (tx, inbox) = sync_channel(2);
        let (_reply, rx) = sync_channel(2);
        let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        paint.set_workload(true, true, true);
        paint.opening_budget(Some((192, 512, false)));
        paint.sharing = true;
        let mut timing = Timing::default();
        let spec = paper_tip(rgb);
        let log: Vec<_> = (0..15 + suffix).map(|i| {
            let j = if !moved && i < 15 { 0 } else { i };
            InkPoint::new(if j % 2 == 0 { 5. } else { 121. }, 8.,
                0.6 + (j % 7) as f32 * 0.063, 1000 + i * 4167)
        }).collect();
        let up = InkPoint::new(45., 8., 0., 1000 + log.len() as u64 * 4167);
        assert!(paint.start(&mut ui, spec, log[0]));
        let mut prior = inbox.try_recv().unwrap();
        let (doc, stroke, _) = prior.init.as_deref().unwrap();
        let mut scalar = Editor::new(doc.clone());
        let mut worker = Editor::new(doc.clone());
        assert!(scalar.begin(stroke.clone()) && worker.begin(stroke.clone()));
        worker.take_change();
        worker.publish_raster_only();
        worker.pack_large_on_release();
        worker.enable_opening_replay();
        for &p in &log[1..5] { paint.point(&mut ui, p); }
        paint.dispatch(&ui);
        let mut next = inbox.try_recv().unwrap();
        for (offset, through) in [(5, 10), (10, 15), (15, 25)] {
            for &p in &log[offset..through] { paint.point(&mut ui, p); }
            let p = render(&mut worker, &mut prior, false);
            paint.acknowledge(&mut ui, &mut timing, p);
            paint.dispatch(&ui);
            prior = next;
            next = inbox.try_recv().unwrap();
            assert_eq!(next.offset, offset);
            assert_eq!(next.points, log[offset..through]);
        }
        let previous = render(&mut worker, &mut prior, moved);
        assert_eq!(matches!(&previous.change, Change::Tiles(keys) if !keys.is_empty()), moved);
        let taken = started.then(|| render(&mut worker, &mut next, moved));
        for &p in &log[25..] { paint.point(&mut ui, p); }
        #[cfg(feature = "diagnostics")]
        let before = Instant::now();
        paint.release_at(&mut ui, up, Instant::now());
        #[cfg(feature = "diagnostics")]
        let after = Instant::now();
        assert_eq!(paint.trails[0].seal_sent, !started && suffix <= 32);
        paint.acknowledge(&mut ui, &mut timing, previous);
        paint.dispatch(&ui);
        let result = taken.unwrap_or_else(|| render(&mut worker, &mut next, moved));
        let joined = next.end;
        let through = if joined { log.len() } else { 25 };
        #[cfg(feature = "diagnostics")]
        if let Some((original, published)) = result.work.unwrap().lift_suffix {
            assert!(joined && original == 25 && before <= published && published <= after);
        } else {
            assert!(!joined);
        }
        assert_eq!(next.points, log[15..through]);
        assert_eq!(next.up, joined.then_some(up));
        paint.acknowledge(&mut ui, &mut timing, result);
        if !joined {
            // A declined offer reopens dispatch at the original receipt.
            paint.dispatch(&ui);
            let mut seal = inbox.try_recv().unwrap();
            assert_eq!(seal.offset, 25);
            assert_eq!(seal.points, log[25..]);
            assert_eq!(seal.up, Some(up));
            paint.acknowledge(&mut ui, &mut timing, render(&mut worker, &mut seal, true));
        }
        assert!(inbox.try_recv().is_err() && !paint.busy() && paint.committed == 1);
        let (_, _, replay) = paint.recorded.pop_front().unwrap();
        assert_eq!(replay.points, log);
        assert_eq!(replay.up, Some(up));
        for p in log { scalar.push(p); }
        assert!(scalar.end_at(up));
        for y in 0..16 {
            assert_eq!(ui.doc().current_plane().row(0, y, 128),
                scalar.doc().current_plane().row(0, y, 128));
        }
        assert!(ui.undo() && ui.doc().current_plane().is_empty());
        assert_eq!(joined, !started && moved && suffix <= 32,
            "started={started} moved={moved} rgb={rgb} suffix={suffix}");
    }
}

fn render(worker: &mut Editor, batch: &mut Batch, moved: bool) -> Packet {
    let work = Some(Offer::take(batch, moved));
    let mut dabs = Vec::new();
    let sealed = if batch.end {
        let up = batch.up.unwrap();
        Some(worker.try_end_batch_at(&batch.points, up, &mut dabs).unwrap_or_else(|| {
            for &p in &batch.points { worker.push(p); }
            worker.end_at(up)
        }))
    } else {
        if !worker.try_push_batch_into(&batch.points, &mut dabs) {
            for &p in &batch.points { worker.push(p); }
        }
        None
    };
    assert!(!worker.stroke_refused());
    Packet {
        id: batch.id, work, ack: batch.offset + batch.points.len(), sealed, refused: false,
        change: worker.take_change(), pixels: worker.doc().current_plane().clone(),
        completed: Instant::now(),
    }
}

#[test]
fn a_declined_long_lift_shows_the_first_changed_prefix_before_canvas_but_never_commits_in_layout() {
    for changed in [false, true] {
        let mut ui = Editor::new(Document::new(128, 16, Depth::Sixteen).unwrap());
        let (tx, inbox) = sync_channel(2);
        let (reply, rx) = sync_channel(2);
        let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        paint.set_workload(true, true, true);
        paint.opening_budget(Some((192, 512, false)));
        paint.sharing = true;
        let mut timing = Timing::default();
        let spec = StrokeSpec {
            tool: Tool::Brush, seed: 71, color: [12000, 32000, 61000, 65535],
            brush: Brush {
                size: 2048., spacing: 0.02, opacity: 0.79,
                tip: Texture::colored(2, 2, vec![
                    [42000, 7000, 11000, 20000], [61000, 4000, 9000, 32000],
                    [9000, 16000, 51000, 23000], [35000, 60000, 4000, 18000],
                ]),
                ..Brush::default()
            },
        };
        // A stationary first packet consumes four sensor reports but
        // leaves the down unchanged. The next packet always moves.
        let log: Vec<_> = (0..12).map(|i| {
            let x = if (changed || i >= 5) && i % 2 == 1 { 118. } else { 10. };
            InkPoint::new(x, 8., 0.86, 1000 + i * 4167)
        }).collect();
        let up = InkPoint::new(19., 8., 0., 52000);
        assert!(paint.start(&mut ui, spec, log[0]));
        let mut down = inbox.try_recv().unwrap();
        let (doc, stroke, _) = down.init.as_deref().unwrap();
        let mut worker = Editor::new(doc.clone());
        let mut scalar = Editor::new(doc.clone());
        assert!(scalar.begin(stroke.clone()));
        worker.take_change();
        assert!(worker.begin(stroke.clone()));
        worker.publish_raster_only();
        worker.pack_large_on_release();
        worker.enable_opening_replay();
        for &p in &log[1..5] { paint.point(&mut ui, p); }
        paint.dispatch(&ui);
        let mut motion = inbox.try_recv().unwrap();
        assert_eq!(motion.points, log[1..5]);
        for &p in &log[5..10] { paint.point(&mut ui, p); }
        assert!(reply.try_send(render(&mut worker, &mut down, false)).is_ok());
        paint.poll(&mut ui, &mut timing);
        let mut tail = inbox.try_recv().unwrap();
        assert!(tail.offer.is_some());
        assert_eq!(tail.points, log[5..10]);
        for &p in &log[10..] { paint.point(&mut ui, p); }
        paint.release_at(&mut ui, up, Instant::now());
        assert!(paint.trails[0].seal_sent);

        let earlier = render(&mut worker, &mut motion, false);
        let moved = matches!(&earlier.change, Change::Tiles(keys) if !keys.is_empty());
        assert_eq!(moved, changed);
        let prior = earlier.pixels.clone();
        assert!(reply.try_send(earlier).is_ok());
        paint.poll(&mut ui, &mut timing);
        assert_eq!(paint.trails[0].ack, 5);
        let late = render(&mut worker, &mut tail, moved);
        assert_eq!(late.sealed, changed.then_some(true));
        let visible = if changed { prior } else {
            assert!(matches!(&late.change, Change::Tiles(keys) if !keys.is_empty()));
            late.pixels.clone()
        };
        assert!(reply.try_send(late).is_ok());
        paint.before_canvas(&mut ui, &mut timing);
        assert_eq!(paint.trails[0].ack, if changed { 5 } else { 10 });
        assert!(ui.doc().current_plane().same(&visible));
        if !changed {
            let mut seal = inbox.try_recv().expect("send the remaining moves and up this frame");
            assert_eq!(seal.offset, 10);
            assert_eq!(seal.points, log[10..]);
            assert!(seal.end && seal.up == Some(up));
            assert!(reply.try_send(render(&mut worker, &mut seal, true)).is_ok());
        }
        paint.before_canvas(&mut ui, &mut timing);
        assert!(ui.drawing() && ui.history_cursor() == 0 && paint.committed == 0);
        assert!(ui.doc().current_plane().same(&visible));
        assert!(inbox.try_recv().is_err());
        paint.before_acquire(&mut ui, &mut timing);
        assert!(!paint.busy() && paint.committed == 1 && ui.history_cursor() == 1);
        let (_, _, replay) = paint.recorded.pop_front().unwrap();
        assert_eq!(replay.points, log);
        assert_eq!(replay.up, Some(up));
        for p in log { scalar.push(p); }
        assert!(scalar.end_at(up));
        for y in 0..16 {
            assert_eq!(ui.doc().current_plane().row(0, y, 128),
                       scalar.doc().current_plane().row(0, y, 128));
        }
        assert!(ui.undo() && ui.doc().current_plane().is_empty());
    }
}
