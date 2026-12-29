//! Optional bulk input path. The Java MotionEvent stays the only source of
//! events. Read an immutable NDK copy synchronously, then release it before
//! returning to the UI dispatcher. No point prediction or resampling here.
const STRIDE: usize = 32;
const MAX_ROWS: usize = 128;

fn length(history: usize) -> Option<usize> {
    (history < MAX_ROWS).then(|| (history + 1) * STRIDE)
}

/// Write native-order time (us), X/Y, pressure, tilt, orientation and padding.
/// A false result means the caller must ignore the entire scratch buffer and
/// use the original MotionEvent, including any history that fitted here.
fn encode(
    out: &mut [u8],
    history: usize,
    mut read: impl FnMut(Option<usize>) -> (i64, [f32; 5]),
) -> bool {
    let Some(size) = length(history) else {
        return false;
    };
    let Some(out) = out.get_mut(..size) else {
        return false;
    };
    let mut previous = 0;
    for (slot, row) in out.chunks_exact_mut(STRIDE).enumerate() {
        let (ns, axes) = read((slot != history).then_some(slot));
        if ns < previous || !axes[0].is_finite() || !axes[1].is_finite() {
            return false;
        }
        previous = ns;
        row[..8].copy_from_slice(&(ns / 1000).to_ne_bytes());
        for (word, axis) in row[8..28].chunks_exact_mut(4).zip(axes) {
            word.copy_from_slice(&axis.to_ne_bytes());
        }
        row[28..].fill(0);
    }
    true
}

#[cfg(target_os = "android")]
mod ndk;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_history_once_in_index_order_then_the_live_position() {
        let mut out = [0xff; STRIDE * 4];
        let base = (1_i64 << 43) * 1000;
        let mut visited = vec![];
        assert!(encode(&mut out, 2, |slot| {
            visited.push(slot);
            let i = slot.unwrap_or(2);
            let time = [base + 125, base + 500, base + 43_999][i];
            (time, [-2.5, 8.25 + i as f32, i as f32 / 2., 0.7, -1.2])
        }));
        assert_eq!(visited, [Some(0), Some(1), None]);
        for (i, row) in out[..3 * STRIDE].chunks_exact(STRIDE).enumerate() {
            let time = i64::from_ne_bytes(row[..8].try_into().unwrap());
            assert_eq!(time, (base / 1000) + [0, 0, 43][i]);
            let values: Vec<f32> = row[8..28]
                .chunks_exact(4)
                .map(|word| f32::from_ne_bytes(word.try_into().unwrap()))
                .collect();
            assert_eq!(values, [-2.5, 8.25 + i as f32, i as f32 / 2., 0.7, -1.2]);
            assert_eq!(&row[28..], &[0; 4]);
        }
        assert_eq!(&out[3 * STRIDE..], &[0xff; STRIDE]);
    }

    #[test]
    fn oversized_truncated_or_inconsistent_batches_use_the_full_java_fallback() {
        let mut out = [0; STRIDE * MAX_ROWS];
        assert_eq!(length(MAX_ROWS - 1), Some(out.len()));
        assert!(encode(&mut out, MAX_ROWS - 1, |_| (42, [0.; 5])));
        for count in [MAX_ROWS, usize::MAX] {
            assert!(!encode(&mut out, count, |_| unreachable!()));
        }
        assert!(!encode(&mut out[..STRIDE - 1], 0, |_| unreachable!()));
        assert!(!encode(&mut out, 1, |slot| {
            (if slot.is_some() { 120 } else { 119 }, [0.; 5])
        }));
        assert!(!encode(&mut out, 0, |_| (-1, [0.; 5])));
        assert!(!encode(&mut out, 0, |_| (1, [f32::NAN; 5])));
    }
}
