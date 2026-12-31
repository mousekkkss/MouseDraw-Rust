use super::*;
use std::time::Instant;

pub(super) fn brush(size: f32, paper: bool) -> Brush {
    let mut b = Brush {
        size,
        hardness: 0.55,
        opacity: 0.62,
        spacing: 0.17,
        document_per_pixel: 20.,
        ..Brush::studio_default(Tool::Brush)
    };
    if paper {
        b.texture = Some(Texture::new(43, 61, (0u32..43*61).map(|i| {
            let (x, y) = (i % 43, i / 43);
            (19000 + ((x * 3117 + y * 4517 + x * y * 307) & 32767)) as u16
        }).collect()).unwrap());
        b.texture_angle = 0.37;
        b.texture_strength = 0.84;
        b.texture_scale = 0.88;
        b.minimum_size = 0.23;
        b.opacity = 0.52;
        b.hardness = 1.;
        b.spacing = 0.29;
    }
    b.normalized()
}

fn paint(s: &mut impl Surface, brush: &Brush, pts: &[InkPoint], mode: usize) -> Vec<Dab> {
    let mut pen = Stroke::new(brush.clone(), Tool::Brush, INK, 17)
        .round_strategy(mode == 0, mode == 1);
    if mode == 3 {
        pen = pen.scalar_reference();
    }
    let mut dabs = Vec::new();
    for &pt in &pts[..pts.len()-1] {
        pen.push_into(pt, s, &mut dabs);
    }
    pen.finish_at_into(*pts.last().unwrap(), s, &mut dabs);
    dabs
}

pub(super) fn pigment(i: usize) -> Color {
    let i = i as u32;
    let alpha = match i % 7 {
        0 => 0,
        1 => 1,
        2 => 65535,
        _ => i.wrapping_mul(9019) as u16,
    };
    [(i*71) as u16, (i*1051) as u16, (i*17) as u16, alpha]
}

#[test]
fn round_deposits_match_every_channel_on_irregular_surface_spans() {
    let mut g = Grid::blank(79);
    g.pixels.iter_mut().enumerate().for_each(|(i,p)| *p = pigment(i));
    let pts: Vec<_> = (0..23).map(|i| {
        let t = i as f32 * 0.38;
        InkPoint::new(41. + 45.9 * t.sin(), 17. + 32. * t.cos(),
            0.05 + 0.93 * (0.33*t).sin().abs(), i*4167)
    }).collect();
    for (case, sixteen) in (0..10).flat_map(|n| [(n, false), (n, true)]) {
        let mut b = brush(if case == 0 { 3.3 } else { 72.63 }, case % 2 != 0);
        b.document_per_pixel = 1.;
        b.spacing = 0.08;
        let mut start = g.clone();
        match case {
            2 | 3 => { b.flow = 0.027; b.pressure_opacity = true; }
            4 | 5 => { b.hue_jitter = 0.3; b.taper_end = 13.; b.taper_unit = TaperUnit::Pixels; }
            6 | 7 => {
                start.mask = Some((0..W*H).map(|i| pigment(i)[3]).collect());
            }
            8 => { b.opacity = 1./65535.; b.hardness = 0.; }
            9 => { b.symmetry = Symmetry::X; }
            _ => {}
        }
        let b = b.for_precision(sixteen);
        let mut expected = start.clone();
        let dabs = paint(&mut expected, &b, &pts, 3);
        for (mode, span) in [(0, 29), (1, 17), (2, 1), (2, 80)] {
            let mut grid = start.clone();
            grid.span = span;
            assert_eq!(paint(&mut grid, &b, &pts, mode), dabs);
            assert_eq!(grid.pixels, expected.pixels, "case {case}, mode {mode}, span {span}");
        }
    }
}

