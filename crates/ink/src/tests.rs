use crate::*;

mod contracts;
mod contact;
mod deposition;
mod wet_edges;
mod drivers;
mod second;
mod recipes;
mod ribbon;
mod closed;
mod profiles;
mod paper_motion;
mod paper_overlay;
mod tip_grain;
mod mirrored;
mod mirror_jitter;
mod pigment_jitter;
mod contact_wash;
mod sector;
mod gaps;
mod round;
mod coverage;
pub(crate) mod measurement;
mod transport;
mod modes;
mod replay;
mod response;
mod sampling;
mod pull;
mod smudge;

const W: usize = 83;
const H: usize = 43;
const INK: Color = [0x1234, 0x5678, 0xabcd, 65535];

#[derive(Clone)]
struct Grid {
    pixels: Vec<Color>,
    mask: Option<Vec<u16>>,
    span: usize,
    writes: usize,
    locked: bool,
    mask_paint: bool,
}

impl Grid {
    fn blank(span: usize) -> Self {
        Self {
            pixels: vec![[0; 4]; W * H],
            mask: None,
            span,
            writes: 0,
            locked: false,
            mask_paint: false,
        }
    }

    fn at(&self, x: usize, y: usize) -> Color {
        self.pixels[y * W + x]
    }

    fn range(x: u32, y: u32, span: usize) -> std::ops::Range<usize> {
        let (x, y) = (x as usize, y as usize);
        assert!(x < W && y < H);
        let start = y * W + x;
        start..start + (W - x).min(span - x % span)
    }
}

impl Surface for Grid {
    fn size(&self) -> [u32; 2] {
        [W as u32, H as u32]
    }

    fn row(&self, x: u32, y: u32) -> &[Color] {
        &self.pixels[Self::range(x, y, self.span)]
    }

    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        self.writes += 1;
        &mut self.pixels[Self::range(x, y, self.span)]
    }

    fn mask(&self, x: u32, y: u32) -> Option<&[u16]> {
        self.mask.as_ref().map(|v| &v[Self::range(x, y, 13)])
    }

    fn unmasked_layer(&self) -> bool { self.mask.is_none() && !self.mask_paint && !self.locked }
    fn alpha_lock(&self) -> bool {
        self.locked
    }

    fn mask_paint(&self) -> bool {
        self.mask_paint
    }
}

fn point(x: f32, y: f32) -> InkPoint {
    InkPoint::new(x, y, 1.0, 0)
}

fn run(grid: &mut Grid, tool: Tool, brush: Brush, points: &[InkPoint]) -> Vec<Dab> {
    let mut stroke = Stroke::new(brush, tool, INK, 17);
    let mut output = Vec::new();
    for p in points {
        stroke.push_into(*p, grid, &mut output);
    }
    output.extend(stroke.finish(grid));
    output
}

#[test]
fn single_tap_retains_sub_byte_alpha_and_does_not_repeat() {
    let mut grid = Grid::blank(7);
    let p = point(17.5, 16.5);
    let release = InkPoint::new(17.5, 16.5, 0.0, 8_000);
    let brush = Brush {
        flow: 0.001,
        ..Brush::default()
    };
    let dabs = run(&mut grid, Tool::Brush, brush, &[p, p, release]);
    assert_eq!(dabs.len(), 1);
    assert_eq!(grid.at(17, 16), [INK[0], INK[1], INK[2], 66]);
}

#[test]
fn spacing_survives_new_packets_and_release_caps_a_short_segment() {
    let mut a = Grid::blank(11);
    let mut b = Grid::blank(W);
    let brush = Brush {
        size: 10.0,
        spacing: 0.5,
        ..Brush::default()
    };
    let from = point(1.5, 12.5);
    let end = point(20.5, 12.5);
    let points = [from, point(3.5, 12.5), point(13.5, 12.5), end];
    let packed = run(&mut a, Tool::Brush, brush.clone(), &points);
    let single = run(&mut b, Tool::Brush, brush, &[from, end]);
    assert_eq!(packed, single);
    assert_eq!(packed.len(), 5);
    assert_eq!(packed.last().unwrap().x, end.x);
    assert_eq!(a.pixels, b.pixels);
}

#[test]
fn pressure_and_angle_follow_the_short_arc() {
    let mut grid = Grid::blank(9);
    let brush = Brush {
        size: 20.0,
        minimum_size: 0.0,
        spacing: 0.5,
        follow_azimuth: true,
        pressure_opacity: true,
        ..Brush::default()
    };
    let mut a = InkPoint::new(7.0, 17.0, 0.5, 20);
    let mut b = InkPoint::new(17.0, 17.0, 1.0, 80);
    a.azimuth = 355_f32.to_radians();
    b.azimuth = 5_f32.to_radians();
    let dabs = run(&mut grid, Tool::Brush, brush, &[a, b]);
    assert_eq!(dabs[0].radius, 5.0);
    assert_eq!(dabs[1].radius, 7.5);
    assert_eq!(dabs[1].opacity, 0.75);
    assert!((dabs[1].angle.cos() - 1.0).abs() < 1e-5);
    assert_eq!(dabs.last().unwrap().radius, 10.0);
}

