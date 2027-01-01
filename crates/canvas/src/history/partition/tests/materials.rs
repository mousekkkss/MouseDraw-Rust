//! Both tile owners consume every input and random roll. Only writes are split.
use super::*;
use mousedraw_ink::{
    Curve, Deposition, Driver, InputSource, Paper, PaperMapping, PaperMotion,
    PaperSurface, SequenceMode, TipSequence, WetEdges,
};

fn textured(case: usize) -> StrokeSpec {
    let mut spec = wide();
    let b = &mut spec.brush;
    b.size = 238.;
    b.spacing = 0.23;
    b.minimum_size = 0.45;
    b.texture = Texture::new(49, 53, (0..49 * 53)
        .map(|i| (i as u16).wrapping_mul(3421)).collect());
    b.paper = Some(Paper { depth: 0.63, stretch: 1.2 });
    b.texture_strength = 0.71;
    b.texture_angle = 0.43;
    b.texture_scale = 0.71;
    b.controls.opacity = vec![Driver {
        source: InputSource::Pressure, minimum: 0.28, jitter: 0.15, ..Default::default()
    }];
    b.controls.flow = vec![Driver {
        source: InputSource::Speed, minimum: 0.34, ..Default::default()
    }];
    b.controls.mirror_jitter = [true, true];
    b.controls.pigment_jitter = [0.21, 0.34];
    b.scatter = 0.09;
    b.tilt = true;
    b.controls.paper_gradation = Some(0.34);
    match case {
        0 => {
            b.tip = None;
            b.hardness = 0.63;
        }
        1 => {
            b.controls.paper_motion = Some(PaperMotion {
                mapping: PaperMapping::Warp, relative: true, phase: 0.62,
                offset: 0.17, angle: 0.73, scale: 0.43,
            });
        }
        _ => {
            b.sequence = Some(TipSequence {
                tips: vec![
                    b.tip.take().unwrap(),
                    Texture::new(1, 1, vec![16387]).unwrap(),
                    Texture::new(2, 1, vec![0, 62432]).unwrap(),
                ],
                mode: SequenceMode::Shuffle,
                repeat: 1,
            });
            b.paper = None;
        }
    }
    spec
}

fn compare(base: &Document, split: &[Editor; 2], whole: &Editor) {
    for y in 0..base.height.div_ceil(tiles::EDGE) {
        for x in 0..base.width.div_ceil(tiles::EDGE) {
            let key = [x, y];
            let read = |d: &Document| d.current_plane().tile(key).cloned();
            let p = ((x ^ y) & 1) as usize;
            let ours = read(split[p].doc());
            let other = read(split[1 - p].doc());
            let expected = read(whole.doc());
            let initial = read(base);
            assert!(ours.as_ref().map(|t| t.pixels()) == expected.as_ref().map(|t| t.pixels()),
                "single and parallel planes differ at {key:?}");
            assert!(other.as_ref().map(|t| t.pixels()) == initial.as_ref().map(|t| t.pixels()),
                "foreign tile written at {key:?}");
        }
    }
}

