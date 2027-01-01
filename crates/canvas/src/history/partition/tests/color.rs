//! Compare every visible compact RGB prefix with ordinary ordered input.
use super::*;
use mousedraw_ink::{Contact, Paper};

#[track_caller]
fn same(a: &Tiles, b: &Tiles) {
    assert_eq!(a.len(), b.len());
    for (k, p) in a.iter() {
        let q = b.tile(k).unwrap();
        if !p.same_pixels(q) {
            let differences: Vec<_> = p.pixels().iter().zip(q.pixels()).enumerate()
                .filter(|(_, (x, y))| x != y).collect();
            panic!("tile {k:?} incorrect {} first {:?}", differences.len(), differences[0]);
        }
    }
}

fn run(depth: Depth, size: f32, fine: bool, way: u8) {
    let mut doc = Document::new(263, 153, depth).unwrap();
    for y in 0..153u32 {
        for x in (0..263u32).step_by(128) {
            for (i, px) in doc.active_mut().pixels.row_mut(x, y, 263).iter_mut().enumerate() {
                let n = (x + i as u32 + 317 * y) as u16;
                *px = [!n, n.rotate_right(4), n, if i % 11 == 0 { 0 } else { n.wrapping_mul(411) }];
            }
        }
    }
    let mut spec = wide();
    spec.brush.size = size;
    spec.brush.stabilization = 0.;
    spec.brush.angle = 0.43;
    spec.brush.ratio = 0.82;
    spec.brush.spacing = 0.073;
    spec.brush.pressure_opacity = way % 2 == 0;
    if fine { spec.brush.contact = Contact::Fine; }
    if way % 3 != 0 {
        spec.brush.texture = Texture::new(19, 13, (0..247u16)
            .map(|i| i.wrapping_mul(3833)).collect());
        spec.brush.texture_angle = 0.39;
        spec.brush.texture_scale = 1.31;
        spec.brush.texture_strength = 0.81;
        spec.brush.paper = Some(Paper { depth: 0.71, stretch: 1.25 });
    }
    let point = |i: u64| InkPoint::new(
        28. + ((i * 173) % 237) as f32, 44. + (i % 6) as f32 * 11.,
        0.45 + (i % 7) as f32 * 0.079, i * 4167,
    );
    let mut ed = Editor::new(doc.clone());
    let mut plain = Editor::new(doc.clone());
    assert!(ed.begin(spec.clone()) && plain.begin(spec.clone()));
    ed.pack_large_on_release();
    let mut dabs = Vec::new();
    let mut snapshots = Vec::new();
    let first = point(0);
    plain.push(first);
    if !ed.try_push_batch_into(&[first], &mut dabs) {
        ed.push_into(first, &mut dabs);
    }
    assert!(!dabs.is_empty());
    same(ed.doc().current_plane(), plain.doc().current_plane());
    snapshots.push((ed.doc().current_plane().clone(), plain.doc().current_plane().clone()));
    if way == 4 {
        ed.cancel();
        same(ed.doc().current_plane(), doc.current_plane());
        assert!(!ed.can_undo());
        return;
    }
    let mut next = 1;
    if way == 2 {
        ed.start_segment();
        plain.start_segment();
    }
    if way == 0 || way == 2 || way == 5 {
        let mut p = point(next);
        if way == 2 { p.pressure = 0.; }
        plain.push(p);
        dabs.clear();
        if !ed.try_push_batch_into(&[p], &mut dabs) {
            ed.push_into(p, &mut dabs);
        }
        same(ed.doc().current_plane(), plain.doc().current_plane());
        snapshots.push((ed.doc().current_plane().clone(), plain.doc().current_plane().clone()));
        next += 1;
    }
    if way == 3 {
        // A direct continuation must keep the prior pigment and visible snapshot.
        ed.push(point(next));
        plain.push(point(next));
        same(ed.doc().current_plane(), plain.doc().current_plane());
        next += 1;
    }
    let changed = if way == 1 {
        assert!(plain.end());
        ed.end()
    } else {
        let through = if way == 5 { next + 100 } else { next + 4 };
        let tail: Vec<_> = (next..through).map(point).collect();
        let mut up = point(through);
        up.pressure = 0.;
        for &p in &tail { plain.push(p); }
        assert!(plain.end_at(up));
        dabs.clear();
        ed.try_end_batch_at(&tail, up, &mut dabs).unwrap()
    };
    assert!(changed && !ed.stroke_refused());
    same(ed.doc().current_plane(), plain.doc().current_plane());
    assert!(ed.undo() && !ed.can_undo());
    same(ed.doc().current_plane(), doc.current_plane());
    assert!(ed.redo() && !ed.can_redo());
    same(ed.doc().current_plane(), plain.doc().current_plane());
    for (a,b) in snapshots { same(&a, &b); }
}

macro_rules! check_color {
    ($way:expr, $eight:ident, $sixteen:ident) => {
        #[test]
        fn $eight() { run(Depth::Eight, if $way % 2 == 0 { 1024. } else { 2048. }, $way % 2 == 1, $way); }
        #[test]
        fn $sixteen() { run(Depth::Sixteen, if $way % 2 == 0 { 1024. } else { 2048. }, $way % 2 == 1, $way); }
    };
}
check_color!(0, rgb8_ordered, rgb16_ordered);
check_color!(1, rgb8_synthetic, rgb16_synthetic);
check_color!(2, rgb8_gap, rgb16_gap);
check_color!(3, rgb8_point, rgb16_point);
check_color!(4, rgb8_cancel, rgb16_cancel);
check_color!(5, rgb8_overflow, rgb16_overflow);
#[test]
fn rgb8_wide() { run(Depth::Eight, 4096., true, 0); }
#[test]
fn rgb16_wide() { run(Depth::Sixteen, 4096., true, 0); }

#[test]
fn unsupported_and_standard_openings_also_keep_exact_tap_coverage() {
    for mode in 0..4 {
        let mut spec = wide();
        let mut doc = Document::new(128, 129, Depth::Sixteen).unwrap();
        if mode != 0 { spec.brush.size = 1024.; }
        if mode == 1 { spec.brush.scatter = 0.2; }
        if mode == 2 {
            doc.active_mut().pixels.row_mut(7, 8, 128)[0] = [123, 456, 123, 65535];
            doc.active_mut().alpha_lock = true;
        }
        let mut ed = Editor::new(doc.clone());
        let mut ordinary = Editor::new(doc);
        assert!(ed.begin(spec.clone()) && ordinary.begin(spec));
        if mode == 3 { ed.pack_on_release(); } else { ed.pack_large_on_release(); }
        let p = InkPoint::new(55.25, 62.5, 0.77, 100);
        ordinary.push(p);
        if !ed.try_push_batch_into(&[p], &mut Vec::new()) { ed.push(p); }
        same(ed.doc().current_plane(), ordinary.doc().current_plane());
        assert_eq!(ed.end(), ordinary.end());
        same(ed.doc().current_plane(), ordinary.doc().current_plane());
    }
}
