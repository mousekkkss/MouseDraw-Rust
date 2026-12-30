//! Synthetic comparisons. The switches exist only in the ink unit-test
//! binary and never change a real stroke or an application build.
use super::*;
use super::round::{Field, HEIGHT, WIDTH, brush, packet_fixture, pigment};
use std::cell::Cell;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kernel {
    Current,
    FillTail,
    TrialRepeat,
    AllPickups,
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
