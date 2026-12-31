//! Native-endian layout shared with PointerStream. Read fields by value rather
//! than casting the direct buffer to an aligned Rust struct.
pub(crate) const STRIDE: usize = 48;

#[derive(Debug, PartialEq)]
pub(crate) struct Sample {
    pub id: u64,
    pub time_us: u64,
    pub coarse: bool,
    pub phase: u8,
    pub source: u8,
    pub buttons: u32,
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub azimuth: f32,
}

/// Never join across a hover, interruption, re-contact or second pointer.
pub(crate) fn ends_in_lift(bytes: &[u8]) -> bool {
    if !(13*STRIDE..=48*STRIDE).contains(&bytes.len()) || !bytes.len().is_multiple_of(STRIDE) {
        return false;
    }
    let mut records = bytes.chunks_exact(STRIDE);
    let Some(last) = records.next_back().and_then(decode) else { return false; };
    last.phase == 2 && last.source <= 1 && records.all(|r|decode(r).is_some_and(|p|
        p.id == last.id && p.phase == 1 && p.source == last.source))
}

pub(crate) fn decode(bytes: &[u8]) -> Option<Sample> {
    let id = u64::from_ne_bytes(bytes.get(..8)?.try_into().ok()?);
    let time_us = u64::from_ne_bytes(bytes.get(8..16)?.try_into().ok()?);
    let mut words = bytes.get(16..STRIDE)?.chunks_exact(4);
    let mut next = || Some(u32::from_ne_bytes(words.next()?.try_into().ok()?));
    let flags = next()?;
    let (phase, source) = (flags as u8, (flags >> 8) as u8);
    if phase > 5 || source > 3 || flags >> 17 != 0 {
        return None;
    }
    let buttons = next()? & 15;
    let mut scalar = || {
        let n = f32::from_bits(next()?);
        n.is_finite().then_some(n)
    };
    Some(Sample {
        id,
        time_us,
        coarse: flags & (1 << 16) != 0,
        phase,
        source,
        buttons,
        x: scalar()?,
        y: scalar()?,
        pressure: scalar()?.clamp(0.0, 1.0),
        tilt_x: scalar()?,
        tilt_y: scalar()?,
        azimuth: scalar()?,
    })
}

impl Sample {
    /// MotionEvent timestamps and System.nanoTime use Android's monotonic
    /// uptime clock. A future timestamp must not masquerade as a zero-lag
    /// sample. Reject it only for statistics, never for drawing.
    pub(crate) fn age(&self, received_ns: i64) -> Option<std::time::Duration> {
        if self.phase > 2 {
            return None;
        }
        let now = u64::try_from(received_ns).ok()? / 1000;
        now.checked_sub(self.time_us).map(std::time::Duration::from_micros)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(time: u64, flags: u32, pressure: f32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend((u64::MAX - 2).to_ne_bytes());
        bytes.extend(time.to_ne_bytes());
        bytes.extend(flags.to_ne_bytes());
        bytes.extend(11u32.to_ne_bytes());
        for v in [-2.5_f32, 0.125, pressure, -0.5, 0.25, 1.4] {
            bytes.extend(v.to_ne_bytes());
        }
        bytes
    }

    #[test]
    fn terminal_packet_requires_real_up_and_one_contiguous_stylus() {
        for source in 0..4u32 {
            for n in [5,12,13,24,48,49] {
                let mut bytes = record(8301, source<<8 | 1, 0.61).repeat(n-1);
                bytes.extend(record(9214,source<<8 | 2,0.));
                assert_eq!(ends_in_lift(&bytes), source<=1 && (13..=48).contains(&n));
                for phase in [0,2,3,4,5] {
                    let mut mixed=bytes.clone();
                    mixed[STRIDE..2*STRIDE].copy_from_slice(&record(8302,source<<8|phase,0.5));
                    assert!(!ends_in_lift(&mixed));
                }
                bytes[0]^=1;
                assert!(!ends_in_lift(&bytes));
                assert!(!ends_in_lift(&bytes[1..]));
            }
        }
    }

    #[test]
    fn preserves_subpixels_timestamps_and_same_time_samples() {
        let bytes = [
            record(1 << 43, 0, 1.2),
            record(1 << 43, 1, 0.25),
            record((1 << 43) + 37, 2, 0.0),
        ]
        .concat();
        let samples: Vec<_> = bytes
            .chunks_exact(STRIDE)
            .map(|r| decode(r).unwrap())
            .collect();
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0].id, u64::MAX - 2);
        assert_eq!(samples[0].x, -2.5);
        assert_eq!(samples[0].pressure, 1.0);
        assert_eq!(samples[1].pressure, 0.25);
        assert_eq!(samples[1].buttons, 11);
        assert_eq!(samples[2].pressure, 0.0);
        assert_eq!(samples[2].time_us - samples[0].time_us, 37);
    }

    #[test]
    fn delivery_excludes_hover_cancel_and_clock_skew_preserving_coarse_resolution() {
        let first = decode(&record(5000, 1 << 16 | 3 << 8, 1.)).unwrap();
        assert!(first.coarse);
        assert_eq!(first.source, 3);
        assert_eq!(first.age(5_375_999).unwrap().as_micros(), 375);
        assert!(first.age(4_999_999).is_none());
        assert!(first.age(-1).is_none());
        let next = decode(&record(5392, 1, 0.25)).unwrap();
        assert!(!next.coarse);
        assert_eq!(next.age(5_555_000).unwrap().as_micros(), 163);
        for phase in 3..=5 {
            assert!(decode(&record(2, phase, 0.)).unwrap().age(10000).is_none());
        }
        assert!(decode(&record(2, 1 << 17, 0.)).is_none());
    }

    #[test]
    fn invalid_or_incomplete_samples_are_never_reinterpreted() {
        for record in [
            record(0, 6, 0.5),
            record(0, 4 << 8, 0.5),
            record(0, 1, f32::NAN),
        ] {
            assert!(decode(&record).is_none());
        }
        let valid = record(100, 3 << 8 | 3, 0.0);
        for len in 0..STRIDE {
            assert!(decode(&valid[..len]).is_none());
        }
        let cancelled = decode(&valid).unwrap();
        assert_eq!((cancelled.phase, cancelled.source), (3, 3));
    }
}
