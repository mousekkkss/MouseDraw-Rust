//! Control the two worker slots without sleeping or starting a raster thread.
//! A reply arrives after acquisition and the ordinary poll, just before the
//! canvas resolves. The user holds the stylus still until the suffix lands.
use super::*;
use mousedraw_ink::{Paper, Program, Texture};

fn contact(paper: bool) -> StrokeSpec {
    let mut brush = Brush {
        size: 17., opacity: 0.79, spacing: 0.14, stabilization: 0.,
        ..Default::default()
    };
    if paper {
        brush.texture = Some(Texture::new(3, 2, vec![1843, 58437, 32465, 14275, 52177, 34112]).unwrap());
        brush.paper = Some(Paper::default());
        brush.texture_strength = 0.54;
    } else {
        brush.shape = Program::Pencil.shape();
    }
    StrokeSpec { tool: Tool::Brush, seed: 77, color: [2357, 32713, 56834, 65535], brush }
}

fn point(i: u64) -> InkPoint {
    // The two held samples reach the next 128-pixel page before pen-up.
    InkPoint::new(12.25 + 20. * i as f32, 19.5, 0.56 + i as f32 * 0.05, 1000 + 8333 * i)
}

fn execute(worker: &mut Editor, batch: &Batch) -> Packet {
    if let Some((_, stroke, _)) = batch.init.as_deref() {
        assert!(worker.begin(stroke.clone()));
    }
    for (i, &p) in batch.points.iter().enumerate() {
        if batch.gaps.contains(&(batch.offset + i)) { worker.start_segment(); }
        worker.push(p);
    }
    let sealed = batch.end.then(|| worker.end_at(batch.up.unwrap()));
    Packet {
        work: None,
        id: batch.id, ack: batch.offset + batch.points.len(), sealed,
        pixels: worker.doc().current_plane().clone(), change: worker.take_change(),
        completed: Instant::now(),
    }
}

fn same_plane(actual: &Editor, expected: &Editor) {
    for y in 0..40 {
        let mut x = 0;
        while x < 160 {
            let row = actual.doc().current_plane().row(x, y, 160);
            assert_eq!(row, expected.doc().current_plane().row(x, y, 160));
            x += row.len() as u32;
        }
    }
}

