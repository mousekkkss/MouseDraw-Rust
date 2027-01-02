//! Keep component timings separate from the direct and packet integration
//! regressions so sampling remains independent of projection and history.
use super::{Brush, Color, Dab, Head, SIDE, Tool, unit};
use crate::{Contact, InkPoint, PaintMode, Paper, PreviewSampler, Texture, blend::Blend};
use crate::{dynamics::Mark, symmetry::Arm, texture::cells::Cell};
use std::{hint::black_box, time::Instant};

mod multiply;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
mod direct;

thread_local! {
    pub(super) static SINGLE_TAPS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(super) static QUAD_TAPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

const WIDTH: usize = 512;
const PIXELS: usize = 65_536;
const INK: Color = [1751, 32133, 27997, 65535];
const CENTRE: u32 = 8192;
const DOC: [u32; 2] = [16_384; 2];

fn fixture(color: bool, fine: bool, size: u32) -> (Brush, Dab) {
    let mut state = 1983u32;
    let mut word = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state as u16
    };
    let mut b = Brush {
        size: size as f32, spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., minimum_size: 0.41, texture_angle: 0.39, texture_strength: 0.81,
        texture_scale: 1.31, angle: 0.43, ratio: 0.82,
        texture: Texture::new(67, 59, (0..67*59).map(|_| word()).collect()),
        ..Brush::studio_default(Tool::Brush)
    };
    let words = (0..97*89).map(|i| {
        let v = word();
        let a = match i % 31 {
            0..=2 => 0,
            3 => 1,
            4 => u16::MAX,
            _ => v,
        };
        [v.rotate_left(3), !v, v.rotate_right(7), a]
    });
    if color {
        b.tip = Texture::colored(97, 89, words.collect());
        b.paper = Some(Paper { depth: 0.71, stretch: 1.25 });
    } else {
        b.tip = Texture::new(97, 89, words.map(|p| p[3]).collect());
        b.paint_mode = PaintMode::Color(Blend::Multiply);
    }
    let b = b.normalized().at_contact(Tool::Brush, fine);
    assert_eq!(b.contact == Contact::Fine, fine);
    assert!(b.supports_coated_packets(INK));
    assert_eq!(b.dynamic_ceiling(), color);
    let mut pen = PreviewSampler::new(b.clone(), Tool::Brush, INK, 4004, DOC);
    let mut dabs = Vec::new();
    let c = CENTRE as f32;
    pen.push_into(InkPoint::new(c + 0.375, c - 0.125, 0.81, 0), &mut dabs);
    assert_eq!(dabs.len(), 1);
    (b, dabs[0])
}

// Word, unrounded coverage bits, sampled straight color and the separate
// ceiling. Preserve the sub-word Fine + PEAK exception in ImageRow::sample.
type Output = (u16, u32, Color, u16);

fn sample<const RGB: bool, const GROUP: bool>(head: &Head<'_>, dab: &Dab,
    fine: bool, out: &mut [Output])
{
    for (iy, line) in out.chunks_exact_mut(WIDTH).enumerate() {
        let y = CENTRE - 64 + iy as u32;
        let row = head.image_row(y).unwrap();
        let paper = row.paper().unwrap();
        let py = y as f32 + 0.5;
        for (ix, block) in line.chunks_exact_mut(SIDE).enumerate() {
            let x = CENTRE - (WIDTH / 2) as u32 + (ix * SIDE) as u32;
            let mut cell = Cell::EMPTY;
            let mut quad = [(0., INK); 4];
            for (i, slot) in block.iter_mut().enumerate() {
                let px = (x + i as u32) as f32 + 0.5;
                let (word, coverage, color) = if GROUP {
                    if i % 4 == 0 {
                        let left = x + i as u32;
                        quad = if RGB { row.color_group(left, dab.color, &mut cell) }
                            else { row.mask_group(left).map(|a| (a, dab.color)) };
                    }
                    let (mut coverage, color) = quad[i % 4];
                    if !RGB && coverage != 0. { coverage *= paper.factor(px, py); }
                    let word = unit(coverage * dab.flow);
                    if word == 0 && !(RGB && fine && coverage > 0. && dab.flow > 0.) {
                        (0, 0., dab.color)
                    } else { (word, coverage, color) }
                } else {
                    row.sample::<RGB, true>(px, dab.flow, dab.color, None)
                };
                let peak = if RGB && coverage != 0. {
                    unit(dab.ceiling * paper.factor(px, py))
                } else { 0 };
                *slot = (word, coverage.to_bits(), color, peak);
            }
        }
    }
}