#[test]
fn dry_material_partitions_share_tip_sequence_pressure_tilt_and_real_release() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(401, 263, depth).unwrap();
        for y in 52..212 {
            let row = doc.active_mut().pixels.row_mut(128, y, 401);
            for (i, px) in row.iter_mut().enumerate() {
                *px = [62903, (i * 79) as u16, 30125, if i % 7 == 0 { 0 } else { (y * 139) as u16 }];
            }
        }
        for case in 0..11 {
            use mousedraw_ink::{DualMode, DualTip};
            let mut spec = textured(if case < 3 { case } else { case % 2 });
            if case >= 3 {
                spec.brush.dual = Some(DualTip {
                    mode: [DualMode::Multiply, DualMode::Minimum, DualMode::Burn,
                        DualMode::Subtract, DualMode::Overlay, DualMode::Hard,
                        DualMode::Screen, DualMode::Mix][case - 3],
                    strength: 0.74, offset_x: -0.13, offset_y: 0.08,
                    tip: if case % 3 == 0 { None } else {
                        Texture::new(3, 2, vec![0, 56320, 414, 65535, 790, 21010])
                    },
                    ..Default::default()
                });
            }
            let (a, b) = Editor::bitmap_workers(&doc, &spec).unwrap();
            let mut split = [a, b];
            let mut whole = Editor::new(doc.clone());
            assert!(whole.begin(spec));
            let mut contacts = 0;
            for (i, [x, y, p]) in [[-3.75, 7.1, 0.45], [73.9, 95.2, 0.92], [219., 136., 0.74],
                [322.8, 183.3, 0.57], [371., 215., 0.86], [106., 109.25, 0.36]].into_iter().enumerate()
            {
                if i == 4 {
                    whole.start_segment();
                    for worker in &mut split { worker.start_segment(); }
                }
                let mut point = InkPoint::new(x, y, p, 4167 * i as u64);
                point.tilt_x = 0.17 * i as f32;
                point.tilt_y = -0.42;
                let marks = whole.push(point);
                contacts += marks.len();
                for worker in &mut split {
                    assert_eq!(worker.push(point), marks);
                }
                compare(&doc, &split, &whole);
            }
            assert!(contacts > 2);
            let up = InkPoint::new(27.17, 82.21, 0., 27601);
            let sealed = split[0].end_at(up) | split[1].end_at(up);
            assert_eq!(whole.end_at(up), sealed);
            compare(&doc, &split, &whole);
            assert!(whole.undo());
            for (key, tile) in doc.current_plane().iter() {
                assert!(whole.doc().current_plane().tile(key).is_some_and(|t| t.pixels() == tile.pixels()));
            }
            assert!(whole.redo());
            compare(&doc, &split, &whole);
        }
    }
}

#[test]
fn special_transfers_replay_and_derived_planes_keep_the_single_worker() {
    let doc = Document::new(270, 131, Depth::Sixteen).unwrap();
    for case in 0..10 {
        let mut spec = textured(1);
        let b = &mut spec.brush;
        match case {
            0 => b.controls.wet_edges = Some(WetEdges { strength: 0.75, width: 0.1 }),
            1 => b.controls.deposition = Some(Deposition { adhesion: 0.74, glaze: 0.44 }),
            2 => b.controls.closed_fill = true,
            3 => b.controls.size = vec![Driver { source: InputSource::Progress, ..Default::default() }],
            4 => b.controls.paper_surface = Some(PaperSurface { softness: 0.77, ..Default::default() }),
            5 => b.controls.head_profile = Curve(vec![[0., 0.], [0.5, 0.8], [1., 1.]]),
            6 => b.color_pickup = 0.17,
            7 => b.sample_lower = true,
            8 => b.dual = Some(mousedraw_ink::DualTip {
                independent: Some(Default::default()), strength: 0.75, ..Default::default()
            }),
            _ => b.taper_end = 23.,
        }
        assert!(Editor::bitmap_workers(&doc, &spec).is_none(), "case {case}");
    }
}