#[test]
fn narrow_oval_skips_empty_tile_reads_at_three_orientations() {
    // Count actual row borrows on fixed 32-pixel tiles. A noisy timing
    // threshold would be unsuitable on shared runners.
    const SIDE: u32 = 544;
    #[derive(Clone)]
    struct Meter {
        pixels: Vec<Color>,
        reads: std::cell::Cell<usize>,
    }
    impl Meter {
        fn span(x: u32, y: u32) -> std::ops::Range<usize> {
            let start = (y * SIDE + x) as usize;
            start..start + (32 - x % 32) as usize
        }
    }
    impl Surface for Meter {
        fn size(&self) -> [u32; 2] {
            [SIDE; 2]
        }
        fn row(&self, x: u32, y: u32) -> &[Color] {
            self.reads.set(self.reads.get() + 1);
            &self.pixels[Self::span(x, y)]
        }
        fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
            &mut self.pixels[Self::span(x, y)]
        }
    }
    let blank = Meter {
        pixels: vec![[0; 4]; (SIDE * SIDE) as usize],
        reads: std::cell::Cell::new(0),
    };
    let tap = [
        point(272.37, 272.61),
        InkPoint::new(272.37, 272.61, 0., 8000),
    ];
    for angle in [0., 0.71, std::f32::consts::FRAC_PI_2] {
        for high in [false, true] {
            let b = Brush {
                size: 512., ratio: 0.1, angle, pressure_size: false,
                hardness: 0.68, opacity: 0.62, flow: 0.7, contact: Contact::Legacy,
                ..Default::default()
            }.for_precision(high);
            let mut scalar = blank.clone();
            let mut fast = blank.clone();
            let expected = paint(&mut scalar, &b, &tap, 3);
            assert_eq!(expected.len(), 1);
            assert_eq!(paint(&mut fast, &b, &tap, 2), expected);
            assert!(fast.pixels == scalar.pixels);
            assert!(fast.pixels[(272 * SIDE + 272) as usize][3] > 0);
            let (reads, baseline) = (fast.reads.get(), scalar.reads.get());
            eprintln!("oval 512 angle={angle} high={high} reads={reads} scalar={baseline}");
            assert!(reads > 0 && reads * 4 < baseline);
        }
    }
}

#[test]
fn oval_crop_preserves_pressure_tilt_mask_and_smudge_diffusion() {
    let pts = [
        InkPoint::new(-1.4, 32.9, 0.11, 0),
        InkPoint { tilt_x: -0.33, tilt_y: 0.65, ..InkPoint::new(41.5, 6.3, 0.95, 8000) },
        InkPoint { tilt_x: 0.91, tilt_y: -0.28, ..InkPoint::new(80.8, 36.5, 0.74, 16000) },
        InkPoint::new(37.74, 22.8, 0.81, 24000),
        InkPoint::new(28.5, 20.4, 0., 26000),
    ];
    // Include both sides of the near-axis clipping cutoff, an almost
    // circular brush, subpixel minor radii, and oblique reflections.
    let cases = [
        (0., 0.12), (0.124, 0.03), (0.127, 0.19), (-0.68, 0.47),
        (1.57, 0.1), (1.01, 0.999), (2.56, 0.29), (-1.47, 0.02),
    ];
    for (case, (angle, ratio)) in cases.into_iter().enumerate() {
        let mut b = Brush {
            size: 77.7, angle, ratio, spacing: 0.21, contact: Contact::Legacy,
            opacity: 0.79, flow: if case == 1 { 0.003 } else { 0.73 },
            hardness: if case % 2 == 0 { 0.37 } else { 1. },
            smudge_blur: 1., drag: 0.57,
            ..Default::default()
        };
        let mut base = Grid::blank(7);
        base.pixels = (0..W * H).map(pigment).collect();
        match case {
            1 => base.mask_paint = true,
            2 => b.projection = true,
            3 => b.symmetry = Symmetry::X,
            4 => base.mask = Some((0..W * H).map(|i| pigment(i)[3]).collect()),
            5 => b.grain = 0.6,
            6 | 7 => {
                b.dual = Some(DualTip {
                    ratio: 0.16, angle: -0.61,
                    independent: (case == 7).then_some(DualStroke {
                        press: false, scatter: 0., ..Default::default()
                    }),
                    ..Default::default()
                });
            }
            _ => {}
        }
        for high in [false, true] {
            let b = b.clone().for_precision(high);
            for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
                let mut scalar = base.clone();
                let mut fast = base.clone();
                fast.span = 23;
                let mut reference = Stroke::new(b.clone(), tool, INK, 47).scalar_reference();
                let mut optimized = Stroke::new(b.clone(), tool, INK, 47);
                let (&up, down) = pts.split_last().unwrap();
                for (i, &pt) in down.iter().enumerate() {
                    assert_eq!(reference.push(pt, &mut scalar), optimized.push(pt, &mut fast));
                    assert!(scalar.pixels == fast.pixels,
                        "case {case} high={high} tool={tool:?} point={i}");
                }
                assert_eq!(reference.finish_at(up, &mut scalar), optimized.finish_at(up, &mut fast));
                assert!(scalar.pixels == fast.pixels,
                    "case {case} high={high} tool={tool:?} release");
            }
        }
    }
}

