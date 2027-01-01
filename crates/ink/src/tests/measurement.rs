//! Synthetic comparisons. The switches exist only in the ink unit-test
//! binary and never change a real stroke or an application build.
use super::*;
use super::round::{Field, HEIGHT, WIDTH, brush, packet_fixture, pigment};
use std::cell::Cell;
use std::time::Instant;

mod packets;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kernel {
    Current,
    FillTail,
    TrialRepeat,
    AllPickups,
    OriginalMaterial,
    OriginalImage,
    UncachedDirectImage,
    SplitImageSpans,
    ScalarPacketCore,
    SerialScatter,
    SerialWet,
    TinyWetBudget,
}

thread_local! {
    static PREVIOUS: Cell<Kernel> = const { Cell::new(Kernel::Current) };
}

pub(crate) fn fill_terminal_cache() -> bool {
    PREVIOUS.get() == Kernel::FillTail
}

pub(crate) fn trial_repeat() -> bool {
    PREVIOUS.get() == Kernel::TrialRepeat
}

pub(crate) fn original_pickup() -> bool {
    PREVIOUS.get() == Kernel::AllPickups
}

pub(crate) fn original_material() -> bool {
    PREVIOUS.get() == Kernel::OriginalMaterial
}

pub(crate) fn original_image() -> bool {
    PREVIOUS.get() == Kernel::OriginalImage
}

pub(crate) fn split_image_spans() -> bool {
    PREVIOUS.get() == Kernel::SplitImageSpans
}

pub(crate) fn scalar_packet_core() -> bool {
    PREVIOUS.get() == Kernel::ScalarPacketCore
}

pub(crate) fn serial_scatter() -> bool {
    PREVIOUS.get() == Kernel::SerialScatter
}

pub(crate) fn serial_wet() -> bool {
    PREVIOUS.get() == Kernel::SerialWet
}

pub(crate) fn tiny_wet_budget() -> bool {
    PREVIOUS.get() == Kernel::TinyWetBudget
}

fn with_kernel<T>(mode: Kernel, run: impl FnOnce() -> T) -> T {
    struct Restore(Kernel);
    impl Drop for Restore {
        fn drop(&mut self) { PREVIOUS.set(self.0); }
    }
    let _restore = Restore(PREVIOUS.replace(mode));
    run()
}

fn field(pixels: Vec<Color>) -> Field {
    Field { pixels, writes: 0 }
}

fn pair(label: &str, modes: [Kernel; 2], base: &[Color],
    sample: impl Fn(&mut Field) -> (Vec<Dab>, u128))
{
    let mut expected = field(base.to_vec());
    let mut output = field(base.to_vec());
    let gold = with_kernel(modes[0], || sample(&mut expected).0);
    assert!(!gold.is_empty());
    let mut series = [Vec::new(), Vec::new()];
    for cycle in 0..13 {
        for index in [cycle%2, 1-cycle%2] {
            output.pixels.copy_from_slice(base);
            output.writes = 0;
            let mode = modes[index];
            let (dabs, elapsed) = with_kernel(mode, || sample(&mut output));
            assert_eq!(dabs, gold, "{label} cycle={cycle}");
            if let Some((i,(a,b))) = output.pixels.iter().zip(&expected.pixels)
                .enumerate().find(|(_, (a,b))| a != b)
            {
                panic!("{label} at ({},{}) got {a:?} expected {b:?}", i%WIDTH, i/WIDTH);
            }
            if cycle >= 2 { series[index].push(elapsed); }
        }
    }
    for times in &mut series { times.sort_unstable(); }
    println!("measurement {label} repetitions=11 prior_p50_ns={} current_p50_ns={} prior_p95_ns={} current_p95_ns={} dabs={} pixels={}",
        series[0][5], series[1][5], series[0][10], series[1][10], gold.len(), base.len());
}

#[test]
fn terminal_projection_reuses_a_confirmed_prefix_without_growing_the_row_cache() {
    let pts = packet_fixture();
    let (&up, points) = pts.split_last().unwrap();
    for high in [false, true] {
        let b = brush(640., true).for_precision(high);
        let mut sampler = PreviewSampler::new(b.clone(), Tool::Brush, INK, 17, [WIDTH as u32, HEIGHT as u32]);
        let mut dabs = Vec::new();
        for &p in points { sampler.push_into(p, &mut dabs); }
        sampler.finish_at_into(up, &mut dabs);
        assert!((4..=64).contains(&dabs.len()));
        let draw = || {
            let mut layer = field((0..WIDTH * HEIGHT).map(pigment).collect());
            let mut raster = crate::raster::Raster::default();
            raster.packet(&mut layer, &b, INK, 17, &dabs[..2], false);
            let before = raster.paper_rows();
            raster.packet(&mut layer, &b, INK, 17, &dabs[2..], true);
            (layer.pixels, before, raster.paper_rows())
        };
        let (expected, prefix, filled) = with_kernel(Kernel::FillTail, draw);
        let (actual, before, after) = draw();
        assert!(prefix > 0 && filled > prefix);
        assert_eq!(prefix, before);
        assert_eq!(before, after);
        assert!(actual == expected);
    }
}

#[test]
#[ignore = "paired terminal material timing on a committed prefix, release only"]
fn paired_paper_tail() {
    let pts = packet_fixture();
    let (&up, points) = pts.split_last().unwrap();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    for high in [false, true] {
        let b = brush(640., true).for_precision(high);
        for prefix in [1, 18, 31] {
            let name = format!("paper_tail size=640 high={high} prefix={prefix}");
            pair(&name, [Kernel::FillTail, Kernel::Current], &base, |g| {
                let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                let mut dabs = Vec::new();
                assert!(pen.can_batch());
                pen.push_batch_into(&points[..prefix], g, &mut dabs);
                let clock = Instant::now();
                pen.finish_batch_at_into(&points[prefix..], up, g, &mut dabs);
                (dabs, clock.elapsed().as_nanos())
            });
        }
    }
}

