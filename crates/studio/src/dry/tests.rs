use super::*;
use crate::{paint::Paint, timing::Timing};
use mousedraw_canvas::{Brush, Depth, Tool};
use mousedraw_ink::Texture;
use std::time::Instant;

fn example() -> StrokeSpec {
    let mut brush = Brush { size: 323., opacity: 0.79, spacing: 0.17, flow: 0.78,
        ..Brush::studio_default(Tool::Brush) };
    brush.tip = Texture::colored(119, 163, (0..119*163).map(|i| {
        let a = (i as u16).wrapping_mul(4073);
        [a.rotate_left(5), 52401, !a, a]
    }).collect());
    assert!(brush.tip.is_some());
    StrokeSpec { brush, tool: Tool::Brush, color: [531,32819,65535,65535], seed: 7143 }
}

fn path(n: usize) -> Vec<InkPoint> {
    (0..=n).map(|i| {
        let t = i as f32 / n as f32;
        InkPoint::new(6.5 + 534.75*t, 180.5 + 74.875 * (6.1*t).cos(),
            if i == n { 0. } else { 0.23 + 0.71 * (3.1*t).sin() }, i as u64 * 3407)
    }).collect()
}
fn identical(a: &Tiles,b: &Tiles) {
    assert_eq!(a.len(),b.len());
    for (key,page) in a.iter() {
        assert!(b.tile(key).is_some_and(|p| p.pixels() == page.pixels()), "unequal tile {key:?}");
    }
}

#[test]
fn partial_packets_share_one_prefix_and_drop_cancelled_work_before_next_contact() {
    let doc = Document::new(556, 319, Depth::Sixteen).unwrap();
    let mut serial = Editor::new(doc.clone());
    let mut pair = Pair::default();
    pair.switch(true);
    let spec = example();
    let points = Arc::new(path(32));
    let packet = |start,count,end| Input {
        samples: points.clone(), start, count, offset: start, gaps: Vec::new(),
        end, ticket: None,
    };
    assert!(pair.begin(&doc,&spec));
    let ticket = Arc::new(());
    let stale = Input { ticket: Some(Arc::downgrade(&ticket)), ..packet(0,4,None) };
    drop(ticket);
    assert!(pair.render(stale).is_none());
    assert!(!pair.active());
    assert!(pair.begin(&doc,&spec));
    assert!(serial.begin(spec.clone()));
    for (start,count) in [(0,1),(1,12),(13,19)] {
        for &p in &points[start..start+count] { serial.push(p); }
        let frame = pair.render(packet(start,count,None)).unwrap();
        assert!(frame.sealed.is_none());
        identical(&frame.image,serial.doc().current_plane());
    }
    let done = pair.render(packet(32,0,Some(Some(points[32])))).unwrap();
    assert_eq!(done.sealed,Some(serial.end_at(points[32])));
    identical(&done.image,serial.doc().current_plane());
    assert!(!pair.active());
    let wet = StrokeSpec { brush: Brush { wetness: 0.82,..spec.brush.clone() },..spec };
    assert!(!pair.begin(&doc,&wet));
}

#[test]
fn drawing_worker_preserves_released_gaps_and_real_low_bits_with_a_single_undo() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let doc = Document::new(556,319,depth).unwrap();
        let mut editor = Editor::new(doc.clone());
        let mut serial = Editor::new(doc.clone());
        let mut paint = Paint::paired_worker(3);
        let mut timing = Timing::default();
        let spec = example();
        let pts = path(48);
        assert!(paint.start(&mut editor,spec.clone(),pts[0]));
        assert!(serial.begin(spec));
        for (i,&p) in pts[..48].iter().enumerate() {
            if i == 17 {
                serial.start_segment();
                paint.resume_segment(&mut editor,p);
            } else if i != 0 {
                paint.point(&mut editor,p);
            }
            serial.push(p);
        }
        paint.release_at(&mut editor,pts[48],Instant::now());
        paint.finish_all(&mut editor,&mut timing);
        assert!(serial.end_at(pts[48]));
        identical(editor.doc().current_plane(),serial.doc().current_plane());
        assert!(editor.undo());
        assert!(!editor.can_undo());
        identical(editor.doc().current_plane(),doc.current_plane());
        assert!(editor.redo());
        identical(editor.doc().current_plane(),serial.doc().current_plane());
    }
}

