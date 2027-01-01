//! Resolve a queued lift between the frame poll and canvas preparation.
//! Use the real offer and channels, with no worker scheduling assumptions.
use super::*;
use super::super::lift::Offer;
use mousedraw_ink::Texture;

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