#[test]
fn fractional_paper_samples_are_bit_identical_through_wrap_and_reduction() {
    for (w,h) in [(1, 19), (23, 1), (43, 61), (7, 128), (128, 128), (4095, 3)] {
        let plane = Texture::new(w, h, (0..w*h).map(|i| {
            i.wrapping_mul(314213).wrapping_add(7821) as u16
        }).collect()).unwrap();
        for scale in [1., 0.49, 0.12] {
            let view = plane.view(scale);
            let fast = with_kernel(Kernel::TrialRepeat, || view.repeat_mode(false));
            let previous = view.repeat_mode(true);
            if scale == 1. && (w, h) == (43, 61) {
                assert!(matches!(view.repeat_mode(false), crate::texture::Address::Repeat));
                assert!(matches!(fast, crate::texture::Address::RepeatBy(_)));
            }
            for x in [-1e10, -191.25, -1., -0.5, -0.0001, 0., 0.6875, 1., 19673.32, 1e10] {
                for y in [-2.73, -1., -0.03125, 0., 0.2, 1., 49.63] {
                    assert_eq!(view.sample(x, y, fast).to_bits(), view.sample(x, y, previous).to_bits(),
                        "size={w}x{h}, scale={scale}, coordinate=({x},{y})");
                }
            }
        }
    }
}

#[test]
fn odd_repeat_matches_the_original_divisions_on_a_clipped_reversal() {
    let path: Vec<_> = (0..26).map(|i| {
        let t = i as f32 * 0.24;
        InkPoint::new(41. + 48. * t.sin(), 21. + 20. * t.cos(), 0.6 + 0.31*t.sin(), i*4167)
    }).collect();
    for high in [false, true] {
        for mode in [None, Some(PaperMapping::Warp)] {
            let mut b = brush(97., true).for_precision(high);
            b.texture_angle = 2.089;
            b.texture_scale = 0.7;
            if let Some(mapping) = mode {
                b.paper = Some(Paper { depth: 0.58, stretch: 1.37 });
                b.controls.paper_motion = Some(PaperMotion {
                    mapping, relative: true, angle: 0.78, offset: 0.44, ..Default::default()
                });
            }
            let paint = |span| {
                let mut g = Grid::blank(span);
                g.pixels = (0..W*H).map(pigment).collect();
                let trace = run(&mut g, Tool::Brush, b.clone(), &path);
                (g.pixels, trace)
            };
            let prior = paint(13);
            assert_eq!(prior, with_kernel(Kernel::TrialRepeat, || paint(31)));
        }
    }
}

#[test]
#[ignore = "paired paper address timing on the same trajectory, release only"]
fn paired_repeat_axis() {
    let pts = packet_fixture();
    let (&up, points) = pts.split_last().unwrap();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    for high in [false, true] {
        for prefix in [0, 18] {
            let b = brush(640., true).for_precision(high);
            let name = format!("repeat_axis size=640 high={high} prefix={prefix}");
            // The second column of this experiment is the reciprocal
            // candidate. Production uses the first column's remainder.
            pair(&name, [Kernel::Current, Kernel::TrialRepeat], &base, |g| {
                let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                let mut dabs = Vec::new();
                assert!(pen.can_batch());
                pen.push_batch_into(&points[..prefix], g, &mut dabs);
                let clock = Instant::now();
                pen.finish_batch_at_into(&points[prefix..], up, g, &mut dabs);
                (dabs, clock.elapsed().as_nanos())
            });
        }
    }
}

fn drag(layer: &mut impl Surface, b: &Brush, points: &[InkPoint], scalar: bool) -> Vec<Dab> {
    let mut stroke = Stroke::new(b.clone(), Tool::Smudge, INK, 373);
    if scalar { stroke = stroke.scalar_reference(); }
    let mut dabs = Vec::new();
    let (&up, pts) = points.split_last().unwrap();
    for &p in pts { stroke.push_into(p, layer, &mut dabs); }
    stroke.finish_at_into(up, layer, &mut dabs);
    dabs
}

#[test]
fn skipping_uniform_transport_preserves_every_channel_at_turns_and_clamped_edges() {
    let path = [
        InkPoint::new(-3.75, 1.15, 0.89, 1000),
        InkPoint::new(18.15, 20.37, 0.32, 5000),
        InkPoint::new(47.625, 21.25, 0.98, 9250),
        InkPoint::new(81.75, 43.125, 0.42, 13250),
        InkPoint::new(37.45, 19.375, 0.81, 17100),
        InkPoint::new(1.875, -2.15, 0., 21250),
    ];
    for high in [false, true] {
        let b = Brush { size: 23., ..Brush::studio_default(Tool::Smudge) }.for_precision(high);
        for case in 0..7 {
            let mut input = Grid::blank(7);
            for (i, px) in input.pixels.iter_mut().enumerate() {
                let [r,g,b,_] = pigment(i);
                let mid = i % W == 41 && i / W == 21;
                *px = match case {
                    0 => [r,g,b,0],
                    1 => [113, 11217, 60839, 1],
                    2 => [113, 11217, 60839, 34661],
                    3 => [113, 11217, 60839, 65535],
                    4 => [if mid { 202 } else { 113 }, 11217, 60839, 34661],
                    5 => [113, 11217, 60839, if mid { 34721 } else { 34661 }],
                    _ => pigment(i),
                };
            }
            let mut prior = input.clone();
            let mut scalar = input.clone();
            let mut actual = input.clone();
            scalar.span = W;
            actual.span = 13;
            let gold = with_kernel(Kernel::AllPickups, || drag(&mut prior, &b, &path, false));
            assert!(gold.iter().any(|d| d.pickup.is_some()));
            assert_eq!(drag(&mut scalar, &b, &path, true), gold);
            assert_eq!(drag(&mut actual, &b, &path, false), gold);
            assert!(prior.pixels == scalar.pixels, "baseline high={high} case={case}");
            assert!(actual.pixels == scalar.pixels, "current high={high} case={case}");
            if case < 4 {
                assert_eq!(actual.pixels, input.pixels);
                assert_eq!(actual.writes, 0);
            } else {
                assert!(actual.pixels != input.pixels);
            }
        }
    }
}

