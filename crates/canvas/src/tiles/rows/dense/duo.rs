//! A mixed pigment may vary in two channels while the other two are
//! constant across the entire tile. Keep word pairs, including at alpha
//! zero. The compact form is read-only. Editing follows the regular COW
//! path, so a subsequent color or alpha can never be clipped to a range.
use super::*;

#[derive(Clone, Copy)]
pub(super) enum Order { Rg, Rb, Ra, Gb, Ga, Ba, RedInk, GreenInk, BlueInk }

impl Order {
    /// Two RGB channels can stay identical when the next glaze changes
    /// just the third. A zero alpha denotes exactly transparent black in
    /// these three variants only. All other hidden colors use the normal
    /// encodings, including the existing alpha pairs above.
    pub(super) fn glaze(old: [u16; 3], new: [u16; 3]) -> Option<(Self, [u16; 2])> {
        let [r, g, b] = old;
        match (r != new[0], g != new[1], b != new[2]) {
            (true, false, false) => Some((Self::RedInk, [g, b])),
            (false, true, false) => Some((Self::GreenInk, [r, b])),
            (false, false, true) => Some((Self::BlueInk, [r, g])),
            _ => None,
        }
    }

    pub(super) fn channel(self) -> Option<usize> {
        match self {
            Self::RedInk => Some(0),
            Self::GreenInk => Some(1),
            Self::BlueInk => Some(2),
            _ => None,
        }
    }

    /// An active tile is nonempty by construction. A span that might
    /// clear the last painted word must go through the raw/prune path.
    pub(super) fn accepts(self, fixed: [u16; 2], src: &[Color]) -> bool {
        let matches = |i: usize, j: usize| {
            let mut visible = false;
            let mut ok = true;
            for p in src {
                let live = p[3] != 0;
                visible |= live;
                ok &= (live & ([p[i], p[j]] == fixed)) | (*p == CLEAR);
            }
            ok & visible
        };
        match self {
            Self::RedInk => matches(1, 2),
            Self::GreenInk => matches(0, 2),
            Self::BlueInk => matches(0, 1),
            _ => false,
        }
    }

    /// A parked live pair must also fit in its charged bytes after a
    /// cold decode. Re-derive the representation from all decoded words.
    pub(super) fn identify(src: &[Color]) -> Option<(Self, [u16; 2])> {
        let first = src.iter().find(|p| **p != CLEAR)?;
        let other = src.iter().find(|p| **p != CLEAR && p[..3] != first[..3])?;
        let rgb = |p: &Color| [p[0], p[1], p[2]];
        let (order, fixed) = Self::glaze(rgb(first), rgb(other))?;
        order.accepts(fixed, src).then_some((order, fixed))
    }

    pub(super) fn pack(src: &[Color], transient: bool) -> Option<Samples> {
        // Select a pair from the first two differences. A third
        // difference can only rule out compression, even at the last
        // pixel. Validate the chosen constants over the complete page.
        let first = src[0];
        let mut varying = 0u8;
        for p in &src[1..] {
            varying |= u8::from(p[0] != first[0])
                | u8::from(p[1] != first[1]) << 1
                | u8::from(p[2] != first[2]) << 2
                | u8::from(p[3] != first[3]) << 3;
            if varying.count_ones() >= 2 { break; }
        }
        match varying {
            1..=3 => Self::Rg.store::<0,1,2,3>(src, transient),
            4 | 5 => Self::Rb.store::<0,2,1,3>(src, transient),
            8 | 9 => Self::Ra.store::<0,3,1,2>(src, transient),
            6 => Self::Gb.store::<1,2,0,3>(src, transient),
            10 => Self::Ga.store::<1,3,0,2>(src, transient),
            12 => Self::Ba.store::<2,3,0,1>(src, transient),
            _ => None,
        }
    }

    fn store<const X: usize, const Y: usize, const U: usize, const V: usize>(
        self, src: &[Color], transient: bool,
    ) -> Option<Samples> {
        let fixed = [src[0][U], src[0][V]];
        if !src.iter().all(|p| [p[U], p[V]] == fixed) { return None; }
        let words = packed_plane(src, transient, |p| [p[X], p[Y]])?;
        Some(Samples::Pair(self, fixed, words))
    }

    #[inline]
    pub(super) fn pixel(self, [j, k]: [u16; 2], [x, y]: [u16; 2]) -> Color {
        match self {
            Self::Rg => [x, y, j, k],
            Self::Rb => [x, j, y, k],
            Self::Ra => [x, j, k, y],
            Self::Gb => [j, x, y, k],
            Self::Ga => [j, x, k, y],
            Self::Ba => [j, k, x, y],
            Self::RedInk | Self::GreenInk | Self::BlueInk if y == 0 => CLEAR,
            Self::RedInk => [x, j, k, y],
            Self::GreenInk => [j, x, k, y],
            Self::BlueInk => [j, k, x, y],
        }
    }

