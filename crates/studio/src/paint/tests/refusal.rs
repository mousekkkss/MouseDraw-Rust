//! Transient and persistent memory pressure on the actual paint lanes.
use super::*;
use mousedraw_ink::Texture;
use std::io::Write;

fn gate(name: &str) {
    println!("pressure_gate {name} {}", std::process::id());
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "resume");
}

fn bitmap(size: f32) -> StrokeSpec {
    let mut brush = Brush {
        size, minimum_size: 1., stabilization: 0., opacity: 0.79, flow: 0.71, spacing: 0.09,
        ..Brush::studio_default(Tool::Brush)
    };
    brush.tip = Texture::colored(71, 67, (0..71*67).map(|i| {
        let v = (i as u16).wrapping_mul(3817);
        [v, !v, v.rotate_left(3), v.rotate_left(5)]
    }).collect());
    StrokeSpec { brush, tool: Tool::Brush, color: [13351, 2742, 35123, 65535], seed: 4176 }
}

fn compare(a: &Editor, b: &Editor) {
    let before = a.doc().current_plane();
    let after = b.doc().current_plane();
    assert_eq!(before.len(), after.len());
    for (key, page) in before.iter() {
        assert!(page.same_pixels(after.tile(key).unwrap()));
    }
}

#[test]
#[ignore = "requires tools/contact-shortage.py and a dedicated child"]
fn constrained_paint_lane() {
    let mode = std::env::var("MD_DAB_CASE").unwrap();
    let depth = if mode.ends_with('8') { Depth::Eight } else { Depth::Sixteen };
    let split = mode.starts_with("pair");
    let permanent = mode.contains("hold");
    let mut editor = Editor::new(Document::new(2048, 2048, depth).unwrap());
    let mut clock = Timing::default();
    let mut writer = Paint::paired_worker(if split {3} else {2});
    writer.set_workload(false, !split, true);
    let warm = InkPoint::new(80., 85., 0.77, 1);
    assert!(writer.start(&mut editor, bitmap(256.), warm));
    writer.release_at(&mut editor, InkPoint::new(94., 91., 0., 5102), Instant::now());
    writer.finish_all(&mut editor, &mut clock);
    assert!(writer.committed == 1 && editor.can_undo());
    let before = editor.doc().clone();
    let mut exact = Editor::new(before.clone());
    let spec = bitmap(2048.);
    assert!(Editor::bitmap_workers(&before, &spec).is_some());
    let points = (0..12).map(|i| InkPoint::new(930. + 19. * i as f32, 991. + 6. * i as f32,
        if i == 11 {0.} else {0.67 + i as f32 * 0.02}, 22000 + 6221*i)).collect::<Vec<_>>();
    writer.sharing = true;
    writer.action_results = Some(ActionResults::default());
    gate("start");
    assert!(writer.start(&mut editor, spec.clone(), points[0]));
    for &sample in &points[1..7] { writer.point(&mut editor, sample); }
    let started = Instant::now();
    while writer.backlog() != 0 && !writer.trim_after_shortage {
        writer.poll(&mut editor, &mut clock);
        assert!(started.elapsed() < Duration::from_secs(45));
        std::thread::sleep(Duration::from_millis(1));
    }
    let replayed = writer.trim_after_shortage;
    if !permanent { gate("finish"); }
    for &sample in &points[7..11] { writer.point(&mut editor, sample); }
    writer.release_at(&mut editor, points[11], Instant::now());
    writer.finish_all(&mut editor, &mut clock);
    if permanent { gate("finish"); }
    assert!(writer.worker_available() && !writer.busy() && !editor.drawing());
    assert_eq!(writer.backlog(), 0);
    if writer.refused_contact {
        assert!(permanent && replayed);
        assert_eq!(writer.committed, 1);
        assert_eq!(editor.history_cursor(), 1);
        compare(&editor, &exact);
        assert!(writer.recorded.is_empty());
        assert!(writer.action_results.as_ref().unwrap().strokes.is_empty());
        assert!(writer.start(&mut editor, spec.clone(), points[0]));
        for &sample in &points[1..11] { writer.point(&mut editor, sample); }
        writer.release_at(&mut editor, points[11], Instant::now());
        writer.finish_all(&mut editor, &mut clock);
    }
    assert_eq!(writer.committed, 2);
    assert_eq!(editor.history_cursor(), 2);
    assert_eq!(writer.recorded.len(), 1);
    assert_eq!(writer.recorded[0].2.points, points[..11]);
    assert_eq!(writer.recorded[0].2.up, Some(points[11]));
    assert_eq!(writer.action_results.as_ref().unwrap().strokes.len(), 1);
    assert!(editor.undo());
    compare(&editor, &exact);
    assert!(editor.redo());
    assert!(exact.begin(spec));
    for &sample in &points[..11] { exact.push(sample); }
    assert!(exact.end_at(points[11]));
    compare(&editor, &exact);
    println!("pressure_replay {mode} {replayed}");
    println!("pressure_stroke {mode} {}", !writer.refused_contact);
}

#[test]
fn refused_serial_prefix_releases_editor_before_the_reply_reaches_the_ui() {
    let mut doc = Document::new(2048, 2048, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 2048)[0] = [7, 8, 0, 65535];
    let weak = std::sync::Arc::downgrade(doc.current_plane().tile([0,0]).unwrap());
    let mut writer = Some((74, Editor::new(doc)));
    assert_eq!(weak.strong_count(), 1);
    let packet = Lane::refused(&mut writer, 12, None);
    assert!(writer.is_none());
    assert_eq!(weak.strong_count(), 0);
    assert!(packet.refused && packet.sealed.is_none() && packet.pixels.is_empty());
    assert!(matches!(packet.change, Change::None));
    assert_eq!((packet.id, packet.ack), (74, 12));
}