#[test]
#[ignore = "paired soft-smudge timing, including nonuniform input, release only"]
fn paired_smudge_span() {
    let pts = packet_fixture();
    for surface in ["hidden", "flat", "sparse", "detail"] {
        let base: Vec<_> = (0..WIDTH*HEIGHT).map(|i| {
            let [r,g,b,a] = pigment(i);
            match surface {
                "hidden" => [r,g,b,0],
                "flat" => [31937, 11217, 60839, 34661],
                "sparse" if !(434..=513).contains(&(i%WIDTH))
                    && !(915..=959).contains(&(i%WIDTH)) => [0;4],
                _ => [r,g,b,a],
            }
        }).collect();
        for high in [false, true] {
            let b = Brush { document_per_pixel: 20., ..Brush::studio_default(Tool::Smudge) }
                .for_precision(high);
            let name = format!("smudge_span size=68 high={high} scene={surface}");
            pair(&name, [Kernel::AllPickups, Kernel::Current], &base, |g| {
                let clock = Instant::now();
                let dabs = drag(g, &b, &pts, false);
                (dabs, clock.elapsed().as_nanos())
            });
        }
    }
}

fn material(size: f32) -> Brush {
    let mut b = brush(size, true);
    b.paper = Some(Paper { depth: 0.62, stretch: 1.31 });
    b.hardness = 0.61;
    b.spacing = 0.17;
    b.flow = 0.37;
    b.minimum_size = 0.31;
    b
}

fn paint_sheet(s: &mut impl Surface, b: &Brush, points: &[InkPoint], mode: u8) -> Vec<Dab> {
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17).round_strategy(false, mode == 1);
    if mode == 2 { pen = pen.scalar_reference(); }
    let mut dabs = Vec::new();
    let (&up, moves) = points.split_last().unwrap();
    for &p in moves { pen.push_into(p, s, &mut dabs); }
    pen.finish_at_into(up, s, &mut dabs);
    dabs
}

#[test]
fn fixed_material_repeats_keep_the_peak_even_for_subword_flows() {
    use crate::dynamics::Mark;
    use crate::symmetry::{Arm, Projection};
    for high in [false, true] {
        let mut b = material(72.);
        b.contact = if high { Contact::Fine } else { Contact::Standard };
        b.texture = Texture::new(1, 1, vec![0]);
        b.paper.as_mut().unwrap().depth = 0.;
        b.opacity = 1.;
        let mut g = Grid::blank(37);
        let mut raster = crate::raster::Raster::default();
        let mut prior = None;
        for (flow, ceiling, texture, low_a, high_a) in [
            (1., 0.5, 0.5, 16384, 16384),
            (1.0e-8, 1., 0.125, 16384, 57343),
            (0., 1., 0.0625, 16384, 57343),
            (1., 0.5, 0.25, 24576, 57343),
        ] {
            let dab = Dab {
                mirror: [false; 2], break_before: false, distance: 0., flow, ceiling, pickup: None, dilution: 0.,
                texture, depth: 0., shape: DabShape::Round, tip_index: 0, x: 41.5, y: 21.5,
                radius: 12., ratio: 1., angle: 0., opacity: flow * ceiling, hardness: 1., color: INK,
            };
            raster.draw(&mut g, Tool::Brush, &b, Projection {
                mark: Mark::fixed(dab, 17), prior, arm: Arm::Original, index: 0,
                overlaps: 0, all: &[], crop: None,
            });
            prior = Some(dab);
            assert_eq!(g.at(41, 21), [INK[0], INK[1], INK[2], if high { high_a } else { low_a }]);
            assert_eq!(g.at(0, 0), [0; 4]);
            assert!(raster.paper_rows() > 0);
        }
    }
}