#[test]
fn scatter_packet_owns_exact_tiles_at_each_prefix_and_leaves_restores_serial() {
    let pts: Vec<_> = (0..23).map(|i| {
        let t = i as f32 * 0.31;
        InkPoint::new(201.7 + 177.2*t.cos(), 119.23 + 82.5*(t*2.).sin(),
            0.13 + 0.84*t.sin().abs(), 4167*i)
    }).collect();
    let up = InkPoint::new(101.5, 207.01, 0., 106123);
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(399, 257, depth).unwrap();
        for y in 3..211 {
            doc.active_mut().pixels.row_mut(128, y, 399)
                .fill([417, y as u16 * 95, 29913, 53019]);
        }
        let spec = StrokeSpec {
            brush: Brush {
                size: 231.5, hardness: 0.51, opacity: 0.79, count: 3,
                scatter: 0.25, scatter_both: true, pressure_opacity: true,
                spacing: 0.19, flow: 0.38, size_jitter: 0.21, flow_jitter: 0.22,
                ..Brush::studio_default(Tool::Brush)
            },
            tool: Tool::Brush, color: [2895, 60463, 42111, 62984], seed: 587,
        };
        let mut serial = Editor::new(doc.clone());
        let history = HistoryInk::plain(doc.current_plane().clone(), doc.dimensions());
        assert!(serial.begin_history(spec.clone(), history));
        assert!(!serial.try_push_batch_into(&pts, &mut Vec::new()));
        assert_eq!(serial.try_end_batch_at(&pts, up, &mut Vec::new()), None);
        serial.cancel();
        assert!(serial.begin(spec.clone()));
        let (a, b) = Editor::bitmap_workers(&doc, &spec).unwrap();
        let mut split = [a, b];
        let mut offset = 0;
        for stop in [5, 13, 17] {
            if offset == 13 {
                serial.start_segment();
                for e in &mut split { e.start_segment(); }
            }
            let group = &pts[offset..stop];
            let mut gold = Vec::new();
            for &p in group { serial.push_into(p, &mut gold); }
            for e in &mut split {
                let mut actual = Vec::new();
                assert!(e.try_push_batch_into(group, &mut actual));
                assert_eq!(actual, gold);
            }
            compare(&doc, &split, &serial);
            offset = stop;
        }
        for &point in &pts[offset..] { serial.push(point); }
        assert!(serial.end_at(up));
        for e in &mut split {
            assert!(e.try_end_batch_at(&pts[offset..], up, &mut Vec::new()).is_some());
        }
        compare(&doc, &split, &serial);
        assert!(serial.undo() && !serial.can_undo() && serial.redo());
        compare(&doc, &split, &serial);
    }
}

#[test]
fn wet_packet_reads_empty_baseline_tiles_cancels_and_restores_one_transaction() {
    let pts: Vec<_> = (0..30).map(|i| {
        let t = i as f32 * 0.24;
        InkPoint::new(129.15 - 126.5*t.cos(), 53.47 + 28.9*(t*2.).sin(),
            0.16 + 0.76*t.cos().abs(), i*4167)
    }).collect();
    let up = InkPoint::new(117.53, 36.11, 0., 131077);
    let mut brush = Brush {
        size: 62.7, hardness: 0.62, spacing: 0.17, opacity: 0.79,
        pressure_opacity: true, flow: 0.54, dilution: 0.13,
        wetness: 0.66, color_pickup: 0.39, pickup_blur: 0.43, hue_jitter: 0.07,
        ..Brush::studio_default(Tool::Brush)
    };
    brush.controls.wet_edges = Some(WetEdges { strength: 0.83, width: 0.19 });
    brush.controls.deposition = Some(Deposition { adhesion: 0.071, glaze: 0.34 });
    let spec = StrokeSpec { brush, tool: Tool::Brush, color: [43411, 8977, 22579, 61713], seed: 39983 };
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut base = Document::new(259, 109, depth).unwrap();
        for y in 3..102 {
            base.active_mut().pixels.row_mut(128, y, 259)
                .fill([2345, (y * 615) as u16, 49383, (y * 501) as u16]);
        }
        assert_eq!(base.stored_tiles(), 1);
        let check = |expected: &Document, actual: &Document| {
            for x in 0..3 {
                let key = [x, 0];
                let a = expected.current_plane().tile(key).map(|t| t.pixels());
                let b = actual.current_plane().tile(key).map(|t| t.pixels());
                assert!(a == b, "wet tile {key:?}");
            }
        };
        assert!(Editor::bitmap_workers(&base, &spec).is_none());
        let mut serial = Editor::new(base.clone());
        let mut batch = Editor::new(base.clone());
        let mut dabs = Vec::new();
        assert!(batch.begin(spec.clone()));
        assert!(batch.try_push_batch_into(&pts[..20], &mut dabs));
        assert!(!dabs.is_empty());
        assert!(batch.doc().stored_tiles() > 1);
        check(&base, &batch.snapshot().1);
        batch.cancel();
        check(&base, batch.doc());
        assert!(!batch.can_undo());
        assert!(batch.begin(spec.clone()) && serial.begin(spec.clone()));
        for part in [&pts[..7], &pts[7..24]] {
            dabs.clear();
            let mut marks = Vec::new();
            for &point in part { serial.push_into(point, &mut marks); }
            assert!(batch.try_push_batch_into(part, &mut dabs));
            assert_eq!(dabs, marks);
            check(serial.doc(), batch.doc());
            serial.start_segment();
            batch.start_segment();
        }
        for &point in &pts[24..] { serial.push(point); }
        assert!(serial.end_at(up));
        assert_eq!(batch.try_end_batch_at(&pts[24..], up, &mut dabs), Some(true));
        check(serial.doc(), batch.doc());
        assert!(batch.undo() && !batch.can_undo());
        check(&base, batch.doc());
        assert!(batch.redo());
        check(serial.doc(), batch.doc());
    }
}

