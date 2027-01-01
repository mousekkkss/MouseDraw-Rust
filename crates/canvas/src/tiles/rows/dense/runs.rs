//! Rows that contain a few exact linear ramps can be stored with their
//! integer differences. Only used for cold pages with repeated rows. Check
//! all words, including invisible color and pixels past the canvas edge.
use super::*;

#[derive(Clone, Copy, Default)]
struct Run {
    // Pixel at column x is bias + x * slope, modulo 2^16 per channel.
    bias: Color,
    slope: Color,
    end: u8,
}

impl Run {
    #[inline]
    fn pixel(self, x: usize) -> Color {
        std::array::from_fn(|i| self.bias[i].wrapping_add(self.slope[i].wrapping_mul(x as u16)))
    }

    #[inline]
    fn alpha(self, x: usize) -> u16 {
        self.bias[3].wrapping_add(self.slope[3].wrapping_mul(x as u16))
    }
}

struct Line([Run; 4]);

impl Line {
    fn encode(row: &[Color]) -> Option<Self> {
        let mut runs = [Run::default(); 4];
        let mut at = 0;
        for run in &mut runs {
            let first = row[at];
            let second = row.get(at + 1).copied().unwrap_or(first);
            run.slope = std::array::from_fn(|i| second[i].wrapping_sub(first[i]));
            run.bias = std::array::from_fn(|i| first[i].wrapping_sub(run.slope[i].wrapping_mul(at as u16)));
            at = (at + 2).min(SIDE);
            while at < SIDE && run.pixel(at) == row[at] { at += 1; }
            run.end = at as u8;
            if at == SIDE { return Some(Self(runs)); }
        }
        None
    }

    #[inline]
    fn run(&self, x: usize) -> Run {
        let [a,b,c,d] = self.0;
        if x < a.end as usize { a } else if x < b.end as usize { b }
        else if x < c.end as usize { c } else { d }
    }

    #[inline]
    fn span<T>(&self, mut x: usize, mut dst: &mut [T], sample: impl Fn(Run, usize) -> T) {
        while !dst.is_empty() {
            let run = self.run(x);
            let n = (run.end as usize - x).min(dst.len());
            let (head, tail) = dst.split_at_mut(n);
            for (j, out) in head.iter_mut().enumerate() {
                *out = sample(run, x + j);
            }
            x += n;
            dst = tail;
        }
    }
}

pub(super) struct Ramps {
    index: [u8; SIDE],
    rows: Box<[Line]>,
}

impl Ramps {
    pub(super) fn pack(rows: &Rows) -> Option<Box<Self>> {
        // Smaller payloads keep borrowed rows for free. Samples are not
        // consulted during line detection, only distinct rows already
        // proven byte-for-byte equal by the row encoder.
        if rows.data.len() < 8 * SIDE { return None; }
        let mut lines = Vec::new();
        lines.try_reserve_exact(rows.data.len() / SIDE).ok()?;
        for row in rows.data.chunks_exact(SIDE) { lines.push(Line::encode(row)?); }
        Some(Box::new(Self {
            index: std::array::from_fn(|i| rows.row_id(i) as u8),
            rows: lines.into_boxed_slice(),
        }))
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + std::mem::size_of_val(&*self.rows)
    }

    #[inline]
    pub(super) fn pixel(&self, y: usize, x: usize) -> Color {
        self.rows[self.index[y] as usize].run(x).pixel(x)
    }

    pub(super) fn fill(&self, start: usize, dst: &mut [Color]) {
        let mut offset = 0;
        while offset < dst.len() {
            let at = start + offset;
            let (y, x) = (at / SIDE, at % SIDE);
            let width = (SIDE - x).min(dst.len() - offset);
            if offset >= SIDE && self.index[y-1] == self.index[y] {
                dst.copy_within(offset - SIDE..offset - SIDE + width, offset);
            } else {
                self.rows[self.index[y] as usize].span(x, &mut dst[offset..offset+width], Run::pixel);
            }
            offset += width;
        }
    }

    pub(super) fn alpha(&self, start: usize, dst: &mut [u16]) {
        let mut offset = 0;
        while offset < dst.len() {
            let (y, x) = ((start + offset) / SIDE, (start + offset) % SIDE);
            let width = (SIDE - x).min(dst.len() - offset);
            self.rows[self.index[y] as usize].span(x, &mut dst[offset..offset+width], Run::alpha);
            offset += width;
        }
    }
}

#[test]
fn cold_ramps_keep_edge_words_and_cross_row_spans_with_no_promotion() {
    let mut raw = vec![CLEAR; PIXELS];
    for (i, p) in raw.iter_mut().enumerate() {
        let (x, y) = ((i % SIDE) as u16, (i / SIDE / 4) as u16);
        *p = match x {
            0..=6 => [x * 7, 43, y, 0],
            7..=90 => [100u16.wrapping_sub(93 * x), y, x * 19, y + x],
            91..=126 => [1, 2, 65535, 19],
            _ => [0, 12341, y * 7, 0],
        }
    }
    let page = Tile::compact_samples(&raw, true).unwrap();
    let bytes = page.buffer_bytes();
    assert!(bytes < 4096 && !page.is_opaque());
    let mut pixels = vec![CLEAR; PIXELS - 20];
    assert!(page.scan(19, &mut pixels) == &raw[19..PIXELS-1]);
    let mut a = [0; SIDE-1];
    for y in 0..SIDE {
        let at = y * SIDE;
        page.copy_alpha_span(at+1, &mut a);
        assert!(a.iter().enumerate().all(|(i, &alpha)| alpha == raw[at + i + 1][3]));
    }
    let mut sample = [CLEAR; 30];
    let (cols, rows) = ([127, 7, 0, 126, 77], [8, 127, 0, 1, 0]);
    page.copy_grid(&cols, &rows, 6, &mut sample);
    for (i,y) in rows.into_iter().enumerate() {
        for (j,x) in cols.into_iter().enumerate() {
            assert_eq!(sample[i*6+j], raw[y as usize * SIDE + x as usize]);
        }
        assert_eq!(sample[i*6+5], CLEAR);
    }
    assert_eq!(page.buffer_bytes(), bytes);
    assert!(page.contiguous_pixels().is_none());
    assert!(page.pixels() == &raw);
    // Deliberately exceed four runs in one repeated line. No fitting.
    raw[91] = [44, 93, 63, 194];
    raw[107] = [66, 55, 8, 194];
    let alternate = Tile::compact_samples(&raw, true).unwrap();
    assert!(alternate.matches_pixels(&raw));
    assert!(alternate.buffer_bytes() > bytes);
}