#[test]
fn material_peak_rows_match_scalar_on_clipped_turns_and_varying_color() {
    let points = [
        InkPoint::new(-1.25, 5.6, 0.15, 0),
        InkPoint::new(27.81, 29.22, 0.64, 3111),
        InkPoint::new(59.875, 19.125, 0.98, 7111),
        InkPoint::new(89.125, 43.25, 0.53, 9111),
        InkPoint::new(42.125, 20.5, 0.72, 12331),
        InkPoint::new(24.59, 25.5, 0.89, 16832),
        InkPoint::new(21.5, 22.6, 0., 21456),
    ];
    for high in [false, true] {
        for case in 0..7 {
            let mut b = material(73.53);
            b.document_per_pixel = 1.;
            b.controls.opacity = vec![Driver { source: InputSource::Pressure, ..Default::default() }];
            let mut start = Grid::blank(31);
            start.pixels = (0..W*H).map(pigment).collect();
            match case {
                0 => { b.opacity = 1.; b.flow = 1.; b.hardness = 1.; }
                1 => { b.hue_jitter = 0.54; b.pressure_opacity = true; b.taper_end = 17.; }
                2 => { b.opacity = 1. / 65535.; b.flow = 0.001; b.hardness = 0.; }
                3 => {
                    b.controls.paper_surface = Some(PaperSurface {
                        softness: 0.37, structure: 0.63, invert: true,
                    });
                    b.symmetry = Symmetry::ClippedX;
                }
                4 => start.mask = Some((0..W*H).map(|i| pigment(i)[3]).collect()),
                5 => start.locked = true,
                _ => start.mask_paint = true,
            }
            let b = b.for_precision(high);
            let paint = |mode, span| {
                let mut g = start.clone();
                g.span = span;
                let dabs = paint_sheet(&mut g, &b, &points, mode);
                (g.pixels, dabs)
            };
            let expected = paint(2, 31);
            for (mode, span) in [(0, 83), (1, 13)] {
                let got = paint(mode, span);
                assert_eq!(got.1, expected.1);
                if let Some(i) = got.0.iter().zip(&expected.0).position(|(a, b)| a != b) {
                    panic!("high={high} case={case} mode={mode} at ({},{}): {:?} expected {:?}",
                        i%W, i/W, got.0[i], expected.0[i]);
                }
            }
        }
    }
}

#[test]
#[ignore = "paired fixed material peak timing, release only"]
fn paired_material_fixed() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for high in [false, true] {
        for size in [256., 640.] {
            let b = material(size).for_precision(high);
            let label = format!("material_fixed size={size} high={high}");
            pair(&label, [Kernel::OriginalMaterial, Kernel::Current], &base, |g| {
                let clock = Instant::now();
                let dabs = paint_sheet(g, &b, &points, 0);
                (dabs, clock.elapsed().as_nanos())
            });
        }
    }
}

fn mobile_sheet(size: f32, mapping: PaperMapping) -> Brush {
    let mut b = material(size);
    b.controls.paper_motion = Some(PaperMotion {
        mapping, relative: true, phase: 0.79, offset: 0.32, angle: 0.41, scale: 0.57,
    });
    b
}

#[test]
fn moving_material_reprojects_each_impression_and_never_reuses_world_samples() {
    use crate::dynamics::Mark;
    use crate::symmetry::{Arm, Projection};
    for high in [false, true] {
        for mapping in [PaperMapping::Fixed, PaperMapping::Rotate, PaperMapping::Warp] {
            let mut b = mobile_sheet(73., mapping).for_precision(high);
            b.texture_scale = 0.11;
            assert!(b.moving_paper());
            let mut actual = Grid::blank(73);
            actual.pixels = (0..W*H).map(pigment).collect();
            let mut expected = actual.clone();
            expected.span = 19;
            let mut raster = crate::raster::Raster::default();
            let mut scalar = crate::raster::Raster::default();
            scalar.scalar = true;
            let mut prior = None;
            for (i, angle) in [0., 0., 0.363, -1.587, 3.019].into_iter().enumerate() {
                let dab = Dab {
                    mirror: [false; 2], break_before: false, distance: 1.0e10 + i as f64 * 71.453125, flow: 0.17,
                    ceiling: 0.48 + 0.11 * i as f32, pickup: None, dilution: 0., texture: 0.87,
                    depth: 0., shape: DabShape::Round, tip_index: 0, x: 41.31, y: 21.87,
                    radius: [21., 21., 35., 9.25, 34.][i], ratio: 1., angle: 0.,
                    opacity: 0.15, hardness: 0.65, color: INK,
                };
                let mut mark = Mark::fixed(dab, 17);
                mark.direction = angle;
                mark.paper_cursor = std::num::NonZeroU32::new(17 + i as u32 * 71237963);
                let shape = crate::head::Head::new(&b, mark, false, Arm::Original, [W as u32, H as u32]);
                assert!(shape.material_circle(dab.flow).is_some());
                assert!(!shape.texture().unwrap().stationary());
                let pose = || Projection {
                    mark, prior, arm: Arm::Original, index: 0, overlaps: 0, all: &[], crop: None,
                };
                let before = actual.pixels.clone();
                scalar.draw(&mut expected, Tool::Brush, &b, pose());
                raster.draw(&mut actual, Tool::Brush, &b, pose());
                assert!(actual.pixels != before);
                assert!(actual.pixels == expected.pixels, "{mapping:?} high={high} dab={i}");
                assert_eq!(raster.paper_rows(), 0);
                prior = Some(dab);
            }
        }
    }
}

#[test]
fn moving_material_matches_scalar_through_first_tangent_replay_and_mirrored_turns() {
    let points = [
        InkPoint::new(18.5, 19.625, 0.27, 1000),
        InkPoint::new(18.5, 19.625, 0.51, 1760),
        InkPoint::new(19.25, -2.75, 0.73, 3310),
        InkPoint::new(14.81, 33.42, 0.45, 6250),
        InkPoint::new(42.89, 26.13, 0.93, 8520),
        InkPoint::new(58.04, 4.94, 0.75, 10831),
        InkPoint::new(73.41, 14.65, 0., 13391),
    ];
    for high in [false, true] {
        for mapping in [PaperMapping::Rotate, PaperMapping::Warp] {
            let mut b = mobile_sheet(68.63, mapping);
            b.document_per_pixel = 1.;
            b.symmetry = Symmetry::ClippedX;
            b.taper_end = 6.3;
            b.hue_jitter = 0.21;
            b.flow = 0.00763;
            b.controls.paper_surface = Some(PaperSurface {
                softness: 0.29, structure: 0.43, invert: true,
            });
            let b = b.for_precision(high);
            let mut actual = Grid::blank(83);
            actual.pixels = (0..W*H).map(pigment).collect();
            let mut expected = actual.clone();
            expected.span = 7;
            let reference = paint_sheet(&mut expected, &b, &points, 2);
            let result = paint_sheet(&mut actual, &b, &points, 0);
            assert_eq!(result, reference);
            assert!(actual.pixels == expected.pixels, "{mapping:?} high={high}");
        }
    }
}