/// Reading the old plane during the first stroke must not retain an expanded
/// copy for every page in undo history. Compare to an independent raw plane.
#[test]
fn compressed_source_stays_cold_across_paint_pickup_lift_and_undo() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut raw = Document::new(259, 131, depth).unwrap();
        let mut cold = raw.clone();
        let mut watched = Vec::new();
        for y in 0..131 {
            for x in [0, 128, 256] {
                let line = raw.active_mut().pixels.row_mut(x, y, 259);
                for (i, color) in line.iter_mut().enumerate() {
                    let v = (x + i as u32) * 37 + y * 131;
                    let word = (v as u8 as u16) * 257;
                    *color = if depth == Depth::Eight {
                        [word, 65535 - word, word / 257 % 5 * 257, if v % 7 == 0 { 0 } else { 56540 }]
                    } else {
                        [2134, 40317, 65534, if v % 7 == 0 { 0 } else { v as u16 }]
                    };
                }
            }
        }
        for (key, page) in raw.current_plane().iter() {
            let packed = std::sync::Arc::new(page.compact_for_memory().unwrap());
            watched.push((packed.clone(), packed.buffer_bytes()));
            cold.active_mut().pixels.set(key, Some(packed));
        }
        let check = |a: &Document, b: &Document| {
            let mut sa = [[0; 4]; tiles::SIDE];
            let mut sb = sa;
            for y in 0..131 {
                for x in [0, 128, 256] {
                    let left = a.current_plane().scan_row(x, y, 259, &mut sa);
                    let right = b.current_plane().scan_row(x, y, 259, &mut sb);
                    assert!(left == right, "changed pixels at {x},{y}");
                }
            }
            for (page, size) in &watched {
                assert_eq!(page.buffer_bytes(), *size, "read expanded an undo page");
            }
        };
        check(&cold, &raw);
        for case in 0..5 {
            let mut spec = textured(case % 3);
            match case {
                0 => spec.brush.dual = Some(mousedraw_ink::DualTip::default()),
                1 => {}
                2 => {
                    spec.brush.color_pickup = 0.7;
                    spec.brush.wetness = 0.6;
                    spec.brush.dilution = 0.23;
                    spec.brush.controls.wet_edges = Some(WetEdges { strength: 0.5, width: 0.2 });
                }
                3 => {
                    spec.tool = Tool::Smudge;
                    spec.brush = Brush::studio_default(Tool::Smudge);
                    spec.brush.size = 77.;
                }
                _ => spec = wide(),
            }
            let mut a = Editor::new(cold.clone());
            let mut b = Editor::new(raw.clone());
            assert!(a.begin(spec.clone()) && b.begin(spec));
            for (i, [x, y]) in [[23., 27.], [127.5, 95.], [209., 65.], [258., 120.]]
                .into_iter().enumerate()
            {
                let point = InkPoint::new(x, y, 0.45 + i as f32 * 0.13, i as u64 * 4167);
                assert_eq!(a.push(point), b.push(point));
                check(a.doc(), b.doc());
            }
            let up = InkPoint::new(109., 122., 0., 16668);
            assert!(a.end_at(up) && b.end_at(up));
            check(a.doc(), b.doc());
            assert!(a.undo());
            check(a.doc(), &raw);
            assert!(a.redo());
            check(a.doc(), b.doc());
        }
    }
}