fn check_interior(head: &Head<'_>, color: bool) {
    for y in CENTRE - 64..CENTRE + 64 {
        let row = head.image_row(y).unwrap();
        assert!(row.interior(CENTRE - 256, CENTRE + 256));
        assert!(row.adjacent_samples());
        assert_eq!(row.paper().unwrap().material(), color);
    }
}

fn check<T: std::fmt::Debug + Eq>(a: &[T], b: &[T]) {
    if let Some(i) = a.iter().zip(b).position(|(a, b)| a != b) {
        panic!("pixel {i}: {:?} vs {:?}", a[i], b[i]);
    }
    assert_eq!(a.len(), b.len());
}

#[test]
fn interior_direct_quads_match_zero_words_and_rotated_subpixel_samples() {
    for high in [false, true] {
        for color in [false, true] {
            let (b, mut dab) = fixture(color, high, 2048);
            let mut a = vec![Output::default(); WIDTH * 8];
            let mut b_out = a.clone();
            for flow in [dab.flow, 0., 0.24 / 65535., 0.5 / 65535., 1.] {
                dab.flow = flow;
                dab.mirror = [flow == 1., flow == 0.];
                let head = Head::new(&b, Mark::fixed(dab, 4004), false, Arm::Original, DOC);
                check_interior(&head, color);
                if color {
                    sample::<true, false>(&head, &dab, high, &mut a);
                    sample::<true, true>(&head, &dab, high, &mut b_out);
                } else {
                    sample::<false, false>(&head, &dab, high, &mut a);
                    sample::<false, true>(&head, &dab, high, &mut b_out);
                }
                check(&a, &b_out);
            }
        }
    }
}

// Two unmeasured warmup pairs, then eleven ABBA cycles. Neither the
// comparison nor construction of the fixture is part of a timing.
fn pair<T: Copy + Default + std::fmt::Debug + Eq>(
    label: &str, run: impl Fn(bool, &mut [T]),
) {
    let mut expected = vec![T::default(); PIXELS];
    let mut pixels = expected.clone();
    run(false, &mut expected);
    let mut times = [[0u128; 22]; 2];
    for pair in 0..24 {
        for mode in [pair % 2, 1 - pair % 2] {
            let start = Instant::now();
            run(mode == 1, black_box(&mut pixels));
            black_box(&pixels);
            let ns = start.elapsed().as_nanos();
            check(&expected, &pixels);
            if pair >= 2 { times[mode][pair - 2] = ns; }
        }
    }
    for t in &mut times { t.sort_unstable(); }
    let [a, b] = times;
    println!("bitmap_component {label} pixels={PIXELS} pairs=22 baseline_p50_ns={} trial_p50_ns={} baseline_p95_ns={} trial_p95_ns={}",
        (a[10] + a[11]) / 2, (b[10] + b[11]) / 2, a[20], b[20]);
}

fn sampling<const RGB: bool>(bits: u8, size: u32) {
    let (b, dab) = fixture(RGB, bits == 16, size);
    let head = Head::new(&b, Mark::fixed(dab, 4004), false, Arm::Original, DOC);
    check_interior(&head, RGB);
    let kind = if RGB { "color" } else { "multiply" };
    pair(&format!("sample kind={kind} bits={bits} size={size}"), |trial, out| {
        let h = black_box(&head);
        let d = black_box(&dab);
        if trial { sample::<RGB, true>(h, d, bits == 16, out); }
        else { sample::<RGB, false>(h, d, bits == 16, out); }
    });
}

#[test]
#[ignore = "release only; synthetic component costs, not whole stroke latency"]
fn paired_bitmap_components() {
    for bits in [8, 16] {
        for size in [2048, 4096] {
            sampling::<true>(bits, size);
            sampling::<false>(bits, size);
        }
    }
    multiply::timings();
}
