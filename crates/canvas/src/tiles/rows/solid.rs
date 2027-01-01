//! Fully constant cold pages need neither a row index nor 128 copies
//! of a color until an API asks for a persistent borrowed span. The
//! full and row views are immutable. Hot scan, copy and mask readers
//! never populate them.
use super::*;

pub(in crate::tiles) struct Solid {
    pub(super) value: Color,
    pub(super) source: Option<std::sync::Weak<Tile>>,
    row: OnceLock<Box<[Color; SIDE]>>,
    pub(super) full: OnceLock<Box<[Color]>>,
}

impl Solid {
    pub(super) fn new(value: Color) -> Self {
        Self { value, source: None, row: OnceLock::new(), full: OnceLock::new() }
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + usize::from(self.row.get().is_some()) * size_of::<[Color; SIDE]>()
            + usize::from(self.full.get().is_some()) * BYTES
    }

    // A thumbnail can sample a constant page using one borrowed color.
    // Redirect valid columns to that color once, leaving the hot accessor
    // and its bounds checks identical for all other page representations.
    #[inline]
    pub(super) fn samples<'a>(
        &'a self, columns: &mut &'a [u8], scratch: &'a mut [Color; SIDE],
    ) -> &'a [Color] {
        static ORIGIN: [u8; SIDE] = [0; SIDE];
        if let Some(zeros) = ORIGIN.get(..columns.len()) {
            // Test eight local offsets at a time, including unaligned lists.
            let (blocks, tail) = columns.as_chunks::<8>();
            let bits = blocks.iter().fold(0u64, |bits, &block| bits | u64::from_ne_bytes(block));
            let outside = u64::from_ne_bytes([!((SIDE - 1) as u8); 8]);
            if bits & outside == 0 && tail.iter().all(|&x| usize::from(x) < SIDE) {
                *columns = zeros;
                return std::slice::from_ref(&self.value);
            }
        }
        // Overlong lists may legally contain duplicates. For a nonlocal
        // column preserve the original panic only if the caller reads it.
        if let Some(row) = self.row.get() { return &row[..]; }
        if let Some(all) = self.full.get() { return &all[..SIDE]; }
        scratch.fill(self.value);
        scratch
    }

    pub(super) fn span(&self, start: usize, n: usize) -> &[Color] {
        assert!(start <= PIXELS && n <= PIXELS - start);
        if n == 0 { return &[]; }
        if let Some(all) = self.full.get() { return &all[start..start + n]; }
        if n <= SIDE {
            return &self.row.get_or_init(|| Box::new([self.value; SIDE]))[..n];
        }
        &self.full.get_or_init(|| self.expand())[start..start + n]
    }

    pub(super) fn read(&self, pixels: std::ops::Range<usize>) -> Cow<'_, [Color]> {
        if let Some(all) = self.full.get() {
            Cow::Borrowed(&all[pixels])
        } else if pixels.len() <= SIDE && let Some(row) = self.row.get() {
            Cow::Borrowed(&row[..pixels.len()])
        } else {
            Cow::Owned(vec![self.value; pixels.len()])
        }
    }

    pub(super) fn expand(&self) -> Box<[Color]> {
        vec![self.value; PIXELS].into_boxed_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_sampling_needs_no_row_copy_or_cached_view() {
        let columns: Vec<_> = (0..SIDE + 12).map(|i| [17u8, 127, 0, 4, 127, 8, 79][i % 7]).collect();
        for color in [CLEAR, [65299, 137, 9, 0], [1, 29, 71, 4789], [17, 96, 41, 65535]] {
            let tile = Tile::compact_samples(&vec![color; PIXELS], true).unwrap();
            let cold = tile.buffer_bytes();
            for state in 0..3 {
                if state == 1 { assert_eq!(tile.row(7)[0], color); }
                if state == 2 { assert_eq!(tile.pixels()[PIXELS - 1], color); }
                let before = tile.buffer_bytes();
                for n in [0, 1, 2, 7, 8, 9, 15, 16, 17, 31, 32, 33, 64, 127, SIDE, SIDE + 11] {
                    let mut scratch = [[349; 4]; SIDE];
                    for y in [0, SIDE - 1] {
                        let read = tile.sample_row(y, &columns[1..1 + n], &mut scratch);
                        for i in (0..n).rev() { assert_eq!(read(i), color); }
                    }
                    if n <= SIDE || state > 0 {
                        assert_eq!(scratch, [[349; 4]; SIDE]);
                    }
                }
                assert_eq!(tile.buffer_bytes(), before);
                if state == 0 { assert_eq!(before, cold); }
                assert_eq!(tile.contiguous_pixels().is_some(), state == 2);
            }
        }
    }

    #[test]
    fn constant_sampling_keeps_invalid_offsets_out_of_bounds_in_every_lane() {
        let page = Solid::new([7, 51, 311, 0]);
        let mut scratch = [CLEAR; SIDE];
        for i in 0..17 {
            let mut xs = [127; 17];
            xs[i] = if i % 2 == 0 { SIDE as u8 } else { u8::MAX };
            let mut columns = &xs[..];
            let pixels = page.samples(&mut columns, &mut scratch);
            assert_eq!(columns.len(), xs.len());
            assert!(pixels.get(usize::from(columns[i])).is_none());
            assert_eq!(pixels[usize::from(columns[(i + 1) % xs.len()])], page.value);
        }
    }

    #[test]
    #[should_panic]
    fn constant_sampling_rejects_nonlocal_columns_when_read() {
        let page = Tile::compact_samples(&vec![CLEAR; PIXELS], true).unwrap();
        let mut scratch = [CLEAR; SIDE];
        let read = page.sample_row(0, &[127, 128, 0], &mut scratch);
        assert_eq!(read(2), CLEAR);
        let _ = read(1);
    }

    #[test]
    #[should_panic]
    fn constant_sampling_does_not_extend_the_callers_column_list() {
        let page = Tile::compact_samples(&vec![CLEAR; PIXELS], true).unwrap();
        let mut scratch = [CLEAR; SIDE];
        let read = page.sample_row(0, &[127, 0], &mut scratch);
        let _ = read(2);
    }

    #[test]
    #[should_panic]
    fn constant_sampling_checks_row_even_for_no_columns() {
        let page = Tile::compact_samples(&vec![CLEAR; PIXELS], true).unwrap();
        let mut scratch = [CLEAR; SIDE];
        let _read = page.sample_row(SIDE, &[], &mut scratch);
    }

    #[test]
    fn solid_pages_keep_hidden_words_and_do_not_pin_transient_views() {
        for color in [CLEAR, [65299, 137, 9, 0], [9, 57, 29, 0x0701], [3, 31, 973, 65535]] {
            let mut raw = vec![color; PIXELS];
            let mut p = Tile::compact_samples(&raw, true).unwrap();
            assert!(matches!(p.storage().unwrap(), Storage::Solid(_)));
            let bytes = p.buffer_bytes();
            assert!(bytes <= 96);
            assert_eq!(p.packed_solid(), Some(color));
            assert_eq!(p.is_empty(), color == CLEAR);
            assert_eq!(p.is_opaque(), color[3] == u16::MAX);
            assert!(p.matches_pixels(&raw));
            assert_eq!(p.pixel(PIXELS - 1), color);
            assert_eq!(&*p.read_pixels(), &raw[..]);
            assert_eq!(&*p.read_rows(113..127), &raw[..14 * SIDE]);
            let mut block = Vec::new();
            assert_eq!(p.rectangle(2..11, 7..81, &mut block), &raw[..9 * 74]);
            let mut alpha = [19; SIDE];
            p.copy_alpha_span(PIXELS - SIDE, &mut alpha);
            assert_eq!(alpha, [color[3]; SIDE]);
            let mut scratch = [[23; 4]; SIDE];
            assert_eq!(p.scan(SIDE - 1, &mut scratch), &[color; SIDE]);
            assert!(p.scan(PIXELS, &mut []).is_empty());
            assert!(p.contiguous_pixels().is_none());
            assert_eq!(p.buffer_bytes(), bytes);
            assert_eq!(p.row(SIDE - 1), &[color; SIDE]);
            assert_eq!(p.buffer_bytes(), bytes + SIDE * size_of::<Color>());
            assert_eq!(p.span(2, SIDE * 2), &raw[..2 * SIDE]);
            assert_eq!(p.pixels(), &raw);
            assert_eq!(p.buffer_bytes(), bytes + SIDE * size_of::<Color>() + BYTES);
            raw[PIXELS - 1][0] ^= 1;
            p.writable()[PIXELS - 1][0] ^= 1;
            assert!(p.matches_pixels(&raw) && p.packed_solid().is_none());
            assert_eq!(p.buffer_bytes(), BYTES);
            let q = Tile::compact_samples(&raw, true).unwrap();
            assert!(q.packed_solid().is_none() && q.same_pixels(&p));
        }
    }

    #[test]
    fn compact_solid_copy_detaches_from_its_witness_and_both_cached_views() {
        let c = [1, 234, 56, 0];
        let base = Arc::new(Tile::from_pixels(vec![c; PIXELS]).unwrap());
        let weak = Arc::downgrade(&base);
        let mut t = Tiles::default();
        t.set([0, 0], Some(base));
        let mut cold = t.compact_portion([0, 0], || Ok(())).unwrap().1.unwrap();
        let tile = cold.tile([0,0]).unwrap();
        assert!(tile.matches_storage(&weak));
        assert_eq!(tile.row(127)[127], c);
        assert_eq!(tile.pixels()[0], c);
        let retained = cold.clone();
        cold.row_mut(2, 1, EDGE)[0] = [9; 4];
        assert!(!cold.tile([0,0]).unwrap().matches_storage(&weak));
        assert_eq!(cold.pixel(2,1), [9; 4]);
        assert_eq!(retained.pixel(2,1), c);
        assert_eq!(t.pixel(2,1), c);
    }
}
