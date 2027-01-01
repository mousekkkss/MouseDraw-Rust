//! Rows that contain a few exact linear ramps can be stored with their
//! integer differences. Only used for cold pages with repeated rows. Check
//! all words, including invisible color and pixels past the canvas edge.
use super::*;

#[cfg(test)]
mod bench;
#[cfg(test)]
mod grid_bench;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Default, PartialEq)]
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
    #[inline(always)]
    fn pixel(self, x: usize) -> Color {
        self.point(x, 0, [0; 4])
    }

    // Point reads only need the final four words. Keep horizontal and
    // vertical multiplies independent and apply byte wrapping just once.
    #[inline(always)]
    fn point(&self, x: usize, row: u8, delta: Color) -> Color {
        let word: Color = std::array::from_fn(|i| {
            let dx = self.slope[i].wrapping_mul(x as u16);
            let dy = delta[i].wrapping_mul(u16::from(row));
            self.bias[i].wrapping_add(dx).wrapping_add(dy)
        });
        if self.bytes { word.map(|v| (v & 255) * 257) } else { word }
    }

    #[inline]
    fn alpha(self, x: usize) -> u16 {
        let a = self.bias[3].wrapping_add(self.slope[3].wrapping_mul(x as u16));
        if self.bytes { (a & 255) * 257 } else { a }
    }
}

#[derive(Clone, Copy, Default)]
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

    fn len(&self) -> usize {
        // Only the encoder constructs a line, always ending at SIDE.
        if self.0[0].end as usize == SIDE { 1 }
        else if self.0[1].end as usize == SIDE { 2 }
        else if self.0[2].end as usize == SIDE { 3 }
        else { 4 }
    }
}

// Some gradients also have a constant per-channel difference between
// distinct rows. The original Y coordinate need not be evenly spaced.
#[derive(Clone, Copy, Default)]
struct Step {
    base: Run,
    delta: Color,
}

impl Step {
    #[inline]
    fn at(self, row: u8) -> Run {
        let bias = std::array::from_fn(|i| {
            self.base.bias[i].wrapping_add(self.delta[i].wrapping_mul(u16::from(row)))
        });
        Run { bias, ..self.base }
    }

    fn verified(lines: &[Line]) -> Option<Box<[Self]>> {
        let mut slots = [Self::default(); 4];
        let used = &mut slots[..lines[0].len()];
        for (i, step) in used.iter_mut().enumerate() {
            step.base = lines[0].0[i];
            step.delta = std::array::from_fn(|c| {
                lines[1].0[i].bias[c].wrapping_sub(step.base.bias[c])
            });
            // The terminal boundary is included, so matching all these
            // records proves identical run counts, slopes, biases, wrapping
            // modes and endpoints for every previously verified sample.
            for (row, line) in lines.iter().enumerate().skip(1) {
                if step.at(row as u8) != line.0[i] { return None; }
            }
        }
        let mut steps = Vec::new();
        steps.try_reserve_exact(used.len()).ok()?;
        steps.extend_from_slice(used);
        Some(steps.into_boxed_slice())
    }
}

enum Segments {
    // index[y] points at the first run; the terminal end == SIDE delimits it.
    // The width is zero for mixed rows. Uniform rows can use a single
    // bounds check for the entire group without appending dummy records.
    Individual(u8, Box<[Run]>),
    // index[y] is the original distinct-row number.
    Stepped(Box<[Step]>),
}

impl Segments {
    // Row samples use the original X as the scratch index. Grid samples
    // instead occupy consecutive output slots, including repeated columns.
    #[inline(always)]
    fn emit<const SCATTER: bool>(xs: &[u8], dst: &mut [Color], sample: impl Fn(usize) -> Color) {
        if SCATTER {
            for &col in xs {
                let x = usize::from(col);
                dst[x] = sample(x);
            }
        } else {
            for (p, &col) in dst.iter_mut().zip(xs) { *p = sample(usize::from(col)); }
        }
    }

    // One or two segments need neither a four-record scratch array nor
    // another dispatch on its initialized length. Keep both projections
    // local so a sample can use a selected run directly.
    fn gather<const SCATTER: bool>(&self, id: u8, xs: &[u8], dst: &mut [Color]) {
        let [a, b] = match self {
            Self::Individual(1, data) => {
                let a = data[usize::from(id)];
                return Self::emit::<SCATTER>(xs, dst, |x| a.pixel(x));
            }
            Self::Individual(2, data) => data.as_chunks::<2>().0[usize::from(id) / 2],
            Self::Stepped(steps) => match &**steps {
                [s] => {
                    let a = s.at(id);
                    return Self::emit::<SCATTER>(xs, dst, |x| a.pixel(x));
                }
                [a, b] => [a.at(id), b.at(id)],
                _ => return self.gather_other::<SCATTER>(id, xs, dst),
            },
            _ => return self.gather_other::<SCATTER>(id, xs, dst),
        };
        Self::emit::<SCATTER>(xs, dst, |x| {
            if x < usize::from(a.end) { a.pixel(x) } else { b.pixel(x) }
        });
    }

