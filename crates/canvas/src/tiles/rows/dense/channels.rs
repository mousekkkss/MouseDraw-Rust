//! Exact byte planes for grayscale and mixed-depth RGB. Channels may
//! share a byte only when they agree at every sample. This is internal
//! immutable storage for constant coverage, never a project encoding.
use super::*;
#[cfg(all(target_endian = "little", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod shuffle;

// The factor for an input byte has a 1 at the start of each destination
// byte. These byte lanes are disjoint. Multiplying by 0..255 duplicates
// the value into exactly those lanes with no carry or overlap.
pub(super) struct Channels {
    fixed: u64,
    spread: [u64; 4],
    data: Data,
}

enum Data {
    Two(Box<[[u8; 2]]>),
    Three(Box<[[u8; 3]]>),
    Four(Box<[[u8; 4]]>),
}

#[inline]
fn bytes([r, g, b, _]: Color) -> [u8; 6] {
    let [r0, r1] = r.to_le_bytes();
    let [g0, g1] = g.to_le_bytes();
    let [b0, b1] = b.to_le_bytes();
    [r0, r1, g0, g1, b0, b1]
}

#[inline]
fn decode<const N: usize>(fixed: u64, spread: &[u64; 4], source: [u8; N]) -> Color {
    let mut word = fixed;
    for i in 0..N {
        word |= spread[i] * u64::from(source[i]);
    }
    [word as u16, (word >> 16) as u16, (word >> 32) as u16, (word >> 48) as u16]
}

impl Channels {
    pub(super) fn pack(src: &[Color]) -> Option<Box<Self>> {
        // A cheap rejection path for ordinary 16-bit photos. A collision
        // here can only cost a failed verification below. Use distant rows
        // as well as neighbouring pixels in case the corners are flat.
        let mut tags = [0_u64; 6];
        for i in [0, 1, SIDE / 2, PIXELS/3, PIXELS/2 + 11, PIXELS*3/4, PIXELS-2, PIXELS-1] {
            let rgb = bytes(src[i]);
            for j in 0..6 { tags[j] = tags[j] << 8 | u64::from(rgb[j]); }
        }
        let mut fixed = u64::from(src[0][3]) << 48;
        let mut spread = [0; 4];
        let mut pick = [0; 4];
        let mut used = 0;
        for (i, &tag) in tags.iter().enumerate() {
            let shift = i * 8;
            let value = tag & 255;
            if tag == value * 0x0101_0101_0101_0101 {
                fixed |= value << shift;
                continue;
            }
            let slot = match pick[..used].iter().position(|&index| tags[index] == tag) {
                Some(slot) => slot,
                None if used < pick.len() => {
                    pick[used] = i;
                    used += 1;
                    used - 1
                }
                _ => return None,
            };
            spread[slot] |= 1 << shift;
        }

        fn verified<const N: usize>(src: &[Color], fixed: u64, spread: &[u64; 4],
                                    pick: &[usize; 4]) -> Option<Box<[[u8; N]]>> {
            let mut output = Vec::new();
            output.try_reserve_exact(PIXELS).ok()?;
            #[cfg(all(target_arch = "x86_64", target_endian = "little"))]
            if std::is_x86_feature_detected!("ssse3") {
                output.resize(src.len(), [0; N]);
                // SAFETY: checked the target feature here.
                return unsafe { shuffle::encode(fixed, spread, pick, src, &mut output) }
                    .then(|| output.into_boxed_slice());
            }
            #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
            if std::arch::is_aarch64_feature_detected!("neon") {
                output.resize(src.len(), [0; N]);
                // SAFETY: checked the target feature here.
                return unsafe { shuffle::encode(fixed, spread, pick, src, &mut output) }
                    .then(|| output.into_boxed_slice());
            }
            for &p in src {
                let input = bytes(p);
                let sample = std::array::from_fn(|k| input[pick[k]]);
                if decode(fixed, spread, sample) != p { return None; }
                output.push(sample);
            }
            Some(output.into_boxed_slice())
        }
        let data = match used {
            0..=2 => Data::Two(verified(src, fixed, &spread, &pick)?),
            3 => Data::Three(verified(src, fixed, &spread, &pick)?),
            _ => Data::Four(verified(src, fixed, &spread, &pick)?),
        };
        Some(Box::new(Self { fixed, spread, data }))
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + match &self.data {
            Data::Two(v) => 2 * v.len(),
            Data::Three(v) => 3 * v.len(),
            Data::Four(v) => 4 * v.len(),
        }
    }