    #[inline]
    pub(super) fn fill(self, fixed: [u16; 2], src: &[[u16; 2]], dst: &mut [Color]) {
        // Dispatch once per contiguous range, also on ARM.
        let mut copy = |order: Self| {
            for (p, &xy) in dst.iter_mut().zip(src) {
                *p = order.pixel(fixed, xy);
            }
        };
        match self {
            Self::Rg => copy(Self::Rg),
            Self::Rb => copy(Self::Rb),
            Self::Ra => copy(Self::Ra),
            Self::Gb => copy(Self::Gb),
            Self::Ga => copy(Self::Ga),
            Self::Ba => copy(Self::Ba),
            Self::RedInk => copy(Self::RedInk),
            Self::GreenInk => copy(Self::GreenInk),
            Self::BlueInk => copy(Self::BlueInk),
        }
    }

    pub(super) fn alpha(self, fixed: [u16; 2], src: &[[u16; 2]], dst: &mut [u16]) {
        match self {
            Self::Ra | Self::Ga | Self::Ba | Self::RedInk | Self::GreenInk | Self::BlueInk => {
                for (out, pair) in dst.iter_mut().zip(src) { *out = pair[1]; }
            }
            Self::Rg | Self::Rb | Self::Gb => dst.fill(fixed[1]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn transient_planes_keep_hidden_words_and_account_for_their_handles() {
        fn metadata(tile: &Tile) -> usize {
            let Some(Storage::Dense(page)) = tile.storage() else { panic!("expected dense page") };
            let samples = page.encoded.read().unwrap();
            match samples.as_ref().unwrap() {
                Samples::Alpha(_, words) => words.metadata_bytes(),
                Samples::Pair(_, _, words) => words.metadata_bytes(),
                _ => panic!("expected an A16 or two-channel plane"),
            }
        }
        for kind in 0..4 {
            let values: Vec<Color> = (0..PIXELS).map(|i| {
                let a = (i as u16).wrapping_mul(2717);
                let b = (i as u16).wrapping_mul(3911);
                match kind {
                    0 => [71, 11, 13, a],
                    1 => [71, 11, b, a],
                    2 if a == 0 => CLEAR,
                    2 => [71, 11, b, a],
                    _ => [a, b, 13, 0],
                }
            }).collect();
            let ordinary = Tile::compact_samples(&values, true).unwrap();
            let restored = Tile::compact_transient_samples(&values).unwrap();
            let payload = PIXELS * if kind == 0 { 2 } else { 4 };
            assert_eq!(metadata(&ordinary), 0);
            assert_eq!(ordinary.buffer_bytes(), size_of::<Dense>() + payload);
            assert_eq!(restored.buffer_bytes(), ordinary.buffer_bytes() + metadata(&restored));
            assert!(restored.buffer_bytes() <= ordinary.buffer_bytes() + 512);
            assert!(restored.matches_pixels(&values));
            assert!(restored.contiguous_pixels().is_none());
            let mut view = Tiles::default();
            let original = Arc::new(restored);
            view.set([0, 0], Some(original.clone()));
            view.row_mut(0, 0, EDGE)[0] = [5; 4];
            assert_eq!(view.pixel(0, 0), [5; 4]);
            assert!(original.matches_pixels(&values));
        }
        assert!(Tile::compact_transient_samples(&[CLEAR]).is_none());
    }

    #[test]
    fn varying_lanes_round_trip_in_views_and_detach_on_edit() {
        for (a, b) in [(0,1),(0,2),(0,3),(1,2),(1,3),(2,3)] {
            let mut data: Vec<Color> = (0..PIXELS).map(|i| {
                let mut pixel = [511, 902, 389, 0];
                pixel[a] = (i as u16).wrapping_mul(173);
                pixel[b] = (i as u16).wrapping_mul(19011);
                pixel
            }).collect();
            let mut view = Tiles::default();
            let tile = Tile::compact_samples(&data, true).unwrap();
            let n = tile.buffer_bytes();
            assert!(n < 65 * 1024);
            let x = [127, 1, 0, 45, 1];
            let y = [17, 91, 127, 2];
            let mut samples = [CLEAR; 28];
            tile.copy_grid(&x, &y, 7, &mut samples);
            for (j, &row) in y.iter().enumerate() {
                let mut scratch = [CLEAR; SIDE];
                let sample = tile.sample_row(usize::from(row), &x, &mut scratch);
                for (k, &col) in x.iter().enumerate() {
                    let want = data[usize::from(row)*SIDE + usize::from(col)];
                    assert_eq!(samples[j*7+k], want);
                    assert_eq!(sample(k), want);
                }
            }
            let mut alpha = [0; 105];
            tile.copy_alpha_span(137, &mut alpha);
            assert!(data[137..242].iter().zip(alpha).all(|(p, v)| p[3] == v));
            assert_eq!(&*tile.read_pixels(), data);
            assert_eq!(tile.buffer_bytes(), n);
            let old = Arc::new(tile);
            view.set([0, 0], Some(old.clone()));
            view.row_mut(127, 127, 128)[0] = [367, 6021, 56842, 0];
            assert_eq!(old.pixels(), data);
            assert_eq!(view.pixel(127,127), [367, 6021, 56842, 0]);
            let c = (0..4).find(|&i| i != a && i != b).unwrap();
            data[PIXELS - 1][c] ^= 1;
            assert!(Order::pack(&data, false).is_none());
        }
    }
}
