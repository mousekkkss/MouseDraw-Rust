//! Rows that contain a few exact linear ramps can be stored with their
//! integer differences. Only used for cold pages with repeated rows. Check
//! all words, including invisible color and pixels past the canvas edge.
use super::*;

#[cfg(test)]
mod bench;

#[derive(Clone, Copy, Default)]
struct Run {
    // Pixel at column x is bias + x * slope, modulo 2^16 per channel.
    bias: Color,
    slope: Color,
    end: u8,
    // A byte-expanded channel can wrap every 256 values, rather than
    // every 65536. Only use this after exact validation of every word.
    bytes: bool,
}

impl Run {
    #[inline]
    fn pixel(self, x: usize) -> Color {
        let word: Color = std::array::from_fn(|i| self.bias[i].wrapping_add(self.slope[i].wrapping_mul(x as u16)));
        if self.bytes { word.map(|v| (v & 255) * 257) } else { word }
    }

    #[inline]
    fn alpha(self, x: usize) -> u16 {
        let a = self.bias[3].wrapping_add(self.slope[3].wrapping_mul(x as u16));
        if self.bytes { (a & 255) * 257 } else { a }
    }
}

struct Line([Run; 4]);

impl Line {
    fn encode(row: &[Color], bytes: bool) -> Option<Self> {
        let mut runs = [Run::default(); 4];
        let mut at = 0;
        for run in &mut runs {
            let first = row[at];
            let second = row.get(at + 1).copied().unwrap_or(first);
            run.slope = std::array::from_fn(|i| second[i].wrapping_sub(first[i]));
            run.bias = std::array::from_fn(|i| first[i].wrapping_sub(run.slope[i].wrapping_mul(at as u16)));
            run.bytes = bytes;
            if bytes && (run.pixel(at) != first || (at + 1 < SIDE && run.pixel(at+1) != second)) {
                return None;
            }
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
        for row in rows.data.chunks_exact(SIDE) {
            lines.push(Line::encode(row, false).or_else(|| Line::encode(row, true))?);
        }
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
        // Serializers and tile uploads usually ask for complete lines.
        // Keep the previous line available as a fixed-size slice, without
        // handling a partial head or searching a ramp again for duplicates.
        if start % SIDE == 0 && dst.len() % SIDE == 0 {
            let mut prior: Option<(u8, &[Color; SIDE])> = None;
            for (i, row) in dst.as_chunks_mut::<SIDE>().0.iter_mut().enumerate() {
                let id = self.index[start / SIDE + i];
                if let Some((previous, src)) = prior && previous == id {
                    *row = *src;
                } else {
                    self.rows[id as usize].span(0, row, Run::pixel);
                }
                prior = Some((id, row));
            }
            return;
        }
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

#[test]
fn byte_ramps_validate_both_bytes_including_the_last_pixel() {
    let raw: Vec<Color> = (0..PIXELS).map(|i| {
        let x = i % SIDE;
        let y = i / SIDE / 3;
        [x*107+y*23, x*9, x*14, x*121+y].map(|v| (v as u16 & 255)*257)
    }).collect();
    let page = Tile::compact_samples(&raw, true).unwrap();
    assert!(page.buffer_bytes() < 4096);
    let mut dst = vec![CLEAR; PIXELS];
    page.copy_pixels(&mut dst);
    assert_eq!(dst, raw);
    for i in [0,1,25,SIDE-1] {
        let mut line = raw[..SIDE].to_vec();
        line[i][0] ^= 256;
        assert!(Line::encode(&line, true).is_none());
    }
}