#[test]
#[ignore = "same-worker delivery for colour stamps, release only"]
fn paired_tryout_dispatch_canvas() {
    let paths = path(256);
    let mut workers = [Paint::paired_worker(2),Paint::paired_worker(3)];
    for (size,depth) in [(256.,Depth::Eight),(360.,Depth::Sixteen),(640.,Depth::Sixteen)] {
        let mut spec = example();
        spec.brush.size = size;
        let mut times = [Vec::new(),Vec::new()];
        let doc = Document::new(1187, 760, depth).unwrap();
        let points: Vec<_> = paths.iter().map(|p| InkPoint {x: 210.3+p.x*1.37, y: 143.75+p.y*1.3,..*p}).collect();
        let mut reference = Editor::new(doc.clone());
        assert!(reference.begin(spec.clone()));
        for &p in &points[..256] { reference.push(p); }
        assert!(reference.end_at(points[256]));
        for cycle in 0..13 {
            for i in [cycle%2,1-cycle%2] {
                let mut editor = Editor::new(doc.clone());
                let now = Instant::now();
                let worker = &mut workers[i];
                assert!(worker.start(&mut editor,spec.clone(),points[0]));
                for &p in &points[1..256] { worker.point(&mut editor,p); }
                worker.release_at(&mut editor,points[256],Instant::now());
                worker.finish_all(&mut editor,&mut Timing::default());
                let ns = now.elapsed().as_nanos();
                identical(editor.doc().current_plane(),reference.doc().current_plane());
                if cycle >= 2 { times[i].push(ns); }
            }
        }
        for (i,seq) in times.iter_mut().enumerate() {
            seq.sort_unstable();
            println!("measurement canvas_delivery size={size} depth={depth:?} lanes={} repetitions={} packet_to_commit_p50_ns={} packet_to_commit_p95_ns={}",
                i+1,seq.len(),seq[5],seq[10]);
        }
    }
}