pub(super) const WIDTH: usize = 1536;
pub(super) const HEIGHT: usize = 768;
pub(super) struct Field {
    pub(super) pixels: Vec<Color>,
    pub(super) writes: usize,
}
impl Field {
    fn span(x: u32, y: u32) -> std::ops::Range<usize> {
        let x = x as usize;
        let start = y as usize * WIDTH + x;
        start..start+128-x%128
    }
}
impl Surface for Field {
    fn size(&self) -> [u32; 2] {
        [WIDTH as u32, HEIGHT as u32]
    }
    fn row(&self,x:u32,y:u32) -> &[Color] {
        &self.pixels[Self::span(x,y)]
    }
    fn row_mut(&mut self,x:u32,y:u32) -> &mut [Color] {
        self.writes += 1;
        &mut self.pixels[Self::span(x,y)]
    }
}

#[test]
fn paper_cache_wraps_without_reusing_another_world_position() {
    let mut b = brush(93., true);
    b.spacing = 0.13;
    b.stabilization = 0.;
    b.document_per_pixel = 1.;
    for sixteen in [false,true] {
    let b = b.clone().for_precision(sixteen);
    let mut grid = Field { pixels: (0..WIDTH*HEIGHT).map(pigment).collect(), writes: 0 };
    let mut check = Field { pixels: grid.pixels.clone(), writes: 0 };
    let mut pts: Vec<_> = [23.7, 1411.9, 20.1].into_iter().enumerate()
        .map(|(i,x)| InkPoint::new(x, 90.17, 0.82, i as u64 * 156000)).collect();
    pts.push(InkPoint::new(28., 98., 0., 321000));
    assert_eq!(paint(&mut grid, &b, &pts, 2), paint(&mut check, &b, &pts, 0));
    assert!(grid.pixels == check.pixels);
    assert!(grid.writes < check.writes, "sixteen={sixteen}, {} vs {}", grid.writes, check.writes);
    }
}

pub(super) fn packet_fixture() -> Vec<InkPoint> {
    (0..50).map(|i| {
        let t = i as f32 / 49.;
        let a = t * std::f32::consts::TAU;
        InkPoint::new(338. + 860. * t, 384. + 58. * a.sin() + 12.6 * (2. * a).cos(),
            0.12 + 0.76 * (0.5 * a).sin(), i * 4167)
    }).collect()
}

#[test]
fn hard_round_edges_use_the_same_segment_length_across_math_libraries() {
    // Narrowing the squared distance before sqrt changes the alpha of
    // pixel (8, 8) from 21849 to 21850, even with no pressure dynamics.
    let points = [point(0., 0.), InkPoint::new(20., 7.1, 1., 4167)];
    for high in [false, true] {
        let brush = Brush {
            size: 10.,
            stabilization: 0.,
            pressure_size: false,
            ..Brush::studio_default(Tool::Brush)
        }.for_precision(high);
        let mut grid = Grid::blank(13);
        run(&mut grid, Tool::Brush, brush, &points);
        assert_eq!(grid.at(8, 8)[3], 21849);
    }
}

