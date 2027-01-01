//! Compare identical integer results for the shared source-over divisor.
//! Compare the production path with the integer and cast alternatives.
use super::*;
use std::{hint::black_box, time::Instant};

mod mono;

type Input = (Color, Color, u16);

#[inline(always)]
fn rounded<const A: usize>(sum: u64, total: u64, inv: f64) -> u16 {
    if A == 1 {
        // The least nonzero distance of the integer quotient below its
        // next integer exceeds 2^-32. The two rounded normal operations
        // contribute < 2^-35 absolute error at a magnitude below 65536.
        let n = sum + total / 2;
        ((n as i64 as f64 * inv + 1. / 17179869184.) as i32) as u16
    } else {
        rounded_channel(sum, inv)
    }
}

#[inline(always)]
fn sample<const A: usize>((dst, ink, amount): Input) -> Color {
    if A == 0 { return integer_over(dst, ink, amount); }
    if A == 2 { return binary_over(dst, ink, amount); }
    if amount == 0 { return dst; }
    if amount == u16::MAX || dst[3] == 0 { return [ink[0], ink[1], ink[2], amount]; }
    if dst[3] == u16::MAX { return mix_rgb(dst, ink, amount); }
    let old = dst[3] as u32 * (MAX - amount as u32);
    let new = MAX * amount as u32;
    let total = old + new;
    let inv = f64::from(total).recip();
    let c = |i: usize| {
        let sum = dst[i] as u64 * old as u64 + ink[i] as u64 * new as u64;
        rounded::<A>(sum, u64::from(total), inv)
    };
    [c(0), c(1), c(2), ((total + MAX / 2) / MAX) as u16]
}

fn verify(row: Input) {
    let expected = over(row.0, row.1, row.2, false);
    assert_eq!(over_span(row.0, row.1, row.2), expected);
    assert_eq!(sample::<0>(row), expected);
    assert_eq!(sample::<1>(row), expected);
    assert_eq!(sample::<2>(row), expected);
}

#[test]
fn mixed_channels_and_distance_one_from_integer_or_tie() {
    for t in [1, 2, 3, 65534, 65535, 65536, 2147483647, 2147483648, 4294836224, 4294836225u64] {
        let inv = (t as f64).recip();
        for q in [0u64, 1, 7, 123, 32766, 32767, 32768, 65024, 65533, 65534] {
            let mid = t * q + t / 2;
            for sum in [q*t, mid.saturating_sub(1), mid, mid+1, (q+1)*t-1] {
                let word = ((sum + t / 2) / t) as u16;
                assert_eq!(rounded::<1>(sum, t, inv), word);
                assert_eq!(rounded::<2>(sum, t, inv), word);
            }
        }
    }
    for amount in 0u16..=65535 {
        for alpha in [0, 1, 2, amount, !amount, 0x7fff, 0x8000, 0xfffc, 0xfffe, 0xffff] {
            verify(([0, 65535, amount, alpha], [65535, 65534, !amount, 0], amount));
        }
    }
}

#[test]
fn extreme_denominators_at_both_sides_of_every_channel_midpoint() {
    let last = u64::from(MAX).pow(2);
    for t in [last, last - 1, last - 2, (1 << 31) + 1, (1 << 31) - 1] {
        let inv = (t as f64).recip();
        for q in 0..u64::from(MAX) {
            let mid = q * t + t / 2;
            for sum in [mid - 1, mid, mid + 1] {
                assert_eq!(rounded_channel(sum, inv), ((sum + t / 2) / t) as u16);
            }
        }
    }
}

#[inline(never)]
fn sweep<const A: usize>(input: &[Input], output: &mut [Color]) {
    for (&v, dst) in input.iter().zip(output) { *dst = sample::<A>(v); }
}

#[test]
#[ignore = "paired source-over alternatives"]
fn paired_source_over_cost() {
    let mut state = 911u32;
    let mut word = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 16) as u16
    };
    for kind in 0..3 {
        let input = (0..65536).map(|i| {
            let (mut alpha, mut weight) = (word(), word());
            if kind > 0 && i % 8 < 3 { alpha = if i % 2 == 0 { 0 } else { 65535 }; }
            if kind == 2 && i % 10 < 6 { weight = 0; }
            ([word(), word(), word(), alpha], [word(), word(), word(), word()], weight)
        }).collect::<Vec<_>>();
        let expected = input.iter().map(|&(a,b,t)| over(a,b,t,false)).collect::<Vec<_>>();
        let mut output = vec![[0;4]; input.len()];
        for turn in 0..7 {
            for seq in 0..3 {
                let mode = (seq + turn) % 3;
                let start = Instant::now();
                for _ in 0..64 {
                    match mode {
                        0 => sweep::<0>(black_box(&input), &mut output),
                        1 => sweep::<1>(black_box(&input), &mut output),
                        _ => sweep::<2>(black_box(&input), &mut output),
                    }
                    black_box(&output);
                }
                let elapsed = start.elapsed().as_micros();
                assert_eq!(output.iter().zip(&expected).position(|(a, b)| a != b), None);
                if turn > 0 { eprintln!("source_over kind={kind} pass={turn} mode={mode} us={elapsed}"); }
            }
        }
    }
}
