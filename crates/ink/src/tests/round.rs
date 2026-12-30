use super::*;
use std::time::Instant;

fn brush(size: f32, paper: bool) -> Brush {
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

fn pigment(i: usize) -> Color {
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

const WIDTH: usize = 1536;
const HEIGHT: usize = 768;
struct Field {
    pixels: Vec<Color>,
    writes: usize,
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