#[test]
fn wide_contours_keep_the_full_scalar_fringe_on_clipped_and_reversing_segments() {
    let points: Vec<_> = [
        (-51.3, 5.2, 0.87), (15.7, 0.49, 1.), (15.7, 0.5, 0.18),
        (126.6, 51.5, 0.95), (23.3, 40.2, 0.36), (40.2, 28.9, 0.91),
        (36.2, -54.4, 0.41), (-1.6, 35., 0.55), (39.77, -28., 0.),
    ].into_iter().enumerate().map(|(i, (x, y, p))| InkPoint::new(x, y, p, i as u64*4167)).collect();
    for (size, hardness, opacity) in [(86., 1., 1.), (137., 0.995, 0.64), (248., 1., 0.4)] {
        let b = Brush { size, hardness, opacity, stabilization: 0., ..Brush::studio_default(Tool::Brush) };
        assert!(b.continuous(Tool::Brush));
        for high in [false, true] {
            let b = b.clone().for_precision(high);
            for case in 0..4 {
                let mut reference = Grid::blank(79);
                reference.pixels.iter_mut().enumerate().for_each(|(i,p)| *p = pigment(i));
                match case {
                    1 => reference.mask = Some((0..W*H).map(|i| pigment(i)[3]).collect()),
                    2 => reference.locked = true,
                    3 => reference.mask_paint = true,
                    _ => {}
                }
                let mut fast = reference.clone();
                fast.span = 13;
                let mut a = Stroke::new(b.clone(), Tool::Brush, INK, 17).scalar_reference();
                let mut z = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                for &point in &points[..points.len()-1] {
                    a.push_into(point, &mut reference, &mut Vec::new());
                    z.push_into(point, &mut fast, &mut Vec::new());
                    assert_eq!(fast.pixels, reference.pixels);
                }
                a.finish_at_into(*points.last().unwrap(), &mut reference, &mut Vec::new());
                z.finish_at_into(*points.last().unwrap(), &mut fast, &mut Vec::new());
                assert_eq!(fast.pixels, reference.pixels);
            }
        }
    }
}

#[test]
#[ignore = "release CPU raster timing with a scalar reference"]
fn synthetic_wide_contours() {
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    let points = packet_fixture();
    for (size, opacity) in [(256., 1.), (512., 1.), (1024., 1.), (512., 0.6)] {
        let brush = Brush { size, opacity, ..Brush::studio_default(Tool::Brush) }.for_precision(true);
        assert!(brush.continuous(Tool::Brush));
        let mut reference = Field { pixels: base.clone(), writes: 0 };
        let dabs = paint(&mut reference, &brush, &points, 3);
        let mut field = Field { pixels: base.clone(), writes: 0 };
        let mut samples = Vec::new();
        for cycle in 0..23 {
            field.pixels.copy_from_slice(&base);
            field.writes = 0;
            let now = Instant::now();
            let actual = paint(&mut field, &brush, &points, 2);
            let ns = now.elapsed().as_nanos();
            assert_eq!(actual, dabs);
            assert!(field.pixels == reference.pixels);
            if cycle > 1 { samples.push(ns); }
        }
        samples.sort_unstable();
        println!("measurement wide_contours size={size} opacity={opacity} writes={} p50_ns={} p95_ns={}",
            field.writes, samples[10], samples[19]);
    }
}

fn packet_paint(s: &mut impl Surface, brush: &Brush, pts: &[InkPoint]) -> Vec<Dab> {
    let mut pen = Stroke::new(brush.clone(), Tool::Brush, INK, 17);
    assert!(pen.can_batch());
    let (&up, points) = pts.split_last().unwrap();
    let mut dabs = Vec::new();
    pen.push_batch_into(points, s, &mut dabs);
    pen.finish_at_into(up, s, &mut dabs);
    dabs
}

#[test]
fn wide_packet_writes_fewer_rows_and_matches_every_byte_of_the_original_walker() {
    let pts = packet_fixture();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    for (size, texture) in [(512., false), (640., true)] {
        for high in [false, true] {
            let b = brush(size, texture).for_precision(high);
            let mut prior = Field { pixels: base.clone(), writes: 0 };
            let expected = paint(&mut prior, &b, &pts, 2);
            let mut fast = Field { pixels: base.clone(), writes: 0 };
            assert_eq!(packet_paint(&mut fast, &b, &pts), expected);
            if let Some((i,(a,z))) = prior.pixels.iter().zip(&fast.pixels)
                .enumerate().find(|(_, (a,z))| a != z)
            {
                panic!("{size} high={high} at ({},{}) prior={a:?} fast={z:?}", i%WIDTH, i/WIDTH);
            }
            eprintln!("packet size={size} high={high} rows={} prior={}", fast.writes, prior.writes);
            assert!(fast.writes > 0 && fast.writes < prior.writes);
        }
    }
}