#[test]
#[ignore = "paired rotated and warped material timing, release only"]
fn paired_material_dynamic() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for (mapping, pose) in [(PaperMapping::Rotate, "rotate"), (PaperMapping::Warp, "warp")] {
        for high in [false, true] {
            for size in [256., 640.] {
                let b = mobile_sheet(size, mapping).for_precision(high);
                assert!(b.moving_paper());
                let label = format!("material_dynamic size={size} high={high} pose={pose}");
                pair(&label, [Kernel::OriginalMaterial, Kernel::Current], &base, |g| {
                    let clock = Instant::now();
                    let dabs = paint_sheet(g, &b, &points, 0);
                    (dabs, clock.elapsed().as_nanos())
                });
            }
        }
    }
}

fn picture(w: u32, h: u32, color: bool) -> Texture {
    let pixels = (0..w*h).map(|i| pigment(i as usize));
    if color {
        Texture::colored(w, h, pixels.collect()).unwrap()
    } else {
        Texture::new(w, h, pixels.map(|p| p[3]).collect()).unwrap()
    }
}

fn image_brush(size: f32, tip: &Texture) -> Brush {
    let mut b = brush(size, false);
    b.angle = 0.413;
    b.ratio = 0.73;
    b.minimum_size = 0.61;
    b.tip = Some(tip.clone());
    b
}

#[test]
fn one_stamp_matches_both_original_bilinear_samplers_through_alpha_holes() {
    let foreground = [1, 17563, 47001, 65234];
    for (w, h) in [(1, 1), (317, 1), (1, 57), (61, 48), (143, 251)] {
        let image = picture(w, h, true);
        for scale in [1., 0.5, 0.12, 0.03125] {
            let view = image.view(scale);
            for i in -15..=137 {
                for j in [-1.125, -0.01, 0., 0.00123, 0.25, 0.5, 0.9876, 1., 1.153] {
                    let u = i as f32 / 117.;
                    let tap = view.stamp(u, j);
                    let word = view.sample(u, j, crate::texture::Address::Clamp);
                    let old = view.color(u, j).map_or(foreground, |[r,g,b]| [r,g,b,foreground[3]]);
                    assert_eq!(tap.coverage().to_bits(), word.to_bits(), "{w}x{h} scale={scale} ({u},{j})");
                    assert_eq!(tap.ink(foreground), old, "{w}x{h} scale={scale} ({u},{j})");
                }
            }
        }
    }
}

#[test]
fn image_rows_preserve_pressure_coverage_and_per_pixel_color_on_a_clipped_reversal() {
    let points = [
        InkPoint::new(-4.31, 26.17, 0.07, 1000),
        InkPoint::new(22.7, 31.57, 0.91, 3300),
        InkPoint::new(35.9, 12.41, 0.22, 6890),
        InkPoint::new(76.6, 15.9, 0.64, 8361),
        InkPoint::new(44.8, 14.1, 0.78, 12675),
        InkPoint::new(23.9, 9.97, 0., 15167),
    ];
    for color in [false, true] {
        let tip = picture(81, 75, color);
        for high in [false, true] {
            for case in 0..7 {
                let mut b = image_brush(39.41, &tip);
                b.document_per_pixel = 1.;
                let mut input = Grid::blank(17);
                input.pixels = (0..W*H).map(pigment).collect();
                match case {
                    0 => { b.opacity = 1.; b.angle = 0.; b.ratio = 1.; }
                    1 => { b.flow = 0.0041; b.opacity = 0.79; b.pressure_opacity = true; }
                    2 => { b.hue_jitter = 0.37; b.taper_end = 7.626; b.flow = 0.89; }
                    3 => { b.size = 67.25; b.head_depth = 0.24; b.grain = 0.31; }
                    4 => {
                        b.symmetry = Symmetry::ClippedX;
                        b.controls.head_profile = Curve(vec![[0., 0.16], [0.45, 0.59], [1., 0.91]]);
                    }
                    5 => { b.size = 1.43; b.ratio = 0.03; b.spacing = 0.85; }
                    _ => input.mask = Some((0..W*H).map(|i| pigment(i)[3]).collect()),
                }
                let b = b.for_precision(high);
                assert!(!b.dynamic_ceiling());
                let eval = |mode, span| {
                    let mut grid = input.clone();
                    grid.span = span;
                    let marks = paint_sheet(&mut grid, &b, &points, mode);
                    (grid.pixels, marks)
                };
                let expected = eval(2, 19);
                let prior = with_kernel(Kernel::OriginalImage, || eval(0, 47));
                assert!(prior == expected);
                let got = eval(0, 83);
                assert_eq!(got.1, expected.1);
                if let Some(i) = got.0.iter().zip(&expected.0).position(|(a, b)| a != b) {
                    panic!("color={color} high={high} case={case} at ({},{}): {:?} expected {:?}",
                        i%W, i/W, got.0[i], expected.0[i]);
                }
            }
        }
    }
}

#[test]
#[ignore = "paired rotated image tip timing on a nonuniform base, release only"]
fn paired_image_tip() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for color in [false, true] {
        let tip = picture(701, 509, color);
        tip.prepare();
        for high in [false, true] {
            for size in [256., 640.] {
                let b = image_brush(size, &tip).for_precision(high);
                assert!(!b.dynamic_ceiling());
                let label = format!("image_tip size={size} high={high} color={color}");
                pair(&label, [Kernel::OriginalImage, Kernel::Current], &base, |g| {
                    let clock = Instant::now();
                    let dabs = paint_sheet(g, &b, &points, 0);
                    (dabs, clock.elapsed().as_nanos())
                });
            }
        }
    }
}