#[test]
fn mask_and_stroke_opacity_apply_once_even_with_overlap() {
    let mut grid = Grid::blank(7);
    let mut selection = vec![32768; W * H];
    selection[20 * W + 41] = 0;
    grid.mask = Some(selection);
    let brush = Brush {
        opacity: 0.5,
        ..Brush::default()
    };
    let (a, b) = (point(6.5, 20.5), point(70.5, 20.5));
    run(&mut grid, Tool::Brush, brush, &[a, b, a, b, a]);
    assert_eq!(grid.at(40, 20)[3], 16384);
    assert_eq!(grid.at(41, 20), [0; 4]);
    assert_eq!(grid.at(42, 20)[3], 16384);
}

#[test]
fn transparent_eraser_and_selection_holes_do_not_dirty_rows() {
    let mut grid = Grid::blank(5);
    let points = [point(-1.0, 10.0), point(85.0, 40.0)];
    grid.pixels.fill([23, 1, 42, 0]);
    run(&mut grid, Tool::Eraser, Brush::default(), &points);
    grid.mask = Some(vec![0; W * H]);
    run(&mut grid, Tool::Brush, Brush::default(), &points);
    assert_eq!(grid.writes, 0);
    assert!(grid.pixels.iter().all(|p| *p == [23, 1, 42, 0]));
}

#[test]
fn alpha_lock_and_erase_preserve_unrelated_16_bit_channels() {
    let mut grid = Grid::blank(5);
    let tap = [point(7.5, 7.5)];
    grid.locked = true;
    grid.pixels[7 * W + 7] = [1, 2, 3, 1337];
    run(&mut grid, Tool::Brush, Brush::default(), &tap);
    run(&mut grid, Tool::Eraser, Brush::default(), &tap);
    assert_eq!(grid.at(7, 7), [INK[0], INK[1], INK[2], 1337]);
    assert_eq!(grid.at(7, 8), [0; 4]);
    grid.locked = false;
    run(&mut grid, Tool::Eraser, Brush::default(), &tap);
    assert_eq!(grid.at(7, 7), [0; 4]);
}

#[test]
fn dragging_a_stamp_never_samples_the_unfinished_stamp() {
    let mut grid = Grid::blank(3);
    for y in 0..H {
        for x in 0..W {
            grid.pixels[y * W + x] = [x as u16 * 500, y as u16, 2457, 65535];
        }
    }
    let brush = Brush {
        size: 12.0,
        spacing: 0.25,
        smudge_strength: 1.0,
        hardness: 1.0,
        ..Brush::default()
    };
    let from = point(19.5, 21.5);
    let end = point(22.5, 21.5);
    run(&mut grid, Tool::Smudge, brush, &[from, end]);
    // 3px at 500 levels per pixel, with 83% transported from the same
    // pre-stamp image. The second destination must not sample the first.
    assert_eq!(grid.at(22, 21), [9755, 21, 2457, 65535]);
    assert_eq!(grid.at(25, 21), [11255, 21, 2457, 65535]);
}

#[test]
fn oblique_strokes_match_on_differently_partitioned_surfaces() {
    let mut a = Grid::blank(1);
    let mut b = Grid::blank(W);
    let points = [
        point(-5.0, -4.0),
        point(79.25, 32.75),
        point(3.4, 39.85),
        point(90.0, -3.25),
    ];
    for tool in [Tool::Brush, Tool::Smudge, Tool::Eraser] {
        let brush = Brush {
            size: 16.8,
            hardness: 0.42,
            ratio: 0.61,
            angle: 0.87,
            opacity: 0.713,
            flow: 0.78,
            ..Brush::default()
        };
        run(&mut a, tool, brush.clone(), &points);
        run(&mut b, tool, brush, &points);
        assert_eq!(a.pixels, b.pixels);
    }
}

#[test]
fn preview_queries_have_no_effect_on_final_pixels() {
    let mut a = Grid::blank(W);
    let mut b = Grid::blank(3);
    let brush = Brush {
        stabilization: 0.83,
        ..Brush::default()
    };
    let points = [
        InkPoint::new(2.0, 12.0, 0.3, 1000),
        InkPoint::new(12.0, 12.0, 0.6, 6000),
        InkPoint::new(14.0, 30.0, 0.8, 8000),
    ];
    let mut pen = Stroke::new(brush.clone(), Tool::Brush, INK, 17);
    let mut dabs = Vec::new();
    assert_eq!(pen.seed(), 17);
    for p in points {
        dabs.extend(pen.push(p, &mut a));
        let prediction = pen.predict(5000);
        assert_eq!(prediction, pen.predict(5000));
    }
    assert!(pen.predict(5000).unwrap().y > 30.0);
    dabs.extend(pen.finish(&mut a));
    assert_eq!(dabs.last().unwrap().y, 30.0);
    assert_eq!(dabs, run(&mut b, Tool::Brush, brush, &points));
    assert_eq!(a.pixels, b.pixels);
}

#[test]
fn invalid_points_do_not_corrupt_following_contacts() {
    let mut grid = Grid::blank(13);
    let points = [
        point(f32::NAN, 1.0),
        point(1.0, f32::INFINITY),
        point(6.5, 8.5),
    ];
    let dabs = run(&mut grid, Tool::Brush, Brush::default(), &points);
    assert_eq!(dabs.len(), 1);
    assert_eq!(grid.at(6, 8), INK);
}
