//! Indexed PNG needs the final palette before its first IDAT. If one
//! rendered RGBA8 plane fits, keep it and stream just the indices. Otherwise
//! render the same immutable document twice and retain a single scanline.
use super::*;

type Pixel = [u8; 4];

#[cfg(test)]
thread_local! {
    pub(super) static PASSES: std::cell::Cell<u8> = const { std::cell::Cell::new(0) };
}

// Preserve the original histogram's exact prefix and absolute sampling
// positions. A bounded dense list avoids a separate allocator request for
// each node of a large BTreeMap when the full frame was already refused.
struct Histogram {
    head: Group,
    sampled: Vec<Pixel>,
    step: usize,
    limit: usize,
    clear: bool,
    exact: bool,
}

impl Histogram {
    fn new(size: usize) -> Result<Self> {
        let step = (size / 262144).max(1);
        Ok(Self {
            head: buffer(size.min(257))?,
            sampled: Vec::new(),
            step,
            // One transition, then at most one sample per step.
            limit: size.div_ceil(step) + 1,
            clear: false,
            exact: true,
        })
    }

    fn observe(&mut self, offset: usize, line: &[Pixel], ctx: &Context) -> Result<()> {
        for (x, &p) in line.iter().enumerate() {
            let i = offset + x;
            if i % 65536 == 0 { ctx.checkpoint()?; }
            if p[3] == 0 {
                self.clear = true;
                continue;
            }
            if self.exact {
                if self.head.len() <= 256 {
                    match self.head.binary_search_by_key(&p, |s| s.pixel) {
                        Ok(n) => self.head[n].count += 1,
                        Err(n) => self.head.insert(n, Sample { pixel: p, count: 1 }),
                    }
                    continue;
                }
                // The first opaque or partially covered pixel AFTER the
                // 257th colour is always included, even off the stride.
                self.exact = false;
                self.sampled.try_reserve_exact(self.limit).map_err(|_| LIMIT)?;
            } else if !i.is_multiple_of(self.step) {
                continue;
            }
            self.sampled.push([p[0] & 248, p[1] & 248, p[2] & 248, (p[3] & 224) + 31]);
        }
        Ok(())
    }

    fn finish(mut self, width: usize, dither: bool, ctx: &Context) -> Result<Mapper> {
        if !self.exact {
            ctx.checkpoint()?;
            self.sampled.sort_unstable();
            // At most 2^18 reduced codes plus the exact prefix. Some
            // reduced codes may already exist verbatim in that prefix.
            let exact = self.head.len();
            self.head.try_reserve_exact(self.sampled.len().min(1 << 18)).map_err(|_| LIMIT)?;
            for (i, run) in self.sampled.chunk_by(|a, b| a == b).enumerate() {
                if i % 65536 == 0 { ctx.checkpoint()?; }
                let pixel = run[0];
                let count = run.len() as u64;
                if let Ok(at) = self.head[..exact].binary_search_by_key(&pixel, |s| s.pixel) {
                    self.head[at].count += count;
                } else {
                    self.head.push(Sample { pixel, count });
                }
            }
            // The median splits depend on the original lexicographic order.
            self.head.sort_unstable_by_key(|s| s.pixel);
        }
        drop(self.sampled);
        Mapper::new(self.head, self.clear, self.exact, width, dither, ctx)
    }
}

fn prepare(
    doc: &Document, s: &Settings, size: usize, width: usize, cap: usize,
    keep: bool, ctx: &Context,
) -> Result<(Mapper, Vec<Pixel>)> {
    let mut histogram = Histogram::new(size)?;
    let mut rgba = buffer(if keep { size } else { width })?;
    render::rows(doc, s, cap, ctx, |y, line| {
        if !keep { rgba.clear(); }
        let start = rgba.len();
        rgba.extend(line.iter().copied().map(rgba8));
        histogram.observe(y as usize * width, &rgba[start..], ctx)
    })?;
    if !keep { rgba.clear(); }
    Ok((histogram.finish(width, s.dither, ctx)?, rgba))
}

pub(super) fn reservation(doc: &Document, s: &Settings, size: usize, width: usize) -> usize {
    // Keep the original histogram allowance. Its largest live arrays
    // hold <=524288 four-byte votes and <=262401 weighted samples. The
    // row charge covers the two error lines, RGBA, indices and PNG filter
    // rows, in addition to the reserve for the LUT and streaming codec.
    let profile = if s.embed && !s.convert_srgb {
        doc.assets.get(interchange::ICC_KEY).map_or(0, |p| p.len().min(8 << 20) * 4)
    } else { 0 };
    size.min(262400) * 72 + (2 << 20) + width * 64 + profile
}

pub(super) fn write<W: Write>(
    sink: W, doc: &Document, s: &Settings, budget: usize, [w, h]: Coord,
    ctx: &Context, cache_limit: Option<usize>,
) -> Result<()> {
    let width = w as usize;
    let size = width.checked_mul(h as usize).ok_or(LIMIT)?;
    let reserve = reservation(doc, s, size, width);
    let cap = budget.checked_sub(reserve).ok_or(LIMIT)?;
    let line_only = || prepare(doc, s, size, width, cap, false, ctx);
    // The scheduler's device target can disable the optional frame, but
    // the bounded renderer always keeps its original hard reservation.
    let (mut map, mut rgba) = if let Some(smaller) = cache_limit
        .and_then(|n| n.min(budget).checked_sub(reserve))
        .and_then(|n| n.checked_sub(size.checked_mul(4)?))
        && smaller >= 256 << 10
    {
        // Nothing has reached the sink. A failed reservation, including
        // the renderer's own workspace, may safely discard this attempt.
        match prepare(doc, s, size, width, smaller, true, ctx) {
            Err(e) if e == LIMIT => line_only()?,
            result => result?,
        }
    } else {
        line_only()?
    };
    #[cfg(test)]
    PASSES.with(|n| n.set(if rgba.is_empty() { 2 } else { 1 }));
    ctx.checkpoint()?;
    let mut indices = buffer(width)?;
    let mut writer = png_encoder(sink, doc, s, [w, h], &map.colors)?.write_header().map_err(err)?;
    let mut stream = writer.stream_writer().map_err(err)?;
    {
        let mut emit = |row: &[Pixel]| -> Result<()> {
            indices.clear();
            map.line(row, &mut indices, ctx)?;
            stream.write_all(&indices).map_err(err)
        };
        if !rgba.is_empty() {
            for row in rgba.chunks_exact(width) { emit(row)?; }
        } else {
            render::rows(doc, s, cap, ctx, |_, row| {
                rgba.clear();
                rgba.extend(row.iter().copied().map(rgba8));
                emit(&rgba)
            })?;
        }
    }
    ctx.checkpoint()?;
    stream.finish().map_err(err)?;
    writer.finish().map_err(err)
}
