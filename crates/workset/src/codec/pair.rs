//! Exact two-channel pages in the temporary spool. Each pixel contributes
//! two little-endian words. A four-byte constant pair and a lane mask follow
//! the stream, so even unaligned buffers have the same byte representation.
use super::{BAD, BYTES, PIXELS, workspace};

#[cfg(test)]
mod tests;

const BODY: usize = PIXELS * 4;
pub(super) const SIZE: usize = BODY + 5;
type Word = [u8; 2];
type Pixel = [Word; 4];
type Pair = [Word; 2];
const ZERO: Word = [0; 2];
const CLEAR: Pixel = [ZERO; 4];

// Bits 0..3 mark the two stored lanes. Bit 4 permits a zero-alpha pair
// to stand for transparent black, only for the three color/alpha layouts.
const RG: u8 = 3;
const RB: u8 = 5;
const GB: u8 = 6;
const RA: u8 = 9;
const GA: u8 = 10;
const BA: u8 = 12;
const GLAZE: u8 = 16;
const R_CLEAR: u8 = RA | GLAZE;
const G_CLEAR: u8 = GA | GLAZE;
const B_CLEAR: u8 = BA | GLAZE;

#[inline]
fn lanes(changed: u64) -> u8 {
    u8::from(changed as u16 != 0)
        | (u8::from((changed >> 16) as u16 != 0) << 1)
        | (u8::from((changed >> 32) as u16 != 0) << 2)
        | (u8::from(changed >> 48 != 0) << 3)
}

fn layout(src: &[Pixel]) -> Option<(u8, Pixel)> {
    let &base = src.iter().find(|&&p| p != CLEAR)?;
    let first = u64::from_le_bytes(bytemuck::cast(base));
    let mut changed = 0;
    let mut clear = false;
    let mut hidden = false;
    // Check both edges early. A single hidden color can rule out a glaze
    // while ordinary storage is still possible, so test both conditions.
    // Acceptance still requires visiting every pixel exactly once here.
    let mut chunks = src.chunks(64);
    while let Some(front) = chunks.next() {
        for chunk in [front, chunks.next_back().unwrap_or_default()] {
            for &pixel in chunk {
                let v = u64::from_le_bytes(bytemuck::cast(pixel));
                clear |= v == 0;
                hidden |= (v != 0) & (v >> 48 == 0);
                changed |= if v == 0 { 0 } else { first ^ v };
            }
        }
        let varied = lanes(changed);
        if varied.count_ones() > 2 || (clear && (hidden || (varied & 7).count_ones() > 1)
            && lanes(changed | first).count_ones() > 2)
        {
            return None;
        }
    }
    // Prefer ordinary storage even for invisible colors. A clear pixel
    // changes every nonzero lane of the reference pixel in that mode.
    let mask = match lanes(changed | if clear { first } else { 0 }) {
        1 | 2 | RG => RG,
        4 | RB => RB,
        8 | RA => RA,
        GB => GB,
        GA => GA,
        BA => BA,
        _ if clear && !hidden => match lanes(changed) & 7 {
            1 => R_CLEAR,
            2 => G_CLEAR,
            4 => B_CLEAR,
            _ => return None,
        },
        _ => return None,
    };
    Some((mask, base))
}

fn extract<const X: usize, const Y: usize>(src: &[Pixel], dst: &mut [Pair]) {
    for (to, p) in dst.iter_mut().zip(src) { *to = [p[X], p[Y]]; }
}

pub(super) fn pack(raw: &[u8], dst: &mut Vec<u8>) -> bool {
    if raw.len() != BYTES { return false; }
    let src: &[Pixel] = bytemuck::cast_slice(raw);
    let Some((mask, [r, g, b, a])) = layout(src) else { return false; };
    // Do not touch a previously encoded candidate until we can finish.
    if !workspace(dst, SIZE) { return false; }
    let pairs: &mut [Pair] = bytemuck::cast_slice_mut(&mut dst[..BODY]);
    let fixed = match mask {
        RG => { extract::<0, 1>(src, pairs); [b, a] }
        RB => { extract::<0, 2>(src, pairs); [g, a] }
        GB => { extract::<1, 2>(src, pairs); [r, a] }
        RA | R_CLEAR => { extract::<0, 3>(src, pairs); [g, b] }
        GA | G_CLEAR => { extract::<1, 3>(src, pairs); [r, b] }
        BA | B_CLEAR => { extract::<2, 3>(src, pairs); [r, g] }
        _ => unreachable!(),
    };
    dst[BODY..BODY + 4].copy_from_slice(bytemuck::bytes_of(&fixed));
    dst[BODY + 4] = mask;
    true
}

fn fill<const GLAZED: bool>(
    pairs: &[Pair], pixels: &mut [Pixel], make: impl Fn(Word, Word) -> Pixel,
) -> Result<(), String> {
    for (dst, &[x, y]) in pixels.iter_mut().zip(pairs) {
        *dst = if GLAZED && y == ZERO {
            if x != ZERO { return Err(BAD.into()); }
            CLEAR
        } else { make(x, y) };
    }
    Ok(())
}

pub(super) fn expand(data: &[u8], raw: &mut [u8]) -> Result<(), String> {
    if data.len() != SIZE || raw.len() != BYTES { return Err(BAD.into()); }
    let pairs: &[Pair] = bytemuck::cast_slice(&data[..BODY]);
    let pixels: &mut [Pixel] = bytemuck::cast_slice_mut(raw);
    let [u, v]: Pair = *bytemuck::from_bytes(&data[BODY..BODY + 4]);
    match data[BODY + 4] {
        RG => fill::<false>(pairs, pixels, |x, y| [x, y, u, v]),
        RB => fill::<false>(pairs, pixels, |x, y| [x, u, y, v]),
        GB => fill::<false>(pairs, pixels, |x, y| [u, x, y, v]),
        RA => fill::<false>(pairs, pixels, |x, y| [x, u, v, y]),
        GA => fill::<false>(pairs, pixels, |x, y| [u, x, v, y]),
        BA => fill::<false>(pairs, pixels, |x, y| [u, v, x, y]),
        R_CLEAR => fill::<true>(pairs, pixels, |x, y| [x, u, v, y]),
        G_CLEAR => fill::<true>(pairs, pixels, |x, y| [u, x, v, y]),
        B_CLEAR => fill::<true>(pairs, pixels, |x, y| [u, v, x, y]),
        _ => Err(BAD.into()),
    }
}
