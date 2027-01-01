//! Expand four complete RGB samples with two byte shuffles. The third
//! or fourth sample need not end on a vector boundary. No overreads,
//! including for a short, unaligned subspan ending at the final pixel.
use super::Color;

fn masks<const N: usize>(spread: &[u64; 4]) -> [[u64; 2]; 2] {
    let [a, b, c, d] = *spread;
    let variable = (a | b | c | d) * 255;
    // A byte with its top bit set is zeroed by both PSHUFB and TBL.
    let index = (!variable & 0x8080_8080_8080_8080) | b | (2*c) | (3*d);
    let step = N as u64 * 0x0101_0101_0101_0101;
    [[index, index + step], [index + 2*step, index + 3*step]]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
pub(super) fn expand<const N: usize>(fixed: u64, spread: &[u64; 4],
                                    src: &[[u8; N]], out: &mut [Color]) -> usize {
    use std::arch::x86_64::*;
    assert!((2..=4).contains(&N) && src.len() == out.len());
    let [lo, hi] = masks::<N>(spread);
    let first = _mm_set_epi64x(lo[1] as i64, lo[0] as i64);
    let second = _mm_set_epi64x(hi[1] as i64, hi[0] as i64);
    let bias = _mm_set1_epi64x(fixed as i64);
    let mut bytes = src.as_flattened();
    let mut used = 0;
    for dst in out.chunks_exact_mut(4) {
        let Some(input) = bytes.first_chunk::<16>() else { break; };
        // SAFETY: input is exactly 16 bytes. Four consecutive RGBA16
        // pixels are 32 bytes. These loads and stores allow any alignment.
        unsafe {
            let packed = _mm_loadu_si128(input.as_ptr().cast());
            let p = dst.as_mut_ptr();
            _mm_storeu_si128(p.cast(), _mm_or_si128(bias, _mm_shuffle_epi8(packed, first)));
            _mm_storeu_si128(p.add(2).cast(), _mm_or_si128(bias, _mm_shuffle_epi8(packed, second)));
        }
        bytes = &bytes[4*N..];
        used += 4;
    }
    used
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(super) fn expand<const N: usize>(fixed: u64, spread: &[u64; 4],
                                    src: &[[u8; N]], out: &mut [Color]) -> usize {
    use std::arch::aarch64::*;
    assert!((2..=4).contains(&N) && src.len() == out.len());
    let [lo, hi] = masks::<N>(spread);
    // SAFETY: each mask consists of two complete words.
    let first = unsafe { vld1q_u8(lo.as_ptr().cast()) };
    let second = unsafe { vld1q_u8(hi.as_ptr().cast()) };
    let bias = vreinterpretq_u8_u64(vdupq_n_u64(fixed));
    let mut bytes = src.as_flattened();
    let mut used = 0;
    for dst in out.chunks_exact_mut(4) {
        let Some(input) = bytes.first_chunk::<16>() else { break; };
        // SAFETY: input is a 16-byte slice. Each unaligned store
        // covers two of the four complete RGBA16 destination pixels.
        unsafe {
            let packed = vld1q_u8(input.as_ptr());
            let p = dst.as_mut_ptr();
            vst1q_u8(p.cast(), vorrq_u8(bias, vqtbl1q_u8(packed, first)));
            vst1q_u8(p.add(2).cast(), vorrq_u8(bias, vqtbl1q_u8(packed, second)));
        }
        bytes = &bytes[4*N..];
        used += 4;
    }
    used
}