fn layered_image(size: f32, tip: &Texture, pose: &str) -> Brush {
    let mut b = image_brush(size, tip);
    b.flow = 0.43;
    b.texture = Some(picture(43, 61, false));
    b.texture_angle = 1.37;
    b.texture_strength = 0.89;
    b.texture_scale = 0.53;
    if pose != "texture" {
        b.paper = Some(Paper { depth: 0.67, stretch: 1.17 });
    }
    if pose == "warp" {
        b.controls.paper_motion = Some(PaperMotion {
            mapping: PaperMapping::Warp, relative: true, phase: 0.89, offset: 0.21,
            angle: 0.47, scale: 0.65,
        });
    }
    b
}

#[test]
fn a_half_alpha_color_stamp_applies_paper_to_its_peak_only_once() {
    use crate::dynamics::Mark;
    use crate::symmetry::{Arm, Projection};
    let tip = Texture::colored(1, 1, vec![[117, 17903, 46257, 32768]]).unwrap();
    for high in [false, true] {
        let mut b = layered_image(72., &tip, "fixed").for_precision(high);
        b.texture = Texture::new(1, 1, vec![0]);
        b.paper.as_mut().unwrap().depth = 0.;
        b.opacity = 1.;
        b.contact = if high { Contact::Fine } else { Contact::Standard };
        let mut g = Grid::blank(37);
        let mut raster = crate::raster::Raster::default();
        let mut prior = None;
        for (flow, ceiling, texture, high_a) in [
            (1., 0.5, 0.5, 8192), (1.0e-8, 1., 0.125, 28672), (0., 1., 0.01, 28672),
        ] {
            let dab = Dab {
                mirror: [false; 2], break_before: false, distance: 0., flow, ceiling, pickup: None, dilution: 0.,
                texture, depth: 0., shape: DabShape::Round, tip_index: 0, x: 41.5, y: 21.5,
                radius: 12., ratio: 0.64, angle: 0.47, opacity: flow*ceiling, hardness: 1., color: INK,
            };
            raster.draw(&mut g, Tool::Brush, &b, Projection {
                mark: Mark::fixed(dab, 17), prior, arm: Arm::Original, index: 0,
                overlaps: 0, all: &[], crop: None,
            });
            prior = Some(dab);
            assert_eq!(g.at(41, 21), [117, 17903, 46257, if high { high_a } else { 8192 }]);
            assert!(raster.paper_rows() > 0);
        }
    }
}

#[test]
fn opaque_image_texture_crosses_cache_rows_without_splitting_surface_writes() {
    use crate::dynamics::Mark;
    use crate::symmetry::{Arm, Projection};
    for color in [false, true] {
        let tip = picture(157, 117, color);
        let mut b = layered_image(216., &tip, "texture").for_precision(false);
        b.opacity = 1.;
        b.grain = 0.23;
        assert_eq!(b.contact, Contact::Standard);
        assert!(!b.dynamic_ceiling());
        let mut actual = field((0..WIDTH * HEIGHT).map(pigment).collect());
        let mut expected = field(actual.pixels.clone());
        let mut fast = crate::raster::Raster::default();
        let mut prior = crate::raster::Raster::default();
        prior.uncached_texture = true;
        // A 1024-pixel translation aliases the cache. Returning to the
        // first location must fetch its own samples, with new strength.
        let mut last = None;
        for (x, texture, flow) in [
            (151.375, 0.89, 0.31), (151.375, 0.07, 0.017),
            (1175.375, 0.57, 0.96), (151.375, 1., 0.79), (0.16, 0.73, 0.24),
        ] {
            let dab = Dab {
                mirror: [false; 2], break_before: false, distance: 0., flow, ceiling: 1., pickup: None, dilution: 0.,
                texture, depth: 0., shape: DabShape::Round, tip_index: 0, x, y: 124.31,
                radius: 101.67, ratio: 0.67, angle: 0.41, opacity: flow, hardness: 1., color: INK,
            };
            let stamp = || Projection {
                mark: Mark::fixed(dab, 17), prior: last, arm: Arm::Original, index: 0,
                overlaps: 0, all: &[], crop: None,
            };
            prior.draw(&mut expected, Tool::Brush, &b, stamp());
            fast.draw(&mut actual, Tool::Brush, &b, stamp());
            last = Some(dab);
            assert!(actual.writes > 0);
            assert_eq!(actual.writes, expected.writes);
            assert_eq!(prior.paper_rows(), 0);
            assert!(fast.paper_rows() > 0);
            assert_eq!(fast.deposit_pages(), 0);
            assert!(actual.pixels == expected.pixels, "color={color}, x={x}");
        }
    }
}

#[test]
#[ignore = "paired direct image path with stationary texture, release only"]
fn paired_opaque_image_texture() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for color in [false, true] {
        let tip = picture(701, 509, color);
        tip.prepare();
        for size in [256., 640.] {
            let mut b = layered_image(size, &tip, "texture").for_precision(false);
            b.opacity = 1.;
            assert_eq!(b.contact, Contact::Standard);
            assert!(!b.dynamic_ceiling());
            let label = format!("opaque_image_texture size={size} color={color}");
            pair(&label, [Kernel::UncachedDirectImage, Kernel::Current], &base, |g| {
                let mode = u8::from(PREVIOUS.get() == Kernel::UncachedDirectImage);
                let clock = Instant::now();
                let dabs = paint_sheet(g, &b, &points, mode);
                (dabs, clock.elapsed().as_nanos())
            });
        }
    }
}