#[test]
fn batched_density_retains_low_flow_and_the_exact_confirmed_prefix_across_lifts() {
    let mut pts: Vec<_> = (0..72).map(|i| {
        let x = if i % 2 == 0 { -21.25 } else { 107.125 };
        InkPoint::new(x, 16.07 + (i % 9) as f32, 0.21 + (i%5) as f32 * 0.181, i*4167)
    }).collect();
    pts[24] = pts[23];
    pts[53].x = f32::NAN;
    for high in [false, true] {
        for (texture,flow) in [(true, 0.0004), (false, 0.29)] {
            let mut b = brush(192., texture);
            b.pressure_opacity = true;
            b.flow = flow;
            b.stabilization = 0.;
            b.spacing = 0.24;
            let b = b.for_precision(high);
            let mut prior = Grid::blank(11);
            prior.pixels = (0..W*H).map(pigment).collect();
            prior.mask = Some((0..W*H).map(|i|pigment(i)[3]).collect());
            let mut fast = prior.clone();
            fast.span = 31;
            let mut serial = Stroke::new(b.clone(), Tool::Brush, INK, 41).scalar_reference();
            let mut grouped = Stroke::new(b, Tool::Brush, INK, 41);
            assert!(grouped.can_batch());
            let (mut a,mut z) = (vec![], vec![]);
            let mut start = 0;
            for stop in [1, 9, 10, 61, 70, 72] {
                if start == 9 { serial.start_segment(); grouped.start_segment(); }
                for &p in &pts[start..stop] {
                    serial.push_into(p, &mut prior, &mut a);
                }
                if stop-start == 1 {
                    grouped.push_into(pts[start], &mut fast, &mut z);
                } else {
                    grouped.push_batch_into(&pts[start..stop], &mut fast, &mut z);
                }
                assert_eq!(a,z);
                assert!(prior.pixels == fast.pixels, "high={high} paper={texture} end={stop}");
                start = stop;
            }
            let up = InkPoint::new(16., 17., 0., 310000);
            assert_eq!(serial.finish_at(up, &mut prior), grouped.finish_at(up, &mut fast));
            assert!(prior.pixels == fast.pixels);
        }
    }
}

#[test]
fn batch_gate_keeps_geometric_live_and_dynamic_paths_unmodified() {
    let dry = brush(640., true);
    for case in 0..9 {
        let mut b = dry.clone();
        let mut tool = Tool::Brush;
        match case {
            0 => b.wetness = 0.03,
            1 => b.symmetry = Symmetry::X,
            2 => { b.flat_deposit = true; b.pressure_opacity = true; }
            3 => b.controls.closed_fill = true,
            4 => b.hue_jitter = 0.002,
            5 => b.taper_end = 18.,
            6 => b.paper = Some(Paper::default()),
            7 => tool = Tool::Smudge,
            _ => tool = Tool::Eraser,
        }
        assert!(!Stroke::new(b, tool, INK, 1).can_batch(), "case {case}");
    }
}

fn terminal_paint(s: &mut impl Surface, brush: &Brush, pts: &[InkPoint]) -> Vec<Dab> {
    let pen = Stroke::new(brush.clone(), Tool::Brush, INK, 17);
    assert!(pen.can_batch());
    let (&up, points) = pts.split_last().unwrap();
    let mut dabs = Vec::new();
    pen.finish_batch_at_into(points, up, s, &mut dabs);
    dabs
}