    // Mixed-width rows still use the exact terminal boundary. The three-
    // and four-step cases project each vertical difference only once.
    fn gather_other<const SCATTER: bool>(&self, id: u8, xs: &[u8], dst: &mut [Color]) {
        let line;
        let runs = match self {
            Self::Individual(width, data) => {
                let tail = &data[usize::from(id)..];
                let len = if *width == 0 {
                    tail.iter().take(4).position(|r| usize::from(r.end) == SIDE)
                        .expect("complete ramp row") + 1
                } else { usize::from(*width) };
                &tail[..len]
            }
            Self::Stepped(steps) => {
                line = match &**steps {
                    [a, b, c] => [a.at(id), b.at(id), c.at(id), Run::default()],
                    [a, b, c, d] => [a.at(id), b.at(id), c.at(id), d.at(id)],
                    _ => unreachable!("short stepped rows handled in gather"),
                };
                &line[..steps.len()]
            }
        };
        match runs {
            [a] => Self::emit::<SCATTER>(xs, dst, |x| a.pixel(x)),
            [a, b] => Self::emit::<SCATTER>(xs, dst, |x| {
                let run = if x < a.end as usize { a } else { b };
                run.pixel(x)
            }),
            [a, b, c] => Self::emit::<SCATTER>(xs, dst, |x| {
                let run = if x < a.end as usize { a } else if x < b.end as usize { b } else { c };
                run.pixel(x)
            }),
            [a, b, c, d] => Self::emit::<SCATTER>(xs, dst, |x| {
                let run = if x < b.end as usize {
                    if x < a.end as usize { a } else { b }
                } else if x < c.end as usize { c } else { d };
                run.pixel(x)
            }),
            _ => unreachable!("a complete ramp row has one to four segments"),
        }
    }

    #[inline(always)]
    fn pick<T>(group: &[T], x: usize, end: impl Fn(&T) -> u8) -> &T {
        // Fixed-size groups are complete: a two-way selection is safe
        // even at the very last pixel of the very last distinct line.
        match group {
            [a] => a,
            [a, b] => if x < end(a) as usize { a } else { b },
            [a, b, c] => if x < end(a) as usize { a } else if x < end(b) as usize { b } else { c },
            [a, b, c, d] => if x < end(b) as usize {
                if x < end(a) as usize { a } else { b }
            } else if x < end(c) as usize { c } else { d },
            _ => unreachable!("a complete ramp row has one to four segments"),
        }
    }

    #[inline(always)]
    fn point(&self, id: u8, x: usize) -> Color {
        let at = usize::from(id);
        let run = match self {
            Self::Stepped(steps) => {
                let step = Self::pick(steps, x, |s| s.base.end);
                return step.base.point(x, id, step.delta);
            }
            Self::Individual(1, runs) => &runs[at],
            Self::Individual(2, runs) => Self::pick(&runs.as_chunks::<2>().0[at / 2], x, |r| r.end),
            Self::Individual(3, runs) => Self::pick(&runs.as_chunks::<3>().0[at / 3], x, |r| r.end),
            Self::Individual(4, runs) => Self::pick(&runs.as_chunks::<4>().0[at / 4], x, |r| r.end),
            Self::Individual(_, _) => return self.run(id, x).pixel(x),
        };
        run.point(x, 0, [0; 4])
    }

    #[inline]
    fn run(&self, id: u8, x: usize) -> Run {
        #[inline]
        fn select<T>(runs: &[T], x: usize, end: impl Fn(&T) -> u8) -> &T {
            if x < end(&runs[0]) as usize { &runs[0] }
            else if x < end(&runs[1]) as usize { &runs[1] }
            else if x < end(&runs[2]) as usize { &runs[2] }
            else { &runs[3] }
        }
        match self {
            Self::Individual(_, runs) => *select(&runs[id as usize..], x, |r| r.end),
            Self::Stepped(steps) => select(steps, x, |s| s.base.end).at(id),
        }
    }

