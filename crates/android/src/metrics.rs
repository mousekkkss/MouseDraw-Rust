//! Host-neutral validation of the Android display, thermal and memory reports.
//! Memory quantities are carried as exact whole MiB, never byte counts.
#[derive(Debug, PartialEq)]
pub(crate) enum Metric {
    Hz(f32),
    Thermal(u8),
    PowerSaver(bool),
    Memory {
        available_mib: u32,
        total_mib: u32,
        low: bool,
    },
}

pub(crate) fn decode(code: i32, a: f32, b: f32, c: f32) -> Option<Metric> {
    const EXACT: f32 = (1 << 24) as f32;
    match code {
        1 if (1.0..=1000.0).contains(&a) => Some(Metric::Hz(a)),
        12 if (0.0..=6.0).contains(&a) && a.fract() == 0.0 => Some(Metric::Thermal(a as u8)),
        15 if a == 0.0 || a == 1.0 => Some(Metric::PowerSaver(a == 1.0)),
        13 if (1.0..=EXACT).contains(&b)
            && (0.0..=b).contains(&a)
            && a.fract() == 0.0
            && b.fract() == 0.0
            && (c == 0.0 || c == 1.0) =>
        {
            Some(Metric::Memory {
                available_mib: a as u32,
                total_mib: b as u32,
                low: c == 1.0,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_fractional_rates_and_the_full_thermal_status_range() {
        for rate in [23.976, 59.94, 120.0, 144.0, 240.0] {
            assert_eq!(decode(1, rate, 0.0, 0.0), Some(Metric::Hz(rate)));
        }
        for level in 0..=6 {
            assert_eq!(
                decode(12, f32::from(level), 0.0, 0.0),
                Some(Metric::Thermal(level))
            );
        }
        for invalid in [f32::NAN, f32::INFINITY, 0.0, -1.0, 1001.0] {
            assert!(decode(1, invalid, 0.0, 0.0).is_none());
        }
        for invalid in [-1.0, 1.1, 7.0, f32::NAN, f32::INFINITY] {
            assert!(decode(12, invalid, 0.0, 0.0).is_none());
        }
    }

    #[test]
    fn power_saver_accepts_only_the_two_platform_values() {
        assert_eq!(decode(15, 0., 0., 0.), Some(Metric::PowerSaver(false)));
        assert_eq!(decode(15, 1., 0., 0.), Some(Metric::PowerSaver(true)));
        for value in [-1., 0.5, 2., f32::NAN, f32::INFINITY] {
            assert!(decode(15, value, 0., 0.).is_none());
        }
    }

    #[test]
    fn memory_reports_distinguish_zero_available_from_an_invalid_total() {
        assert_eq!(
            decode(13, 0.0, 8192.0, 1.0),
            Some(Metric::Memory {
                available_mib: 0,
                total_mib: 8192,
                low: true,
            })
        );
        assert_eq!(
            decode(13, 2345.0, 16384.0, 0.0),
            Some(Metric::Memory {
                available_mib: 2345,
                total_mib: 16384,
                low: false,
            })
        );
        for (a, b, c) in [
            (0.0, 0.0, 1.0),
            (3.0, 2.0, 0.0),
            (1.5, 10.0, 0.0),
            (1.0, 10.0, 2.0),
            (0.0, f32::INFINITY, 0.0),
            (f32::NAN, 10.0, 1.0),
        ] {
            assert!(decode(13, a, b, c).is_none());
        }
    }
}