    #[inline]
    pub(super) fn pixel(&self, at: usize) -> Color {
        match &self.data {
            Data::Two(src) => decode(self.fixed, &self.spread, src[at]),
            Data::Three(src) => decode(self.fixed, &self.spread, src[at]),
            Data::Four(src) => decode(self.fixed, &self.spread, src[at]),
        }
    }

    pub(super) fn fill(&self, at: usize, out: &mut [Color]) {
        #[inline]
        fn write<const N: usize>(fixed: u64, spread: &[u64; 4], src: &[[u8; N]], out: &mut [Color]) {
            #[allow(unused_mut)]
            let mut skip = 0;
            if src.len() >= 16 {
                #[cfg(all(target_arch = "x86_64", target_endian = "little"))]
                if std::is_x86_feature_detected!("ssse3") {
                    // SAFETY: checked the target feature here.
                    skip = unsafe { shuffle::expand(fixed, spread, src, out) };
                }
                #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
                if std::arch::is_aarch64_feature_detected!("neon") {
                    // SAFETY: checked the target feature here.
                    skip = unsafe { shuffle::expand(fixed, spread, src, out) };
                }
            }
            for (p, &sample) in out[skip..].iter_mut().zip(&src[skip..]) {
                *p = decode(fixed, spread, sample);
            }
        }
        let range = at..at + out.len();
        match &self.data {
            Data::Two(src) => write(self.fixed, &self.spread, &src[range], out),
            Data::Three(src) => write(self.fixed, &self.spread, &src[range], out),
            Data::Four(src) => write(self.fixed, &self.spread, &src[range], out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check_subspans(packed: &Channels, src: &[Color]) {
        let guard = [0x1234; 4];
        for n in 0..=2 * SIDE {
            let mut output = [guard; 2 * SIDE + 2];
            for start in [3, PIXELS - n] {
                packed.fill(start, &mut output[1..1+n]);
                assert_eq!(output[1..1+n], src[start..start+n]);
                assert_eq!(output[0], guard);
                assert!(output[1+n..].iter().all(|&p| p == guard));
            }
        }
    }

    #[test]
    fn repeated_bytes_cover_grayscale_permutations_and_hidden_colors() {
        for alpha in [0, 444, u16::MAX] {
            let src: Vec<_> = (0..PIXELS).map(|i| {
                let gray = (i as u16).wrapping_mul(40511);
                [gray, gray, gray, alpha]
            }).collect();
            let packed = Channels::pack(&src).unwrap();
            assert!(packed.bytes() < 3*PIXELS);
            let mut out = vec![CLEAR; PIXELS];
            packed.fill(0, &mut out);
            assert!(src == out);
            check_subspans(&packed, &src);
            for width in [3, 4] {
                for rotate in 0..6 {
                    let mut pages: Vec<_> = (0..PIXELS).map(|i| {
                        let sample = (i as u32).wrapping_mul(0x5e83_73cb).to_le_bytes();
                        let mut data: [u8; 6] = std::array::from_fn(|j| sample[j%width]);
                        data.rotate_left(rotate);
                        let color = |k: usize| u16::from_le_bytes([data[k],data[k+1]]);
                        [color(0),color(2),color(4),alpha]
                    }).collect();
                    let packed = Channels::pack(&pages).unwrap();
                    assert!(packed.bytes() < (width+1)*PIXELS);
                    packed.fill(3, &mut out[3..]);
                    assert!(pages[3..] == out[3..]);
                    assert_eq!(packed.pixel(PIXELS-1), pages[PIXELS-1]);
                    check_subspans(&packed, &pages);
                    // Neither an unsampled layout violation nor an alpha
                    // discrepancy may survive the full verification pass.
                    let j = PIXELS - 5;
                    let index = (6-rotate)%6;
                    pages[j][index/2] ^= 1 << (8*(index%2));
                    assert!(Channels::pack(&pages).is_none());
                    pages[j][index/2] ^= 1 << (8*(index%2));
                    pages[j][3] ^= 1;
                    assert!(Channels::pack(&pages).is_none());
                }
            }
        }
    }
}
