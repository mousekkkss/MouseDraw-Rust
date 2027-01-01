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

// Compose the extraction and inverse masks once per page. The inverse
// uses the original sample as its table, so the stored bytes and their
// proof can be computed at the same time. Never skip the final word.
fn packing<const N: usize>(pick: &[usize; 4], spread: &[u64; 4]) -> [[u8; 16]; 3] {
    assert!((2..=4).contains(&N));
    let mut exact = [128; 16];
    let mut lo = [128; 16];
    let mut hi = [128; 16];
    for base in 0..2 {
        for slot in 0..N {
            let lane = (base*8 + pick[slot]) as u8;
            lo[base*N + slot] = lane;
            hi[(base+2)*N + slot] = lane;
            for b in 0..6 {
                if spread[slot] & (1 << (b*8)) != 0 { exact[base*8 + b] = lane; }
            }
        }
    }
    [lo, hi, exact]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
pub(super) fn encode<const N: usize>(fixed: u64, spread: &[u64; 4], pick: &[usize; 4],
                                    src: &[Color], dst: &mut [[u8; N]]) -> bool {
    use std::arch::x86_64::*;
    assert_eq!(src.len(), dst.len());
    assert_eq!(src.len() % 4, 0);
    // SAFETY: the three masks all contain 16 bytes.
    let [lo, hi, verify] = packing::<N>(pick, spread)
        .map(|mask| unsafe { _mm_loadu_si128(mask.as_ptr().cast()) });
    let bias = _mm_set1_epi64x(fixed as i64);
    let mut delta = _mm_setzero_si128();
    let mut tmp = [0u8; 16];
    for (q, out) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        // SAFETY: two unaligned 16-byte reads cover exactly four
        // consecutive RGBA16 samples. The temporary is also 16 bytes.
        unsafe {
            let a = _mm_loadu_si128(q.as_ptr().cast());
            let b = _mm_loadu_si128(q.as_ptr().add(2).cast());
            let x = _mm_xor_si128(a, _mm_or_si128(bias, _mm_shuffle_epi8(a, verify)));
            let y = _mm_xor_si128(b, _mm_or_si128(bias, _mm_shuffle_epi8(b, verify)));
            delta = _mm_or_si128(delta, _mm_or_si128(x, y));
            let pair = _mm_or_si128(_mm_shuffle_epi8(a, lo), _mm_shuffle_epi8(b, hi));
            _mm_storeu_si128(tmp.as_mut_ptr().cast(), pair);
        }
        out.as_flattened_mut().copy_from_slice(&tmp[..4*N]);
    }
    _mm_movemask_epi8(_mm_cmpeq_epi8(delta, _mm_setzero_si128())) == 0xffff
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
pub(super) fn encode<const N: usize>(fixed: u64, spread: &[u64; 4], pick: &[usize; 4],
                                    src: &[Color], dst: &mut [[u8; N]]) -> bool {
    use std::arch::aarch64::*;
    assert_eq!(src.len(), dst.len());
    assert_eq!(src.len() % 4, 0);
    // SAFETY: the three masks all contain 16 bytes.
    let [lo, hi, verify] = packing::<N>(pick, spread)
        .map(|mask| unsafe { vld1q_u8(mask.as_ptr()) });
    let bias = vreinterpretq_u8_u64(vdupq_n_u64(fixed));
    let mut delta = vdupq_n_u8(0);
    let mut tmp = [0u8; 16];
    for (q, out) in src.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
        // SAFETY: two unaligned 16-byte reads cover exactly four
        // consecutive RGBA16 samples. The temporary is also 16 bytes.
        unsafe {
            let a = vld1q_u8(q.as_ptr().cast());
            let b = vld1q_u8(q.as_ptr().add(2).cast());
            let x = veorq_u8(a, vorrq_u8(bias, vqtbl1q_u8(a, verify)));
            let y = veorq_u8(b, vorrq_u8(bias, vqtbl1q_u8(b, verify)));
            delta = vorrq_u8(delta, vorrq_u8(x, y));
            let pair = vorrq_u8(vqtbl1q_u8(a, lo), vqtbl1q_u8(b, hi));
            vst1q_u8(tmp.as_mut_ptr(), pair);
        }
        out.as_flattened_mut().copy_from_slice(&tmp[..4*N]);
    }
    vmaxvq_u8(delta) == 0
}
