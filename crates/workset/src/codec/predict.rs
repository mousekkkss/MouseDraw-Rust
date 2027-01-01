//! Reversible horizontal residuals for partially transparent, slowly
//! changing RGBA16 pages. This format exists only inside a scratch spool.
//! Blocks start on whole bytes. No lookup or prior revision is needed.
use super::*;

type Pixel = [u16; 4];
const N: usize = 16;
const GROUPS: usize = SIDE / N;

#[inline]
fn zigzag(v: u16) -> u16 {
    (v << 1) ^ ((v as i16 >> 15) as u16)
}

#[inline]
fn deltas(start: Pixel, input: &[Pixel; N], words: &mut [[u16; N]; 4]) -> [u8; 4] {
    let mut prev = start;
    let mut used = [0u16; 4];
    for (i, &p) in input.iter().enumerate() {
        for k in 0..4 {
            let v = p[k].wrapping_sub(prev[k]);
            let z = zigzag(v);
            words[k][i] = z;
            used[k] |= z;
        }
        prev = p;
    }
    used.map(|mask| (16 - mask.leading_zeros()) as u8)
}

// Eight residuals occupy exactly 'bits' bytes without cross-block padding.
// Each shift of a four-word half stays below 64, including 16-bit escapes.
#[inline]
fn join(v: &[u16], b: usize) -> u128 {
    let four = |j: usize| u64::from(v[j])
        | (u64::from(v[j+1]) << b)
        | (u64::from(v[j+2]) << (2*b))
        | (u64::from(v[j+3]) << (3*b));
    u128::from(four(0)) | (u128::from(four(4)) << (4*b))
}

#[inline]
fn split(src: &[u8], dst: &mut [u16], b: usize) {
    // Read straight from the span, including unused high bits of the
    // next code if present. The low b bits of each word are independent.
    let bytes = if let Some(block) = src.first_chunk::<16>() {
        *block
    } else {
        let mut tmp = [0u8;16];
        tmp[..b].copy_from_slice(&src[..b]);
        tmp
    };
    let v = u128::from_le_bytes(bytes);
    let mask = (1u64 << b) - 1;
    for (i, part) in [v as u64, (v >> (4*b)) as u64].into_iter().enumerate() {
        for k in 0..4 {
            dst[4*i+k] = ((part >> (k*b)) & mask) as u16;
        }
    }
}

// The two stored lanes are exact even at clear pixels. Four intra-group
// differences per lane give a lower bound on the actual maximum bit width.
// Omitted lanes, edges and the first sample can only increase this cost.
// This avoids a full residual encode of high-entropy color/alpha pairs.
fn pair_wins(data: &[u8]) -> bool {
    let Ok(pairs) = bytemuck::try_cast_slice::<u8, [u16; 2]>(&data[..PIXELS * 4])
        else { return false; };
    let mut minimum = SIDE * (8 + GROUPS * 4);
    for block in pairs.chunks_exact(N) {
        let mut used = [0u16; 2];
        for i in 1..5 {
            for k in 0..2 {
                used[k] |= zigzag(block[i][k].wrapping_sub(block[i - 1][k]));
            }
        }
        minimum += 2 * (32 - used[0].leading_zeros() - used[1].leading_zeros()) as usize;
    }
    minimum >= pair::SIZE
}

fn probe(src: &[u8], limit: usize) -> Option<(&[Pixel], bool)> {
    let limit = limit.min(BYTES);
    if limit < BYTES / 3 || src.len() != BYTES || !cfg!(target_endian="little") {
        return None;
    }
    let pixels: &[Pixel] = bytemuck::try_cast_slice(src).ok()?;
    let mut words = [[0;N];4];
    // A fixed sample only chooses whether to attempt the encode. Noise,
    // existing compact masks and unrelated pixels retain the original path.
    let mut sample = 0;
    for i in 0..16 {
        let at = (i * 8 + 3) * SIDE + (i * 5 % GROUPS) * N;
        let values = (&pixels[at..at+N]).try_into().ok()?;
        let prior = pixels[at - usize::from(at % SIDE != 0)];
        sample += deltas(prior, values, &mut words).iter().map(|&v| usize::from(v)).sum::<usize>();
    }
    let worthwhile = |size: usize| sample * BYTES < 16 * 4 * 16 * size.saturating_sub(BYTES/20);
    // The original threshold decides eligibility. The second comparison
    // only orders the trials and must never discard a candidate.
    worthwhile(limit).then(|| (pixels, worthwhile(pair::SIZE)))
}

