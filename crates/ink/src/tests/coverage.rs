use super::round::{Field, HEIGHT, WIDTH, packet_fixture, pigment};
use super::*;
use std::time::Instant;

mod trains;

struct Painting<'a, S> {
    original: &'a S,
    current: S,
    immutable: bool,
}

impl<S: Surface> Surface for Painting<'_, S> {
    fn size(&self) -> [u32; 2] {
        self.current.size()
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        self.current.row(x, y)
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        self.current.row_mut(x, y)
    }
    fn mask(&self, x: u32, y: u32) -> Option<&[u16]> {
        self.current.mask(x, y)
    }
    fn unmasked_layer(&self) -> bool { self.current.unmasked_layer() }
    fn mask_paint(&self) -> bool { self.current.mask_paint() }
    fn alpha_lock(&self) -> bool { self.current.alpha_lock() }
    fn immutable_pickup(&self) -> bool {
        self.immutable
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        self.immutable.then(|| self.original.row(x, y))
    }
}

#[test]
fn analytic_soft_rows_match_each_fine_density_including_the_zero_cutoff() {
    use crate::{dynamics::Mark, head::Head, symmetry::Arm};
    let brush = super::round::brush(143., false).for_precision(true);
    let mut stroke = Stroke::new(brush.clone(), Tool::Brush, INK, 17);
    let mut dabs = Vec::new();
    stroke.push_into(point(40., 20.), &mut Grid::blank(7), &mut dabs);
    let mut dab = dabs[0];
    let cutoff = 0.5_f32 / 65535.;
    for x in [0, 65_407_u32] {
        for radius in [0.18, 0.5, 15.75, 64., 256., 2048.] {
            for hardness in [0., 0.01, 0.46, 0.94, 0.98] {
                dab.x = x as f32 + 64.5;
                dab.y = 76.5;
                dab.angle = 0.;
                dab.ratio = 1.;
                dab.radius = radius;
                dab.hardness = hardness;
                let mark = Mark::fixed(dab, 17);
                let head = Head::new(&brush, mark, false, Arm::Original, [65536; 2]);
                for flow in [
                    cutoff.next_down(),
                    cutoff,
                    cutoff.next_up(),
                    0.00087,
                    0.173,
                    1.,
                ] {
                    let circle = head.circle(flow, true).unwrap();
                    for y in [76, 80, 103] {
                        let row = circle.row(y);
                        assert!(row.soft_span(129));
                        let before: [u16; 129] = std::array::from_fn(|i| pigment(i * 3)[3]);
                        let mut fast = before;
                        row.add_fringe(x, &mut fast);
                        for (i, &a) in before.iter().enumerate() {
                            let density = row.density((x + i as u32) as f32 + 0.5, 1.);
                            let expected =
                                (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16;
                            assert_eq!(
                                fast[i], expected,
                                "x={x} y={y} i={i} radius={radius} hardness={hardness} flow={flow}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn capped_union_reads_original_spans_across_retraces_selections_and_lift() {
    let path: Vec<_> = (0..22)
        .map(|i| {
            let t = i as f32 * 0.47;
            InkPoint::new(
                39. + 59. * t.sin(),
                26. + 32. * (t * 2.).cos(),
                0.05 + 0.91 * (t * 0.31).sin().abs(),
                i * 4167,
            )
        })
        .collect();
    for (tool, size, hardness, opacity) in [
        (Tool::Brush, 103., 1., 0.49),
        (Tool::Brush, 103., 1., 1.),
        (Tool::Brush, 19.5, 0.995, 1.),
        (Tool::Brush, 1.7, 1., 1.),
        (Tool::Eraser, 92., 1., 0.78),
        (Tool::Brush, 25., 0.995, 0.001),
        (Tool::Brush, 1.7, 1., 0.63),
    ] {
        for high in [false, true] {
            for selection in [false, true] {
                let mut original = Grid::blank(7);
                for (i, p) in original.pixels.iter_mut().enumerate() {
                    *p = pigment(i);
                }
                if selection {
                    original.mask = Some((0..W * H).map(|i| pigment(i * 3)[3]).collect());
                }
                let mut reference = original.clone();
                let mut current = original.clone();
                current.span = 45;
                let mut fast = Painting {
                    original: &original,
                    current,
                    immutable: true,
                };
                let b = Brush {
                    size,
                    hardness,
                    opacity,
                    stabilization: 0.,
                    ..Brush::studio_default(tool)
                }
                .for_precision(high);
                assert!(b.continuous(tool));
                let mut a = Stroke::new(b.clone(), tool, INK, 17).scalar_reference();
                let mut z = Stroke::new(b, tool, INK, 17);
                let (&up, moves) = path.split_last().unwrap();
                for (i, &point) in moves.iter().enumerate() {
                    assert_eq!(a.push(point, &mut reference), z.push(point, &mut fast));
                    assert!(
                        fast.current.pixels == reference.pixels,
                        "{tool:?} size={size} high={high} selection={selection} i={i}"
                    );
                }
                let (full, compact) = z.coverage_bytes();
                assert_eq!(full, 0);
                assert!(compact > 0 && compact * 8 <= a.coverage_bytes().0);
                assert_eq!(a.finish_at(up, &mut reference), z.finish_at(up, &mut fast));
                assert!(fast.current.pixels == reference.pixels);
            }
        }
    }
}

#[test]
fn soft_round_density_survives_single_contacts_packet_splits_and_lift() {
    compare_density(false);
}

#[test]
fn textured_density_is_identical_across_packet_splits_caches_masks_and_lift() {
    compare_density(true);
}

fn compare_density(textured: bool) {
    let points: Vec<_> = (0..32)
        .map(|i| {
            let t = i as f32 * 0.6;
            InkPoint::new(
                40. + 59. * t.sin(),
                18. + 29. * (t * 1.4).cos(),
                (t * 0.3).sin().abs().max(0.07),
                i * 4167,
            )
        })
        .collect();
    for (size, fine, masked, terminal, opacity, flow) in [
        (143., false, false, false, 0.62, 1.),
        (143., true, false, true, 0.62, 0.69),
        (143., false, true, true, 0.62, 0.00087),
        (143., true, true, false, 0.62, 0.00862),
        (960., true, true, true, 0.62, 0.0039),
        (961., false, false, false, 0.39, 0.77),
        (1024., false, true, false, 0.62, 0.13),
        (2048., true, true, true, 0.62, 0.016),
        (4096., true, false, false, 0.62, 0.17),
        (143., true, false, true, 1., 1.),
        (256., true, true, false, 1., 0.00087),
        (2048., true, false, true, 1., 0.39),
    ] {
        // Change backgrounds inside the same stroke. Cover both blank
        // and painted spans, including a transparent pixel with hidden RGB.
        let mut original = Grid::blank(if masked { 13 } else { 77 });
        for (i, p) in original.pixels.iter_mut().enumerate() {
            *p = match i / W % 3 {
                0 => [0; 4],
                1 if i % W == 16 => [100, 203, 255, 0],
                1 => [0; 4],
                _ => pigment(i),
            };
        }
        if masked {
            original.mask = Some((0..W * H).map(|i| pigment(i * 3)[3]).collect());
        }
        let mut gold = original.clone();
        let mut current = original.clone();
        current.span = 53;
        let mut fast = Painting {
            original: &original,
            current,
            immutable: true,
        };
        let b = Brush {
            stabilization: 0.,
            opacity,
            flow,
            spacing: if size > 960. { 0.008 } else { 0.12 },
            hardness: 0.64,
            ..super::round::brush(size, textured)
        }
        .for_precision(fine);
        if opacity == 1. {
            let mut standard = b.clone();
            standard.contact = Contact::Standard;
            assert!(!standard.supports_round_packets(INK));
        }
        let mut slow = Stroke::new(b.clone(), Tool::Brush, INK, 17).scalar_reference();
        let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
        assert!(pen.can_batch());
        let (mut expected, mut actual) = (Vec::new(), Vec::new());
        let mut start = 0;
        for end in [1, 7, 9, 15, 16, 23] {
            if start == 9 {
                slow.start_segment();
                pen.start_segment();
            }
            for &p in &points[start..end] {
                slow.push_into(p, &mut gold, &mut expected);
            }
            pen.push_batch_into(&points[start..end], &mut fast, &mut actual);
            assert_eq!(actual, expected);
            assert!(fast.current.pixels == gold.pixels, "end={end} flow={flow}");
            let (full, compact) = pen.coverage_bytes();
            assert_eq!(full, 0);
            assert!(compact > 0 && compact * 8 <= slow.coverage_bytes().0);
            start = end;
        }
        let (&up, rest) = points[start..].split_last().unwrap();
        for &p in rest {
            slow.push_into(p, &mut gold, &mut expected);
        }
        slow.finish_at_into(up, &mut gold, &mut expected);
        if terminal {
            pen.finish_batch_at_into(rest, up, &mut fast, &mut actual);
        } else {
            pen.push_batch_into(rest, &mut fast, &mut actual);
            pen.finish_at_into(up, &mut fast, &mut actual);
        }
        assert_eq!(actual, expected);
        assert!(fast.current.pixels == gold.pixels, "lift flow={flow}");
    }
}

#[test]
#[ignore = "paired accounting for temporary coverage buffers on a real stroke"]
fn synthetic_capped_contours() {
    contour_memory(false);
}

#[test]
#[ignore = "paired resident buffers and CPU times for textured contacts"]
fn synthetic_textured_contours() {
    contour_memory(true);
}

fn contour_memory(textured: bool) {
    let base = Field {
        pixels: (0..WIDTH * HEIGHT).map(pigment).collect(),
        writes: 0,
    };
    let current = Field {
        pixels: base.pixels.clone(),
        writes: 0,
    };
    let mut surface = Painting {
        original: &base,
        current,
        immutable: false,
    };
    let points = packet_fixture();
    let (&up, moves) = points.split_last().unwrap();
    for (size, soft, opacity) in [
        (256., false, 0.6),
        (512., false, 0.6),
        (1024., false, 0.6),
        (1024., false, 1.),
        (256., true, 0.62),
        (512., true, 0.62),
        (960., true, 0.62),
        (1536., true, 0.62),
    ] {
        if textured && !soft { continue; }
        let b = if soft {
            Brush {
                opacity,
                hardness: 0.55,
                spacing: 0.17,
                ..super::round::brush(size, textured)
            }
        } else {
            Brush {
                size,
                opacity,
                ..Brush::studio_default(Tool::Brush)
            }
        }
        .for_precision(true);
        assert_eq!(b.opacity, opacity);
        let mut gold = Field {
            pixels: base.pixels.clone(),
            writes: 0,
        };
        let mut reference = Stroke::new(b.clone(), Tool::Brush, INK, 17).scalar_reference();
        let mut expected = Vec::new();
        for &p in moves {
            reference.push_into(p, &mut gold, &mut expected);
        }
        reference.finish_at_into(up, &mut gold, &mut expected);
        let mut times = [Vec::new(), Vec::new()];
        let mut bytes = [0; 2];
        for cycle in 0..13 {
            for k in [cycle % 2, 1 - cycle % 2] {
                surface.immutable = k == 1;
                surface.current.pixels.copy_from_slice(&base.pixels);
                let mut dabs = Vec::new();
                let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                let start = Instant::now();
                if soft {
                    pen.push_into(moves[0], &mut surface, &mut dabs);
                    for packet in moves[1..].chunks(8) {
                        pen.push_batch_into(packet, &mut surface, &mut dabs);
                    }
                } else {
                    for &p in moves {
                        pen.push_into(p, &mut surface, &mut dabs);
                    }
                }
                let ns = start.elapsed().as_nanos();
                let (full, compact) = pen.coverage_bytes();
                assert_eq!(if k == 1 { full } else { compact }, 0);
                bytes[k] = full + compact;
                pen.finish_at_into(up, &mut surface, &mut dabs);
                assert_eq!(dabs, expected);
                assert!(gold.pixels == surface.current.pixels);
                if cycle > 1 {
                    times[k].push(ns);
                }
            }
        }
        for row in &mut times {
            row.sort_unstable();
        }
        assert!(bytes[1] > 0 && bytes[0] >= 8 * bytes[1]);
        println!(
            "measurement capped_contours textured={textured} size={size} soft={soft} opacity={opacity} full_bytes={} compact_bytes={} full_p50_ns={} compact_p50_ns={}",
            bytes[0], bytes[1], times[0][5], times[1][5]
        );
    }
}
#[test]
fn dry_material_bitmap_and_special_blend_keep_exact_pigment_without_the_second_original() {
    use crate::{PaintMode, Paper, Texture, blend::Blend};
    let path: Vec<_> = (0..14u64).map(|i| {
        let theta = i as f32 * 1.3;
        InkPoint::new(40. + 58. * theta.sin(), 15. + 32. * (theta * 1.4).cos(),
            0.13 + 0.84 * (theta * 0.22).sin().abs(), i * 4167)
    }).collect();
    for fine in [false, true] {
        for masked in [false, true] {
            for kind in 0..5 {
                let mut brush = super::round::brush(if kind == 4 { 2048. } else { 153. }, true);
                brush.opacity = 0.76;
                brush.flow = if kind == 1 { 0.0037 } else { 0.52 };
                brush.hardness = 0.63;
                brush.spacing = 0.052;
                brush.stabilization = 0.;
                if kind != 0 {
                    brush.tip = Some(if kind == 1 {
                        Texture::new(13, 17, (0..13*17).map(|i| pigment(i)[3]).collect()).unwrap()
                    } else {
                        Texture::colored(13, 17, (0..13*17).map(pigment).collect()).unwrap()
                    });
                    brush.angle = 0.43;
                    brush.ratio = 0.82;
                }
                if kind == 3 {
                    brush.paint_mode = PaintMode::Color(Blend::Multiply);
                } else if kind != 4 {
                    brush.paper = Some(Paper { depth: 0.71, stretch: 1.25 });
                }
                let mut source = Grid::blank(13);
                for (i, p) in source.pixels.iter_mut().enumerate() {
                    *p = if i % 3 == 1 { [400, 131, 33, 0] } else { pigment(i) };
                }
                if masked {
                    source.mask = Some((0..W * H).map(|i| pigment(11 * i)[3]).collect());
                }
                let mut gold = source.clone();
                let mut fast = Painting { original: &source, current: source.clone(), immutable: true };
                fast.current.span = 47;
                let b = brush.for_precision(fine);
                let mut a = Stroke::new(b.clone(), Tool::Brush, INK, 123).scalar_reference();
                let mut z = Stroke::new(b, Tool::Brush, INK, 123);
                let (up, moves) = path.split_last().unwrap();
                for (i, &p) in moves.iter().enumerate() {
                    assert_eq!(a.push(p, &mut gold), z.push(p, &mut fast));
                    assert!(gold.pixels == fast.current.pixels, "{kind} {fine} {masked} move {i}");
                }
                assert!(gold.pixels != source.pixels, "empty fixture {kind} {fine} {masked}");
                let bytes = z.coverage_bytes().0;
                if kind <= 1 {
                    assert!(bytes * 9 <= a.coverage_bytes().0 * 2, "A16 + A16, no duplicated RGB");
                }
                assert!(bytes != 0 && bytes * 9 <= a.coverage_bytes().0 * 5,
                    "{kind} {fine} {masked} resident {bytes} vs {:?}", a.coverage_bytes());
                assert_eq!(a.finish_at(*up, &mut gold), z.finish_at(*up, &mut fast));
                assert!(gold.pixels == fast.current.pixels, "{kind} {fine} {masked} lift");
            }
        }
    }
}

#[test]
fn rectangular_image_coats_match_scalar_in_all_modes_and_dissolve_coordinates() {
    use crate::{PaintMode, Paper, Texture};
    let tip = Texture::colored(13, 19, (0..13 * 19).map(pigment).collect()).unwrap();
    let mut base = Grid::blank(19);
    for (i, color) in base.pixels.iter_mut().enumerate() {
        *color = pigment(i * 3);
    }
    let path = [
        InkPoint::new(15., 32., 0.62, 0),
        InkPoint::new(89., 11., 0.94, 4167),
        InkPoint::new(29., 27., 0.37, 8334),
        InkPoint::new(-9., 11., 0.89, 12501),
    ];
    for mode in PaintMode::all() {
        for (fine, paper, opacity) in [(false, false, 1.), (true, true, 0.72)] {
            let mut b = super::round::brush(157., true).for_precision(fine);
            b.paint_mode = mode;
            b.tip = Some(tip.clone());
            b.angle = 0.53;
            b.ratio = 0.67;
            b.opacity = opacity;
            b.flow = 0.38;
            b.stabilization = 0.;
            if paper { b.paper = Some(Paper { depth: 0.47, stretch: 1.83 }); }
            let mut source = INK;
            source[3] = u16::MAX;
            let mut a = Stroke::new(b.clone(), Tool::Brush, source, 736).scalar_reference();
            let mut z = Stroke::new(b, Tool::Brush, source, 736);
            let mut gold = base.clone();
            let mut fast = Painting { original: &base, current: base.clone(), immutable: true };
            fast.current.span = 67;
            let (up, moves) = path.split_last().unwrap();
            for &p in moves {
                assert_eq!(a.push(p, &mut gold), z.push(p, &mut fast));
                assert!(gold.pixels == fast.current.pixels, "move {mode:?} fine={fine}");
            }
            assert_eq!(a.finish_at(*up, &mut gold), z.finish_at(*up, &mut fast));
            assert!(gold.pixels == fast.current.pixels, "up {mode:?} fine={fine}");
        }
    }
}

#[test]
fn coated_packets_preserve_each_sample_boundary_small_pressure_and_immutable_base() {
    use crate::blend::Blend;
    let path: Vec<_> = (0..24).map(|i| {
        let t = i as f32 * 1.67;
        InkPoint::new(40. + 60. * t.sin(), 12. + 25. * t.cos(),
            0.04 + 0.86 * (t * 0.41).sin().abs(), i * 4167)
    }).collect();
    for fine in [false, true] {
        for kind in 0..18 {
            // Actual four-lane bitmap packets with and without stationary
            // paper. Include flows just above and below a rounded word.
            crate::tests::measurement::RGB_GROUPS.set(0);
            crate::tests::measurement::MASK_GROUPS.set(0);
            let size = if kind >= 9 { 4096. } else { [171., 512., 4096.][kind % 3] };
            let mut b = super::round::brush(size, !matches!(kind, 10 | 12 | 14 | 16));
            b.stabilization = 0.07;
            b.opacity = 0.817;
            b.spacing = 17. / size;
            b.flow = match kind { 6 | 9 | 10 | 13 | 14 => 0.000017, 11 | 12 | 15 | 16 => 0.000001, _ => 0.58 };
            b.pressure_size = true;
            b.hardness = 0.68;
            if kind != 0 && kind != 6 {
                b.tip = Some(if kind >= 13 || kind < 9 && kind % 3 == 1 {
                    Texture::new(11, 17, (0..187).map(|i| pigment(i)[3]).collect()).unwrap()
                } else {
                    Texture::colored(11, 17, (0..187).map(pigment).collect()).unwrap()
                });
                b.ratio = 0.72;
                b.angle = -0.73;
            }
            b.paint_mode = match kind {
                3 => PaintMode::Color(Blend::Multiply),
                4 => PaintMode::Color(Blend::Dissolve),
                5 => PaintMode::Clear,
                7 => PaintMode::Behind,
                8 => PaintMode::Color(Blend::Screen),
                _ => PaintMode::default(),
            };
            if !matches!(kind, 3..=5 | 10 | 12 | 14 | 16) {
                b.paper = Some(Paper { depth: 0.65, stretch: 1.16 });
            }
            // Keep the original nine short-row cases. For the additional
            // cases, let both baseline and current offer at least 24 pixels.
            let mut original = Grid::blank(if kind >= 9 { 47 } else { 21 });
            for (i, p) in original.pixels.iter_mut().enumerate() { *p = pigment(i * 5); }
            let mut gold = original.clone();
            let mut fast = Painting { original: &original, current: original.clone(), immutable: true };
            fast.current.span = 67;
            let b = b.for_precision(fine);
            let mut slow = Stroke::new(b.clone(), Tool::Brush, INK, 43).scalar_reference();
            let mut pen = Stroke::new(b, Tool::Brush, INK, 43);
            assert!(pen.can_batch_layer(), "case {kind} fine={fine}");
            let (mut expected, mut actual) = (Vec::new(), Vec::new());
            let mut begin = 0;
            for end in [1, 5, 7, 14, 18] {
                if begin == 7 {
                    slow.start_segment();
                    pen.start_segment();
                }
                for &p in &path[begin..end] {
                    slow.push_into(p, &mut gold, &mut expected);
                }
                pen.push_batch_into(&path[begin..end], &mut fast, &mut actual);
                assert_eq!(actual, expected);
                if let Some(at) = gold.pixels.iter().zip(&fast.current.pixels).position(|(a,b)| a != b) {
                    panic!("case={kind} fine={fine} end={end} i={at} {:?} {:?}",
                        gold.pixels[at], fast.current.pixels[at]);
                }
                begin = end;
            }
            let (&up, rest) = path[begin..].split_last().unwrap();
            for &p in rest { slow.push_into(p, &mut gold, &mut expected); }
            slow.finish_at_into(up, &mut gold, &mut expected);
            pen.finish_batch_at_into(rest, up, &mut fast, &mut actual);
            assert_eq!(actual, expected);
            assert!(gold.pixels == fast.current.pixels, "lift case={kind} fine={fine}");
            if kind >= 13 {
                assert!(crate::tests::measurement::MASK_GROUPS.get() > 0, "no masks {kind} {fine}");
            } else if kind >= 9 {
                assert!(crate::tests::measurement::RGB_GROUPS.get() > 0, "no groups {kind} {fine}");
            }
        }
    }
}

mod throughput;
mod wide;