#[test]
fn colored_tip_and_sheet_match_scalar_during_dynamic_replay_and_turns() {
    let points = [
        InkPoint::new(7.31, -3.915, 0.73, 1000),
        InkPoint::new(33.7, 31.57, 0.91, 3300),
        InkPoint::new(35.9, 12.41, 0.22, 6890),
        InkPoint::new(76.6, 15.9, 0.64, 8361),
        InkPoint::new(44.8, 14.1, 0.78, 12675),
        InkPoint::new(23.9, 9.97, 0., 15167),
    ];
    for high in [false, true] {
        for color in [false, true] {
            let tip = picture(141, 55, color);
            for case in 0..7 {
                let kind = ["texture", "texture", "fixed", "fixed", "warp", "warp", "fixed"][case];
                let mut b = layered_image(71.41, &tip, kind);
                b.document_per_pixel = 1.;
                let mut input = Grid::blank(17);
                input.pixels = (0..W*H).map(pigment).collect();
                let pressure = Driver { source: InputSource::Pressure, ..Default::default() };
                b.dynamics.texture = Curve(vec![[0., 0.], [0.59, 0.42], [1., 1.]]);
                match case {
                    0 => b.opacity = 1.,
                    1 => { b.flow = 0.0041; b.pressure_opacity = true; }
                    2 => { b.hue_jitter = 0.37; b.head_depth = 0.17; b.grain = 0.31; }
                    3 => {
                        b.controls.opacity = vec![pressure];
                        b.controls.paper_surface = Some(PaperSurface {
                            softness: 0.49, structure: 0.26, invert: true,
                        });
                    }
                    4 => { b.taper_end = 6.31; b.symmetry = Symmetry::ClippedX; }
                    5 => {
                        b.controls.opacity = vec![pressure];
                        b.controls.head_profile = Curve(vec![[0., 0.11], [0.33, 0.29], [1., 0.93]]);
                    }
                    _ => { b.paper = None; b.texture = None; b.controls.opacity = vec![pressure]; }
                }
                let b = b.for_precision(high);
                let eval = |mode, span| {
                    let mut grid = input.clone();
                    grid.span = span;
                    let marks = paint_sheet(&mut grid, &b, &points, mode);
                    (grid.pixels, marks)
                };
                let expected = eval(2, 39);
                for (mode, span) in [(0, 83), (1, 13)] {
                    let got = eval(mode, span);
                    assert_eq!(got.1, expected.1);
                    if let Some(i) = got.0.iter().zip(&expected.0).position(|(a, b)| a != b) {
                        panic!("color={color} high={high} case={case} mode={mode} at ({},{}): {:?} expected {:?}",
                            i%W, i/W, got.0[i], expected.0[i]);
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "paired image tip with pressure and a second texture, release only"]
fn paired_image_material() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for color in [false, true] {
        let tip = picture(701, 509, color);
        tip.prepare();
        for high in [false, true] {
            for pose in ["texture", "fixed", "warp"] {
                let b = layered_image(512., &tip, pose).for_precision(high);
                assert_eq!(b.paper_enabled(), pose != "texture");
                assert_eq!(b.moving_paper(), pose == "warp");
                let label = format!("image_material size=512 high={high} color={color} pose={pose}");
                pair(&label, [Kernel::OriginalImage, Kernel::Current], &base, |g| {
                    let clock = Instant::now();
                    let dabs = paint_sheet(g, &b, &points, 0);
                    (dabs, clock.elapsed().as_nanos())
                });
            }
        }
    }
}

#[test]
fn layered_image_uses_one_tile_write_across_distinct_coverage_pages() {
    const X: usize = 279;
    const Y: usize = 103;
    #[derive(Clone)]
    struct Meter {
        pixels: Vec<Color>,
        reads: Cell<usize>,
        written: usize,
    }
    impl Meter {
        fn range(x: u32, y: u32) -> std::ops::Range<usize> {
            let (x, row) = (x as usize, y as usize * X);
            row + x..row + ((x / 128 + 1) * 128).min(X)
        }
    }
    impl Surface for Meter {
        fn size(&self) -> [u32; 2] { [X as u32, Y as u32] }
        fn row(&self, x: u32, y: u32) -> &[Color] {
            self.reads.set(self.reads.get() + 1);
            &self.pixels[Self::range(x,y)]
        }
        fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
            self.written += 1;
            &mut self.pixels[Self::range(x,y)]
        }
    }
    let blank = Meter {
        pixels: (0..X * Y).map(|i| {
            let mut color = pigment(i);
            if i % 11 == 0 { color[3] = 0; }
            color
        }).collect(),
        reads: Cell::new(0),
        written: 0,
    };
    let points = [
        InkPoint::new(118.73, 33.17, 0.93, 1000),
        InkPoint::new(252.5, 11.3, 0.74, 5180),
        InkPoint::new(278.5, 103.1, 0.13, 9340),
        InkPoint::new(279.5, 63.3, 0.31, 25132),
        InkPoint::new(94.991, 89.7, 0.86, 29811),
        InkPoint::new(-4.72, 39.75, 0., 34100),
    ];
    for (high, color, pose) in [
        (false, false, "texture"), (true, true, "texture"),
        (false, true, "fixed"), (true, false, "fixed"),
        (false, false, "warp"), (true, true, "warp"),
    ] {
        let mut b = layered_image(213.11, &picture(145, 119, color), pose);
        b.document_per_pixel = 1.;
        b.opacity = 0.79;
        b.flow = if high { 0.0041 } else { 0.38 };
        b.hue_jitter = 0.27;
        b.grain = 0.21;
        b.pressure_opacity = true;
        let b = b.for_precision(high);
        let make = || Stroke::new(b.clone(), Tool::Brush, INK, 17);
        let (mut before, mut after) = (make(), make());
        let (mut old, mut now) = (blank.clone(), blank.clone());
        let (&up, moves) = points.split_last().unwrap();
        for (index, &point) in moves.iter().enumerate() {
            if index == 3 {
                before.start_segment();
                after.start_segment();
            }
            let dabs = with_kernel(Kernel::SplitImageSpans, || before.push(point, &mut old));
            assert_eq!(after.push(point, &mut now), dabs);
            assert!(old.pixels == now.pixels, "point={index} high={high} pose={pose}");
        }
        let mut a = Vec::new();
        let mut b = Vec::new();
        let previous = with_kernel(Kernel::SplitImageSpans, ||
            before.finish_at_into(up, &mut old, &mut a));
        assert_eq!(after.finish_at_into(up, &mut now, &mut b), previous);
        assert_eq!(a, b);
        assert!(old.pixels == now.pixels);
        assert!(now.reads.get() < old.reads.get());
        assert!(now.written > 0 && now.written < old.written,
            "high={high} pose={pose} {} vs {}", now.written, old.written);
    }
}

#[test]
#[ignore = "paired 32-pixel image flushes and whole tile rows, release only"]
fn paired_layered_image_spans() {
    let points = packet_fixture();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    for color in [false, true] {
        let tip = picture(701, 509, color);
        tip.prepare();
        for high in [false, true] {
            for (size, pose) in [(256., "texture"), (512., "fixed"), (640., "warp")] {
                let b = layered_image(size, &tip, pose).for_precision(high);
                let label = format!("layered_image_spans size={size} high={high} color={color} pose={pose}");
                pair(&label, [Kernel::SplitImageSpans, Kernel::Current], &base, |g| {
                    let clock = Instant::now();
                    let marks = paint_sheet(g, &b, &points, 0);
                    (marks, clock.elapsed().as_nanos())
                });
            }
        }
    }
}

#[test]
fn packet_core_keeps_soft_fringe_mask_prefix_and_reversed_direction() {
    let points: Vec<_> = (0..44).map(|i| {
        let t = i as f32 * 0.24;
        InkPoint::new(36.5 + 53.3 * t.cos(), 21.5 + 37.2 * t.sin(),
            0.54 + 0.42 * t.sin(), i * 4167)
    }).collect();
    let up = InkPoint::new(26.13, 13.881, 0., 189780);
    for high in [false, true] {
        for (paper, hardness, flow) in [
            (false, 0.28, 0.45), (false, 0.91, 0.00097),
            (true, 0.75, 0.0051), (true, 1., 0.97),
        ] {
            let mut b = brush(179.29, paper);
            b.hardness = hardness;
            b.flow = flow;
            b.spacing = 0.14;
            b.opacity = 0.79;
            b.minimum_size = 0.41;
            b.document_per_pixel = 1.;
            b.stabilization = 0.;
            let b = b.for_precision(high);
            assert_eq!(b.contact == Contact::Fine, high);
            for prefix in [0, 16] {
                let evaluate = |span| {
                    let mut grid = Grid::blank(span);
                    grid.pixels = (0..W * H).map(pigment).collect();
                    grid.mask = Some((0..W * H).map(|i| pigment(i + 7)[3]).collect());
                    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                    assert!(pen.can_batch());
                    let mut marks = Vec::new();
                    pen.push_batch_into(&points[..prefix], &mut grid, &mut marks);
                    let intermediate = grid.pixels.clone();
                    let tail = pen.finish_batch_at_into(&points[prefix..], up, &mut grid, &mut marks);
                    assert!(marks.len() > 2);
                    (marks, tail, intermediate, grid.pixels)
                };
                let known = with_kernel(Kernel::ScalarPacketCore, || evaluate(23));
                let trial = evaluate(31);
                assert_eq!(known.0, trial.0);
                assert_eq!(known.1, trial.1);
                assert!(known.2 == trial.2 && known.3 == trial.3,
                    "high={high} paper={paper} hardness={hardness} prefix={prefix}");
            }
        }
    }
}

#[test]
#[ignore = "native CPU comparison of scalar and uniform cores, release only"]
fn paired_packet_core() {
    let points = packet_fixture();
    let (&up, samples) = points.split_last().unwrap();
    let base: Vec<_> = (0..WIDTH * HEIGHT).map(pigment).collect();
    for high in [false, true] {
        for (size, paper, hardness) in [
            (256., false, 0.91), (512., false, 0.55), (640., true, 1.),
        ] {
            let mut b = brush(size, paper);
            b.hardness = hardness;
            b.flow = 0.79;
            let b = b.for_precision(high);
            assert_eq!(b.contact == Contact::Fine, high);
            for prefix in [0, 18] {
                let label = format!("packet_core size={size} high={high} paper={paper} prefix={prefix}");
                pair(&label, [Kernel::ScalarPacketCore, Kernel::Current], &base, |grid| {
                    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
                    assert!(pen.can_batch());
                    let mut dabs = Vec::new();
                    pen.push_batch_into(&samples[..prefix], grid, &mut dabs);
                    let clock = Instant::now();
                    pen.finish_batch_at_into(&samples[prefix..], up, grid, &mut dabs);
                    (dabs, clock.elapsed().as_nanos())
                });
            }
        }
    }
}

// Packet counters, also injected into paired historical test binaries.
thread_local! {
    pub(crate) static WIDE_PACKETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static COATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static MASK_GROUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static RGB_GROUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static INTERIOR: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