fn exercise(depth: Depth, ready: usize, gap: bool, cancel: bool) {
    let mut editor = Editor::new(Document::new(160, 40, depth).unwrap());
    let mut worker = Editor::new(editor.doc().clone());
    let mut direct = Editor::new(editor.doc().clone());
    let mut timing = Timing::default();
    let (tx, work) = sync_channel(2);
    let (reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.sharing = true;
    paint.action_results = Some(ActionResults::default());
    let stroke = contact(gap);
    assert!(direct.begin(stroke.clone()));
    direct.push(point(0));
    assert!(paint.start(&mut editor, stroke, point(0)));
    assert!(!paint.trails[0].display.preview);
    for i in 1..=6 {
        if gap && i == 5 {
            direct.start_segment();
            paint.resume_segment(&mut editor, point(i));
        } else {
            paint.point(&mut editor, point(i));
        }
        direct.push(point(i));
    }
    let down = work.try_recv().unwrap();
    let moves = work.try_recv().unwrap();
    assert_eq!(down.points, [point(0)]);
    assert_eq!(moves.points, [point(1), point(2), point(3), point(4)]);
    assert_eq!(paint.trails[0].in_flight, 2);
    paint.before_acquire(&mut editor, &mut timing);
    paint.poll(&mut editor, &mut timing);
    paint.before_canvas(&mut editor, &mut timing);
    assert!(work.try_recv().is_err());
    assert_eq!(paint.trails[0].sent, 5);
    assert!(reply.try_send(execute(&mut worker, &down)).is_ok());
    if ready == 2 { assert!(reply.try_send(execute(&mut worker, &moves)).is_ok()); }

    // No later pointer batch, up, poll or acquire should be necessary.
    paint.before_canvas(&mut editor, &mut timing);
    let suffix = work.try_recv().expect("a freed slot must carry the held motion in this frame");
    assert_eq!(suffix.id, down.id);
    assert!(suffix.init.is_none() && !suffix.end && suffix.up.is_none());
    assert_eq!(suffix.offset, 5);
    assert_eq!(suffix.points, [point(5), point(6)]);
    assert_eq!(suffix.gaps, if gap { vec![5] } else { vec![] });
    assert_eq!(paint.trails[0].ack, if ready == 1 { 1 } else { 5 });
    assert_eq!(paint.trails[0].in_flight, 3 - ready);
    assert_eq!(paint.trails[0].sent, 7);
    same_plane(&editor, &worker);
    paint.before_canvas(&mut editor, &mut timing);
    assert!(work.try_recv().is_err());
    assert!(editor.drawing() && editor.history_cursor() == 0);
    if ready == 1 { assert!(reply.try_send(execute(&mut worker, &moves)).is_ok()); }
    let packet = execute(&mut worker, &suffix);
    if cancel {
        paint.cancel(&mut editor);
        assert!(suffix.ticket.upgrade().is_none());
        assert!(matches!(reply.try_send(packet), Err(TrySendError::Disconnected(_))));
        paint.poll(&mut editor, &mut timing);
        assert!(!paint.busy() && !editor.drawing() && !editor.can_undo());
        assert!(editor.doc().current_plane().is_empty());
        assert!(paint.recorded.is_empty() && paint.committed == 0);
        assert!(paint.action_results.unwrap().strokes.is_empty());
        return;
    }
    assert!(reply.try_send(packet).is_ok());
    paint.before_canvas(&mut editor, &mut timing);
    assert_eq!(paint.backlog(), 0);
    assert!(work.try_recv().is_err());
    assert!(editor.drawing() && editor.history_cursor() == 0);
    assert!(paint.recorded.is_empty() && paint.committed == 0);
    same_plane(&editor, &direct);
    assert!((0..40).any(|y| editor.doc().current_plane().row(128, y, 160)
        .iter().any(|c| c[3] > 0)));

    paint.release_at(&mut editor, point(7), Instant::now());
    let seal = work.try_recv().unwrap();
    assert!(seal.end && seal.points.is_empty() && seal.gaps.is_empty());
    assert_eq!(seal.offset, 7);
    assert_eq!(seal.up, Some(point(7)));
    assert!(direct.end_at(point(7)));
    assert!(reply.try_send(execute(&mut worker, &seal)).is_ok());
    paint.before_canvas(&mut editor, &mut timing);
    assert!(editor.drawing() && editor.history_cursor() == 0);
    assert!(work.try_recv().is_err());
    paint.before_acquire(&mut editor, &mut timing);
    assert!(!paint.busy() && !editor.drawing());
    assert_eq!(paint.committed, 1);
    assert_eq!(timing.commit.count(), 1);
    assert_eq!(paint.recorded.len(), usize::from(!gap));
    let history = paint.action_results.unwrap();
    assert_eq!(history.strokes.len(), 1);
    assert_eq!(history.strokes[0].1.points, (0..=7).map(point).collect::<Vec<_>>());
    assert_eq!(history.strokes[0].1.gaps, suffix.gaps);
    same_plane(&editor, &direct);
    assert!(editor.undo());
    assert!(!editor.can_undo() && editor.doc().current_plane().is_empty());
    assert!(editor.redo());
    same_plane(&editor, &direct);
}

#[test]
fn partial_ack_dispatches_the_waiting_movement_in_the_same_frame() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for ready in [1, 2] {
            for gap in [false, true] {
                exercise(depth, ready, gap, false);
            }
        }
    }
}

#[test]
fn cancelling_a_late_movement_drops_queued_and_unpublished_answers() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for ready in [1, 2] {
            exercise(depth, ready, ready == 2, true);
        }
    }
}