#[test]
fn cancel_drops_all_idle_project_references_without_a_following_frame() {
    for arm in [2, 3] {
        let mut paint = Paint::paired_worker(arm);
        let mut timing = Timing::default();
        let mut doc = Document::new(620, 486, Depth::Sixteen).unwrap();
        let sentry: Arc<str> = Arc::from("session");
        let retained = Arc::downgrade(&sentry);
        doc.metadata.insert("test".into(), sentry);
        doc.active_mut().pixels.row_mut(0, 485, 620)[0] = [90,123,654,65535];
        let baseline = Arc::downgrade(doc.current_plane().tile([0,3]).unwrap());
        let mut editor = Editor::new(doc);
        let points = path(64);
        assert!(paint.start(&mut editor, example(), points[0]));
        let clock = Instant::now();
        while paint.backlog() > 0 {
            paint.poll(&mut editor, &mut timing);
            assert!(clock.elapsed().as_secs() < 10);
            std::thread::yield_now();
        }
        // The worker is holding an acknowledged, unsealed document.
        for &p in &points[1..] { paint.point(&mut editor, p); }
        paint.cancel(&mut editor);
        assert!(!editor.can_undo() && !editor.drawing() && !paint.busy());
        drop(editor);
        // No poll, extra submission or replacement worker may be required.
        while retained.strong_count() > 0 || baseline.strong_count() > 0 {
            assert!(clock.elapsed().as_secs() < 10, "idle worker retained the cancelled project");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(paint.worker_available());
        let mut editor = Editor::new(Document::new(556,319,Depth::Sixteen).unwrap());
        for _ in 0..30 {
            assert!(paint.start(&mut editor, example(), points[0]));
            paint.cancel(&mut editor);
        }
        assert!(paint.start(&mut editor, example(), points[32]));
        paint.release_at(&mut editor,points[33],Instant::now());
        paint.finish_all(&mut editor, &mut timing);
        assert_eq!(paint.committed,1);
        assert!(paint.worker_available() && editor.undo() && !editor.can_undo());
        assert!(editor.doc().current_plane().is_empty());
    }
}

#[test]
fn paired_round_packets_match_individual_dabs_including_real_lift_and_gaps() {
    let pts = Arc::new(path(107));
    for depth in [Depth::Eight, Depth::Sixteen] {
        for textured in [false, true] {
            let mut spec = example();
            spec.brush.tip = None;
            spec.brush.hardness = 0.55;
            if textured {
                spec.brush.texture = Texture::new(43, 61, (0..43*61)
                    .map(|i| (i as u16).wrapping_mul(4919)).collect());
                spec.brush.texture_strength = 0.84;
                spec.brush.texture_angle = 0.37;
                spec.brush.texture_scale = 0.88;
            }
            let mut doc = Document::new(547, 385, depth).unwrap();
            for y in 22..225 {
                doc.active_mut().pixels.row_mut(128, y, 547)
                    .fill([4567, 62621, 143, (y * 119) as u16]);
            }
            let mut reference = Editor::new(doc.clone());
            let mut both = Pair::default();
            both.switch(true);
            assert!(both.begin(&doc, &spec));
            assert!(reference.begin(spec));
            for (start, count) in [(0,1), (1,8), (9,12), (21,1), (22,85)] {
                let stop = start + count;
                let gaps = if start == 9 { vec![10] } else { Vec::new() };
                let end = (stop == 107).then_some(Some(pts[107]));
                for k in start..stop {
                    if gaps.contains(&k) { reference.start_segment(); }
                    reference.push(pts[k]);
                }
                let expected = end.map(|_| reference.end_at(pts[107]));
                let frame = both.render(Input {
                    samples: pts.clone(), start, count, offset: start,
                    gaps, end, ticket: None,
                }).unwrap();
                assert_eq!(frame.sealed, expected);
                identical(&frame.image, reference.doc().current_plane());
            }
            assert!(!both.active());
        }
    }
}

#[test]
fn automatic_policy_keeps_small_and_wet_contacts_on_one_lane() {
    let doc = Document::new(5760, 3240, Depth::Sixteen).unwrap();
    let mut pair = Pair::default();
    // Model both outcomes of the host capability check without forcing the
    // eligibility path or depending on the CPU count of the test machine.
    let mut spec = example();
    spec.brush.tip = None;
    pair.enabled = Some(false);
    assert!(!pair.begin(&doc, &spec));
    pair.enabled = Some(true);
    assert!(pair.begin(&doc, &spec));
    spec.brush.size = 126.;
    assert!(!pair.begin(&doc, &spec));
    spec.brush.size = 512.;
    spec.brush.opacity = 1.;
    assert!(!pair.begin(&doc, &spec));
    spec.brush.opacity = 0.79;
    spec.brush.sample_lower = true;
    assert!(!pair.begin(&doc, &spec));
    spec.brush.sample_lower = false;
    spec.tool = Tool::Smudge;
    assert!(!pair.begin(&doc, &spec));
}

fn independent_material(pose: &str) -> StrokeSpec {
    use mousedraw_ink::{Driver, InputSource, Paper, PaperMapping, PaperMotion, SequenceMode, TipSequence};
    let mut spec = example();
    let b = &mut spec.brush;
    b.size = if pose == "sequence" { 256. } else { 512. };
    b.spacing = 0.19;
    b.tilt = true;
    b.texture = Texture::new(53, 45, (0..53 * 45)
        .map(|i| (i as u16).wrapping_mul(3461)).collect());
    b.texture_strength = 0.83;
    b.texture_angle = 0.41;
    b.texture_scale = 0.68;
    b.paper = Some(Paper { depth: 0.37, stretch: 1.21 });
    b.controls.opacity = vec![Driver {
        source: InputSource::Pressure, minimum: 0.31, jitter: 0.07, ..Default::default()
    }];
    b.controls.mirror_jitter = [true, true];
    b.controls.pigment_jitter = [0.23, 0.37];
    match pose {
        "fixed" => {
            b.tip = None;
            b.hardness = 0.54;
            b.controls.paper_gradation = Some(0.37);
        }
        "warp" => {
            b.controls.paper_motion = Some(PaperMotion {
                mapping: PaperMapping::Warp, relative: true, phase: 0.47, offset: 0.31,
                angle: 0.73, scale: 0.69,
            });
        }
        "sequence" => {
            b.paper = None;
            b.sequence = Some(TipSequence {
                tips: vec![b.tip.take().unwrap(), Texture::new(2, 1, vec![63411, 701]).unwrap()],
                mode: SequenceMode::Shuffle,
                repeat: 1,
            });
        }
        _ => unreachable!(),
    }
    spec
}

#[test]
fn material_worker_cancellation_keeps_prior_tiles_and_publishes_each_prefix_once() {
    let mut doc = Document::new(514, 271, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(128, 122, 514).fill([60217, 413, 11285, 27919]);
    let spec = independent_material("sequence");
    let mut pair = Pair::default();
    pair.switch(true);
    let samples = Arc::new(path(24));
    let packet = |start, count| Input {
        samples: samples.clone(), start, count, offset: start, gaps: vec![11],
        end: (start + count == 24).then_some(Some(samples[24])), ticket: None,
    };
    assert!(pair.begin(&doc, &spec));
    let first = pair.render(packet(0, 3)).unwrap();
    let published = first.image.clone();
    let ticket = Arc::new(());
    let cancelled = Input { ticket: Some(Arc::downgrade(&ticket)), ..packet(3, 21) };
    drop(ticket);
    assert!(pair.render(cancelled).is_none());
    assert!(!pair.active());
    let mut reference = Editor::new(doc.clone());
    assert!(pair.begin(&doc, &spec));
    assert!(reference.begin(spec));
    for (start, count) in [(0, 3), (3, 12), (15, 9)] {
        for i in start..start + count {
            if i == 11 { reference.start_segment(); }
            reference.push(samples[i]);
        }
        let expected = (start + count == 24).then(|| reference.end_at(samples[24]));
        let frame = pair.render(packet(start, count)).unwrap();
        assert_eq!(frame.sealed, expected);
        identical(&frame.image, reference.doc().current_plane());
        if start == 0 { identical(&published, &frame.image); }
    }
    assert!(!pair.active());
    assert!(reference.undo());
    identical(reference.doc().current_plane(), doc.current_plane());
}

#[test]
#[ignore = "paired serial and independent material stamp workers, release only"]
fn paired_material_worker_delivery() {
    measure_workers(&["sequence", "fixed", "warp"], true);
}

fn paired_tip(pose: &str) -> StrokeSpec {
    use mousedraw_ink::{DualMode,DualTip};
    let mut spec = independent_material("warp");
    let b = &mut spec.brush;
    let mut dual = DualTip {strength:0.71, offset_x:-0.09, offset_y:0.12, angle:0.13, ..Default::default()};
    match pose {
        "round-pair" => {
            b.size=256.;
            b.tip=None; b.texture=None; b.paper=None;
            b.controls=Default::default();
            b.tilt=false;
        }
        "color-pair" => {
            b.size=512.;
            dual.mode=DualMode::Overlay;
            dual.tip=Texture::new(41,29,(0..41*29).map(|k|(k as u16).wrapping_mul(2171)).collect());
        }
        "grain-pair" => {
            b.size=1024.;
            b.tip=None;
            b.scatter=0.13;
            b.count=2;
            dual.mode=DualMode::Screen;
        }
        "broad-pair" => {
            b.size=4096.;
            b.tip=None;
            b.tilt=false;
            b.controls=Default::default();
            dual.mode=DualMode::Hard;
        }
        _=>unreachable!(),
    }
    b.dual=Some(dual);
    spec
}

#[test]
#[ignore="dual contact throughput with complete sample and pigment checks"]
fn measured_dual_workers() {
    measure_workers(&["round-pair","color-pair","grain-pair","broad-pair"],false);
}

fn measure_workers(poses:&[&str], regular:bool) {
    let points: Vec<_> = path(119).into_iter().enumerate().map(|(i, p)| {
        let t = i as f32 * 0.057;
        InkPoint {
            x: 197.3 + p.x * 1.28, y: 117.5 + p.y * 1.25,
            tilt_x: 0.63 * t.sin(), tilt_y: 0.19 * t.cos(), ..p
        }
    }).collect();
    let (&up, samples) = points.split_last().unwrap();
    let mut workers = [Paint::paired_worker(2), Paint::paired_worker(3)];
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(1079, 695, depth).unwrap();
        for y in 176..492 {
            doc.active_mut().pixels.row_mut(384, y, 1079)
                .fill([1201, 60311, 5277, (y * 113) as u16]);
        }
        for &pose in poses {
            let spec = if regular {independent_material(pose)} else {paired_tip(pose)};
            let mut check = Pair::default();
            check.switch(true);
            let available = check.begin(&doc, &spec);
            assert!(available);
            drop(check);
            let mut reference = Editor::new(doc.clone());
            assert!(reference.begin(spec.clone()));
            for (i, &point) in samples.iter().enumerate() {
                if i == 65 { reference.start_segment(); }
                reference.push(point);
            }
            assert!(reference.end_at(up));
            let mut full = [Vec::new(), Vec::new()];
            let mut tail = [Vec::new(), Vec::new()];
            for cycle in 0..13 {
                for i in [cycle % 2, 1 - cycle % 2] {
                    let mut editor = Editor::new(doc.clone());
                    let mut timing = Timing::default();
                    let worker = &mut workers[i];
                    let start = Instant::now();
                    assert!(worker.start(&mut editor, spec.clone(), samples[0]));
                    for (index, &point) in samples.iter().enumerate().skip(1) {
                        if index == 65 { worker.resume_segment(&mut editor, point); }
                        else { worker.point(&mut editor, point); }
                    }
                    let lift = Instant::now();
                    worker.release_at(&mut editor, up, lift);
                    worker.finish_all(&mut editor, &mut timing);
                    let done = Instant::now();
                    assert!(worker.worker_available());
                    identical(editor.doc().current_plane(), reference.doc().current_plane());
                    if cycle >= 2 {
                        full[i].push((done - start).as_nanos());
                        tail[i].push((done - lift).as_nanos());
                    }
                }
            }
            for i in 0..2 {
                full[i].sort_unstable();
                tail[i].sort_unstable();
                if !regular {
                    println!("dual_result {pose} {depth:?} {} {available} {} {} {} {}", i+1,
                        full[i][5], full[i][10], tail[i][5], tail[i][10]);
                }
                println!("measurement material_worker_delivery size={} pose={pose} depth={depth:?} lanes={} repetitions=11 packet_to_commit_p50_ns={} packet_to_commit_p95_ns={} lift_to_commit_p50_ns={} lift_to_commit_p95_ns={}",
                    spec.brush.size, i + 1, full[i][5], full[i][10], tail[i][5], tail[i][10]);
            }
        }
    }
}

// Keep earlier display owners alive through the seal. Inspect via rows
// so the comparison cannot promote a shared weight table and hide a bug.
#[test]
fn split_multiply_keeps_both_partitions_and_each_held_prefix_exact() {
    use mousedraw_ink::{PaintMode, blend::Blend};
    let mut doc = Document::new(556, 319, Depth::Sixteen).unwrap();
    for y in 0..319 {
        for x in (0..556).step_by(128) {
            let dst = doc.active_mut().pixels.row_mut(x, y, 556);
            for (i, p) in dst.iter_mut().enumerate() {
                let v = ((x + i as u32) * 47 + y * 73) as u16;
                *p = [v, v.rotate_right(7), !v, if v % 3 == 0 { 0 } else { v }];
            }
        }
    }
    let mut spec = example();
    spec.brush.size = 4096.;
    spec.brush.stabilization = 0.;
    spec.brush.spacing = 0.025;
    spec.brush.tip = Texture::new(4, 1, vec![1, 31415, 65535, 27182]);
    spec.brush.texture = Texture::new(2, 2, vec![379, 21731, 61412, 6031]);
    spec.brush.texture_strength = 0.78;
    spec.brush.paint_mode = PaintMode::Color(Blend::Multiply);
    assert!(spec.brush.supports_coated_packets(spec.color));
    let points = Arc::new(path(26));
    let same = |image: &Tiles, gold: &Tiles| {
        assert_eq!(image.len(), gold.len());
        for (k, tile) in image.iter() {
            assert!(tile.matches_pixels(gold.tile(k).unwrap().pixels()), "{k:?}");
        }
    };
    for gap in [None, Some(12)] {
        let mut held = Vec::new();
        let mut pair = Pair::default();
        pair.switch(true);
        assert!(pair.begin(&doc, &spec));
        pair.pack_on_release(true, true);
        let mut serial = Editor::new(doc.clone());
        assert!(serial.begin(spec.clone()));
        for (start, count) in [(0, 1), (1, 6), (7, 11), (18, 8)] {
            for i in start..start+count {
                if gap == Some(i) { serial.start_segment(); }
                serial.push(points[i]);
            }
            let end = (start + count == 26).then_some(Some(points[26]));
            let result = pair.render(Input {
                samples: points.clone(), start, count, offset: start,
                gaps: gap.into_iter().filter(|i| (start..start+count).contains(i)).collect(),
                end, ticket: None,
            }).unwrap();
            assert!(!result.refused);
            assert_eq!(result.sealed, end.map(|_| serial.end_at(points[26])));
            if start == 0 {
                for odd in [false, true] {
                    assert!(result.image.iter().any(|([x, y], tile)|
                        ((x ^ y) & 1 == 1) == odd && tile.multiply_tint().is_some()));
                }
            }
            same(&result.image, serial.doc().current_plane());
            held.push((result.image, serial.doc().current_plane().clone()));
        }
        drop((pair, serial));
        for (image, gold) in held { same(&image, &gold); }
    }
}