pub(super) fn choose(
    src: &[u8], packed: &mut Vec<u8>, dst: &mut Vec<u8>, limit: usize, compact: bool,
) -> Option<(Encoding, usize)> {
    let prediction = |n| (Encoding::Predict, n);
    let pair_candidate = (Encoding::Pair16, pair::SIZE);
    let plan = if compact { probe(src, limit) } else { None };
    let Some((pixels, smooth)) = plan else {
        return (limit > pair::SIZE && pair::pack(src, packed)).then_some(pair_candidate);
    };
    if limit <= pair::SIZE { return encode(pixels, dst, limit).map(prediction); }
    if smooth {
        // A completed shorter prediction wins without ever scanning,
        // extracting or hashing an intermediate pair. Start with the same
        // small allocation as a pair-first trial unless more is available.
        let cap = if dst.capacity() >= limit { limit } else { pair::SIZE };
        let predicted = encode(pixels, dst, cap);
        if let Some(n) = predicted && n < pair::SIZE { return Some(prediction(n)); }
        // Snappy may have been unable to reserve anything. An unsuccessful
        // pair probe never mutates its destination, so a larger prediction
        // can safely lend its buffer without losing the fallback.
        if packed.capacity() < pair::SIZE && dst.capacity() >= pair::SIZE {
            if pair::pack(src, dst) {
                std::mem::swap(packed, dst);
                return Some(pair_candidate);
            }
        } else if pair::pack(src, packed) { return Some(pair_candidate); }
        // The sample was optimistic and no pair exists. Preserve predictions
        // larger than a pair that still beat the original candidate.
        if cap == limit { return predicted.map(prediction); }
        return encode(pixels, dst, limit).map(prediction);
    }
    if pair::pack(src, packed) {
        if !pair_wins(packed) && let Some(n) = encode(pixels, dst, pair::SIZE) {
            return Some(prediction(n));
        }
        return Some(pair_candidate);
    }
    encode(pixels, dst, limit).map(prediction)
}

// Reference ordering for byte-for-byte comparisons with pair-first trials.
#[cfg(test)]
pub(super) fn pack(
    src: &[u8], dst: &mut Vec<u8>, limit: usize, paired: Option<&[u8]>,
) -> Option<usize> {
    let (pixels, _) = probe(src, limit)?;
    let limit = if let Some(data) = paired {
        if pair_wins(data) { return None; }
        limit.min(pair::SIZE)
    } else { limit };
    encode(pixels, dst, limit)
}

fn encode(pixels: &[Pixel], dst: &mut Vec<u8>, limit: usize) -> Option<usize> {
    // Optional compression. A failed attempt leaves the original codec
    // result untouched and usable under the same disk quota.
    if !workspace(dst, limit) { return None; }
    let mut words = [[0;N];4];
    let mut pos = 0;
    for row in pixels.chunks_exact(SIDE) {
        if pos + 8 >= limit { return None; }
        let mut prev = row[0];
        dst[pos..pos+8].copy_from_slice(bytemuck::bytes_of(&prev));
        pos += 8;
        for block in row.chunks_exact(N) {
            let data: &[Pixel; N] = block.try_into().ok()?;
            let widths = deltas(prev, data, &mut words);
            prev = data[N-1];
            let count = 4 + 2 * widths.iter().map(|&b| usize::from(b)).sum::<usize>();
            if pos + count >= limit { return None; }
            dst[pos..pos+4].copy_from_slice(&widths);
            pos += 4;
            for (w, bytes) in widths.into_iter().zip(&words) {
                if w == 0 { continue; }
                let b = usize::from(w);
                for v in bytes.chunks_exact(8) {
                    let word = join(v,b).to_le_bytes();
                    if let Some(bytes) = dst[pos..].first_chunk_mut::<16>() {
                        // Scratch is private until the exact prefix length
                        // is returned. The next word replaces the high bytes.
                        *bytes = word;
                    } else {
                        dst[pos..pos+b].copy_from_slice(&word[..b]);
                    }
                    pos += b;
                }
            }
        }
    }
    Some(pos)
}