#[test]
fn a_whole_terminal_run_needs_no_deposit_pages() {
    let pts = [
        InkPoint::new(-10., 13., 1., 100),
        InkPoint::new(24., 18., 0.65, 4300),
        InkPoint::new(72., 17., 0.85, 8500),
        InkPoint::new(94., 18., 0., 12700),
    ];
    for high in [false, true] {
        let mut b = brush(192., true);
        b.pressure_size = false;
        b.spacing = 0.15;
        b.stabilization = 0.;
        let b = b.for_precision(high);
        let mut expected = Grid::blank(19);
        let dabs = packet_paint(&mut expected, &b, &pts);
        assert!((2..=64).contains(&dabs.len()));
        assert!(expected.pixels.iter().any(|p| p[3] > 0));
        let mut consumed = Grid::blank(31);
        assert_eq!(terminal_paint(&mut consumed, &b, &pts), dabs);
        assert_eq!(consumed.pixels, expected.pixels);
        for terminal in [false, true] {
            let mut actual = Grid::blank(37);
            let mut raster = crate::raster::Raster::default();
            raster.packet(&mut actual, &b, INK, 17, &dabs, terminal);
            assert_eq!(raster.deposit_pages() == 0, terminal);
            assert_eq!(actual.pixels, expected.pixels);
        }
    }
}

#[test]
fn terminal_packets_preserve_prefixes_real_and_synthetic_release_and_low_flow() {
    let mut pts: Vec<_> = (0..38).map(|i| {
        let x = if i % 2 == 0 { -8.25 } else { 89.5 };
        InkPoint::new(x, 10.37 + (i % 9) as f32, 0.21 + (i%5) as f32 * 0.181, i*4167)
    }).collect();
    pts[5] = pts[4];
    pts[12].x = f32::NAN;
    let up = InkPoint::new(2.23, 20.42, 0., 173000);
    for high in [false, true] {
        for (prefix, texture, lift) in [
            (0, false, up),
            (0, true, InkPoint { pressure: 0.73, ..up }),
            (1, true, *pts.last().unwrap()),
            (10, false, up),
            (31, true, up),
            (31, false, InkPoint { x: f32::NAN, ..up }),
        ] {
            let mut b = brush(176., texture);
            b.flow = if texture { 0.0004 } else { 0.28 };
            b.pressure_opacity = true;
            b.spacing = 0.19;
            b.stabilization = 0.;
            b.document_per_pixel = 1.;
            let b = b.for_precision(high);
            let mut prior = Grid::blank(17);
            prior.pixels = (0..W*H).map(pigment).collect();
            if prefix != 1 {
                prior.mask = Some((0..W*H).map(|i|pigment(i)[3]).collect());
            }
            let mut fast = prior.clone();
            fast.span = 36;
            let mut a = Stroke::new(b.clone(), Tool::Brush, INK, 17);
            let mut z = Stroke::new(b, Tool::Brush, INK, 17);
            assert!(z.can_batch());
            let (mut first, mut second) = (Vec::new(), Vec::new());
            for &p in &pts[..prefix] {
                a.push_into(p, &mut prior, &mut first);
                z.push_into(p, &mut fast, &mut second);
            }
            a.push_batch_into(&pts[prefix..], &mut prior, &mut first);
            let tail = a.finish_at_into(lift, &mut prior, &mut first);
            assert_eq!(z.finish_batch_at_into(&pts[prefix..], lift, &mut fast, &mut second), tail);
            if prefix == 0 { assert!(second.len() > 64); }
            assert_eq!(first, second);
            assert!(prior.pixels == fast.pixels, "high={high} paper={texture} prefix={prefix}");
        }
    }
}

