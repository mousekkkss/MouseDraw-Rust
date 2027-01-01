//! A wide reduction filter can evict the start of its next input window
//! from the FIFO. Keep a few partial output lines instead. Each source
//! line then needs at most one composite and one horizontal convolution.
use super::{Axis, CACHE_ROWS, Color, Context, LIMIT, Linear, Result, quantize};

// Verify the actual integer tap ranges before rendering. For a vertical
// reduction the widest kernel spans six output steps, but rounding and
// clipping are accounted for here without assuming a particular kernel.
// Padding may occur at either end. Any unsupported layout keeps the FIFO.
pub(super) fn slots(axis: &Axis) -> Option<usize> {
    let first = axis.spans.iter().position(|s| s.count != 0)?;
    let last = axis.spans.iter().rposition(|s| s.count != 0)?;
    let spans = &axis.spans[first..=last];
    let mut left = 0usize;
    let mut peak = 0usize;
    let mut wide = false;
    for (i, span) in spans.iter().enumerate() {
        if span.count == 0 { return None; }
        if i != 0 {
            let prev = &spans[i - 1];
            if prev.start > span.start || prev.start + prev.count > span.start + span.count {
                return None;
            }
        }
        wide |= span.count > CACHE_ROWS;
        while left < i && spans[left].start + spans[left].count <= span.start {
            left += 1;
        }
        peak = peak.max(i + 1 - left);
        if peak > CACHE_ROWS { return None; }
    }
    wide.then_some(peak)
}

pub(super) fn rows(
    axis: &Axis, slots: usize, scan: &mut [Linear], out: &mut [Color], ctx: &Context,
    mut read: impl FnMut(usize, &mut [Linear]),
    mut finish: impl FnMut(u32, &mut [Color]) -> Result<()>,
) -> Result<()> {
    // The existing reservation covers one scratch row plus CACHE_ROWS
    // independent f64 rows. Avoid a wide contiguous allocation on a
    // fragmented heap and finish all reservations before emitting pixels.
    let mut sums: [Vec<Linear>; CACHE_ROWS] = Default::default();
    for row in sums.iter_mut().take(slots) {
        row.try_reserve_exact(out.len()).map_err(|_| LIMIT)?;
        row.resize(out.len(), [0.; 4]);
    }
    let mut next = 0usize;
    for (y, span) in axis.spans.iter().enumerate() {
        ctx.checkpoint()?;
        let end = span.start + span.count;
        for index in next.max(span.start)..end {
            let mut ready = false;
            // Tap endpoints are monotone. The first uncompleted output
            // and every following overlap include this index. A row sees
            // precisely its old ascending f64 additions, even at edges.
            for (ahead, target) in axis.spans[y..].iter().enumerate() {
                if target.count == 0 || target.start > index { break; }
                let tap = index - target.start;
                debug_assert!(ahead < slots && tap < target.count);
                // Keep the checkpoint for each 16th tap of every line,
                // including zero weights and horizontally shared reads.
                if tap % 16 == 15 { ctx.checkpoint()?; }
                let weight = axis.values[target.offset + tap];
                if weight == 0. { continue; }
                if !ready {
                    read(index, scan);
                    ready = true;
                }
                let sum = &mut sums[(y + ahead) % slots];
                for (a, v) in sum.iter_mut().zip(scan.iter()) {
                    for c in 0..4 { a[c] += v[c] * weight; }
                }
            }
        }
        next = next.max(end);
        for (dst, v) in out.iter_mut().zip(&mut sums[y % slots]) {
            *dst = quantize(*v);
            *v = [0.; 4];
        }
        finish(y as u32, out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Sampler;

    #[test]
    fn each_nonzero_source_row_is_read_once_in_order() {
        for sampler in Sampler::ALL {
            let short = Axis::new(37, 36, 38, sampler);
            assert_eq!(slots(&short), None);
            for (src, dst, canvas) in [
                (8192, 768, 768), (721, 41, 49), (1271, 81, 73),
                (113, 2, 3), (65536, 1, 4), (115, 8, 1),
            ] {
                let axis = Axis::new(src, dst, canvas, sampler);
                if sampler == Sampler::Nearest {
                    assert_eq!(slots(&axis), None);
                    continue;
                }
                let count = slots(&axis).unwrap();
                assert!((1..=CACHE_ROWS).contains(&count));
                let mut wanted = vec![false; src as usize];
                for y in 0..canvas as usize {
                    let (start, weights) = axis.span(y);
                    for (i, &v) in weights.iter().enumerate() {
                        wanted[start + i] |= v != 0.;
                    }
                }
                let expected: Vec<_> = wanted.into_iter().enumerate()
                    .filter_map(|(i, hit)| hit.then_some(i)).collect();
                let mut reads = Vec::new();
                let mut lines = 0;
                rows(&axis, count, &mut [[0.; 4]], &mut [[0; 4]], &Context::standalone(),
                    |index, _| reads.push(index),
                    |y, _| {
                        assert_eq!(y, lines);
                        lines += 1;
                        Ok(())
                    }).unwrap();
                assert_eq!(lines, canvas);
                assert_eq!(reads, expected);
            }
        }
    }
}