    #[inline]
    fn span<T>(&self, id: u8, mut x: usize, mut dst: &mut [T], sample: impl Fn(Run, usize) -> T) {
        while !dst.is_empty() {
            let run = self.run(id, x);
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
    rows: Segments,
}

impl Ramps {
    #[cfg(test)]
    pub(super) fn pack(rows: &Rows) -> Option<Box<Self>> {
        Self::encode(std::array::from_fn(|i| rows.row_id(i) as u8), rows.data.chunks_exact(SIDE))
    }

    pub(super) fn encode<'a>(mut index: [u8; SIDE],
        rows: impl ExactSizeIterator<Item = &'a [Color]>) -> Option<Box<Self>> {
        // Smaller payloads keep borrowed rows for free. Samples are not
        // consulted during line detection, only distinct rows already
        // proven byte-for-byte equal by the row encoder.
        if rows.len() < 8 { return None; }
        // The row encoder admits at most 64 distinct rows. Stage up to
        // 4.5 KiB here, then allocate only the records actually retained.
        let mut scratch = [Line::default(); SIDE / 2];
        let lines = scratch.get_mut(..rows.len())?;
        for (line, row) in lines.iter_mut().zip(rows) {
            *line = Line::encode(row, false).or_else(|| Line::encode(row, true))?;
        }
        let rows = if let Some(steps) = Step::verified(lines) {
            Segments::Stepped(steps)
        } else {
            let mut runs = Vec::new();
            runs.try_reserve_exact(lines.iter().map(Line::len).sum()).ok()?;
            let mut offsets = [0; SIDE / 2];
            let mut width = lines[0].len();
            for (offset, line) in offsets.iter_mut().zip(lines.iter()) {
                *offset = u8::try_from(runs.len()).ok()?;
                let n = line.len();
                if n != width { width = 0; }
                runs.extend_from_slice(&line.0[..n]);
            }
            for id in &mut index { *id = offsets[*id as usize]; }
            Segments::Individual(width as u8, runs.into_boxed_slice())
        };
        Some(Box::new(Self { index, rows }))
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + match &self.rows {
            Segments::Individual(_, v) => std::mem::size_of_val(&**v),
            Segments::Stepped(v) => std::mem::size_of_val(&**v),
        }
    }

    #[inline(always)]
    pub(super) fn pixel(&self, y: usize, x: usize) -> Color {
        self.rows.point(self.index[y], x)
    }

    pub(super) fn sample_row(&self, y: usize, columns: &[u8], scratch: &mut [Color; SIDE]) {
        self.rows.gather::<true>(self.index[y], columns, scratch);
    }

    pub(super) fn copy_grid(&self, xs: &[u8], ys: &[u8], stride: usize, dst: &mut [Color]) {
        // In a small stepped grid each column has the same segment on
        // every row. Project its horizontal term once and step vertically.
        // Keep the original byte mode until both integer terms are added.
        if xs.len() <= 8 && (2..=8).contains(&ys.len())
            && let Segments::Stepped(steps) = &self.rows
        {
            for (i, &x) in xs.iter().enumerate() {
                let step = Segments::pick(steps, usize::from(x), |s| s.base.end);
                let bias = std::array::from_fn(|c| {
                    step.base.bias[c].wrapping_add(step.base.slope[c].wrapping_mul(u16::from(x)))
                });
                let column = Run { bias, slope: step.delta, ..step.base };
                for (&y, out) in ys.iter().zip(dst.chunks_mut(stride)) {
                    out[i] = column.pixel(usize::from(self.index[usize::from(y)]));
                }
            }
            return;
        }
        let mut prior: Option<(u8, &[Color])> = None;
        for (&y, out) in ys.iter().zip(dst.chunks_mut(stride)) {
            let row = &mut out[..xs.len()];
            let id = self.index[usize::from(y)];
            if let Some((previous, source)) = prior && previous == id {
                row.copy_from_slice(source);
            } else {
                self.rows.gather::<false>(id, xs, row);
            }
            prior = Some((id, row));
        }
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
                    self.rows.span(id, 0, row, Run::pixel);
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
                self.rows.span(self.index[y], x, &mut dst[offset..offset+width], Run::pixel);
            }
            offset += width;
        }
    }

    pub(super) fn alpha(&self, start: usize, dst: &mut [u16]) {
        let mut offset = 0;
        while offset < dst.len() {
            let (y, x) = ((start + offset) / SIDE, (start + offset) % SIDE);
            let width = (SIDE - x).min(dst.len() - offset);
            self.rows.span(self.index[y], x, &mut dst[offset..offset+width], Run::alpha);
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