pub(super) fn expand(mut data: &[u8], raw: &mut [u8]) -> Result<(), String> {
    if raw.len() != BYTES || data.len() >= BYTES { return Err(BAD.into()); }
    let mut words = [[0; N];4];
    for row in raw.chunks_exact_mut(SIDE * 8) {
        let Some((head, rest)) = data.split_at_checked(8) else { return Err(BAD.into()); };
        let mut prev: Pixel = std::array::from_fn(|k| u16::from_le_bytes([head[k*2], head[k*2+1]]));
        data = rest;
        for block in row.chunks_exact_mut(N*8) {
            let Some((widths, rest)) = data.split_at_checked(4) else { return Err(BAD.into()); };
            data = rest;
            for (&width, ch) in widths.iter().zip(&mut words) {
                if width == 0 { ch.fill(0); continue; }
                let b = usize::from(width);
                if b > 16 || data.len() < 2*b { return Err(BAD.into()); }
                split(data, &mut ch[..8], b);
                split(&data[b..], &mut ch[8..], b);
                data = &data[2*b..];
            }
            let out: &mut [[u8; 8]; N] = bytemuck::from_bytes_mut(block);
            for i in 0..N {
                let z = [words[0][i], words[1][i], words[2][i], words[3][i]];
                for k in 0..4 {
                    prev[k] = prev[k].wrapping_add((z[k] >> 1) ^ (z[k] & 1).wrapping_neg());
                }
                out[i] = bytemuck::cast(prev.map(u16::to_le));
            }
        }
    }
    if !data.is_empty() { return Err(BAD.into()); }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_width_roundtrips_wrapping_signed_and_hidden_samples() {
        for b in 0..=16usize {
            let mask = ((1u32 << b) - 1) as u16;
            let values: [u16;8] = std::array::from_fn(|i| (i as u16).wrapping_mul(65531) & mask);
            let mut decoded = [5;8];
            split(&join(&values,b).to_le_bytes()[..b], &mut decoded,b);
            assert_eq!(values,decoded);
            let mut noisy = [0xff; 23];
            noisy[..b].copy_from_slice(&join(&values,b).to_le_bytes()[..b]);
            split(&noisy,&mut decoded,b);
            assert_eq!(values,decoded);
        }
        if cfg!(target_endian="big") { return; }
        let data: Vec<Pixel> = (0..PIXELS).map(|i| {
            let t = i as u16;
            [t.wrapping_mul(5), !t, if i%151 == 0 { 32768 } else { 1021 },
                if i%147 == 0 { 0 } else { t.wrapping_mul(31) }]
        }).collect();
        let src = bytemuck::cast_slice(&data);
        let mut bytes = Vec::new();
        let n = pack(src, &mut bytes, BYTES, None).unwrap();
        assert!(n < BYTES*3/4);
        let mut dst = vec![0; BYTES];
        expand(&bytes[..n],&mut dst).unwrap();
        assert!(dst == src);
        for cut in [0,7,10,n/2,n-1,n+1] { assert!(expand(&bytes[..cut],&mut dst).is_err()); }
        bytes[8] = 17;
        assert!(expand(&bytes[..n], &mut dst).is_err());
        assert!(pack(src, &mut bytes, n, None).is_none());
    }
}
