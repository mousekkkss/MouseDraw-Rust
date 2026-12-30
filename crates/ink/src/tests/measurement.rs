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
}

thread_local! {
    static PREVIOUS: Cell<Kernel> = const { Cell::new(Kernel::Current) };
}

pub(crate) fn fill_terminal_cache() -> bool {
    PREVIOUS.get() == Kernel::FillTail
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

fn pair(label: &str, previous: Kernel, base: &[Color],
    sample: impl Fn(&mut Field) -> (Vec<Dab>, u128))
{
    let mut expected = field(base.to_vec());
    let mut output = field(base.to_vec());
    let gold = with_kernel(previous, || sample(&mut expected).0);
    assert!(!gold.is_empty());
    let mut series = [Vec::new(), Vec::new()];
    for cycle in 0..13 {
        for index in [cycle%2, 1-cycle%2] {
            output.pixels.copy_from_slice(base);
            output.writes = 0;
            let mode = [previous, Kernel::Current][index];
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
            pair(&name, Kernel::FillTail, &base, |g| {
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