#[test]
#[ignore = "paired sealed stroke timing, release only, synthetic fields"]
fn paired_terminal_packet_benchmark() {
    let pts = packet_fixture();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    let mut g = Field { pixels: base.clone(), writes: 0 };
    for (size, texture) in [(512., false), (640., true)] {
        for high in [false, true] {
            let b = brush(size, texture).for_precision(high);
            let mut gold = Field { pixels: base.clone(), writes: 0 };
            let expected = packet_paint(&mut gold, &b, &pts);
            let mut series = [Vec::new(), Vec::new()];
            for cycle in 0..13 {
                for index in [cycle%2, 1-cycle%2] {
                    g.pixels.copy_from_slice(&base);
                    let clock = Instant::now();
                    let dabs = if index == 0 { packet_paint(&mut g, &b, &pts) }
                        else { terminal_paint(&mut g, &b, &pts) };
                    let ns = clock.elapsed().as_nanos();
                    assert_eq!(dabs, expected);
                    assert!(g.pixels == gold.pixels);
                    if cycle > 1 { series[index].push(ns); }
                }
            }
            for ns in &mut series { ns.sort_unstable(); }
            println!("terminal size={size} high={high} packet_p50_ns={} terminal_p50_ns={} packet_p95_ns={} terminal_p95_ns={}",
                series[0][5],series[1][5],series[0][10],series[1][10]);
        }
    }
}

#[test]
#[ignore = "paired packet timing, release only, synthetic fields"]
fn paired_packet_raster_benchmark() {
    let pts = packet_fixture();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    let mut g = Field { pixels: base.clone(), writes: 0 };
    for (size, texture) in [(512., false), (640., true)] {
        for high in [false, true] {
            let b = brush(size, texture).for_precision(high);
            let mut gold = Field { pixels: base.clone(), writes: 0 };
            let expected = paint(&mut gold,&b,&pts,2);
            let mut series = [Vec::new(),Vec::new()];
            for cycle in 0..13 {
                for index in [cycle%2, 1-cycle%2] {
                    g.pixels.copy_from_slice(&base);
                    let clock = Instant::now();
                    let dabs = if index == 0 { paint(&mut g,&b,&pts,2) }
                        else { packet_paint(&mut g,&b,&pts) };
                    let ns = clock.elapsed().as_nanos();
                    assert_eq!(dabs,expected);
                    assert!(g.pixels==gold.pixels);
                    if cycle > 1 { series[index].push(ns); }
                }
            }
            for ns in &mut series { ns.sort_unstable(); }
            println!("packet size={size} high={high} prior_p50_ns={} packet_p50_ns={} prior_p95_ns={} packet_p95_ns={}",
                series[0][5],series[1][5],series[0][10],series[1][10]);
        }
    }
}

#[test]
#[ignore = "manual release comparison, synthetic raster only"]
fn paired_round_benchmark() {
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    let pts: Vec<_> = (0..50).map(|i| {
        let t = i as f32 / 49.;
        let a = t * std::f32::consts::TAU;
        InkPoint::new(338.+860.*t, 384.+58.*a.sin()+12.6*(2.*a).cos(),
            0.12+0.76*(0.5*a).sin(), i*4167)
    }).collect();
    for (size, texture) in [(256.,false),(512.,false),(640.,true),(320.,true)] {
        let mut b = brush(size,texture);
        if size == 320. { b.spacing = 0.075; }
        let mut expected = Field { pixels: base.clone(), writes: 0 };
        let dabs = paint(&mut expected, &b, &pts, 3);
        let mut times: [Vec<u64>; 3] = Default::default();
        let mut writes = [0; 3];
        let mut grid = Field { pixels: base.clone(), writes: 0 };
        for round in 0..13 {
            for index in 0..3 {
                let mode = (round + index) % 3;
                if mode == 1 && !texture { continue; }
                grid.writes = 0;
                grid.pixels.copy_from_slice(&base);
                let start = Instant::now();
                let actual = paint(&mut grid, &b, &pts, mode);
                let ns = start.elapsed().as_nanos() as u64;
                assert_eq!(actual, dabs);
                assert!(grid.pixels == expected.pixels);
                if round != 0 { times[mode].push(ns); }
                writes[mode] = grid.writes;
            }
        }
        assert!(writes[2] < writes[0], "coverage fast path was not used for {size}");
        for (mode, ns) in times.iter_mut().enumerate() {
            if ns.is_empty() { continue; }
            ns.sort_unstable();
            let name = ["prior", "direct", "current"][mode];
            println!("round {size} {texture} {name} {} {} {} {} {} {}",
                ns.len(), ns[5], ns[11], writes[mode], dabs.len(), WIDTH*HEIGHT);
        }
    }
}
