//! Pure coordinate and time conversions shared by the Win32 input paths.

/// Calibrated screens can be left of the primary display. Avoid truncating
/// negative coordinates. A mismatched driver transform must not make the tip
/// jump across the screen, so fall back to its raw pixel location.
pub fn precise_axis(raw: i32, himetric: i32, axis: Option<(i32, f64)>) -> f64 {
    let Some((origin, scale)) = axis else {
        return raw as f64;
    };
    let value = f64::from(origin) + f64::from(himetric) * scale;
    if (value - f64::from(raw)).abs() <= 1.0 {
        value
    } else {
        raw as f64
    }
}

pub fn ticks_to_us(count: u64, frequency: u64) -> u64 {
    ((u128::from(count) * 1_000_000) / u128::from(frequency.max(1))) as u64
}

/// Older devices supply only the 32-bit tick clock. Anchor each group of
/// samples to a single QPC reading and tolerate rollover every 49.7 days.
pub fn message_us(now_us: u64, now_ms: u32, message_ms: u32) -> u64 {
    let age_ms = now_ms.wrapping_sub(message_ms) as i32;
    now_us.saturating_sub(age_ms.max(0) as u64 * 1000)
}

/// Synchronize the coarse Windows message clock to QPC without injecting
/// event-loop dispatch jitter into every speed/pressure sample. Re-anchor
/// for clock discontinuities or a long idle interval, including sleep.
#[derive(Default)]
pub struct TickAnchor(Option<(u64, u32)>);

impl TickAnchor {
    pub fn align(&mut self, qpc_us: u64, tick_ms: u32) -> u64 {
        let mut aligned = qpc_us;
        if let Some((base_us, base_ms)) = self.0 {
            let elapsed = tick_ms.wrapping_sub(base_ms);
            let estimate = base_us.saturating_add(u64::from(elapsed) * 1000);
            if elapsed < 60_000 && estimate.abs_diff(qpc_us) <= 20_000 {
                aligned = estimate.min(qpc_us);
            }
        }
        self.0 = Some((aligned, tick_ms));
        aligned
    }
}

/// Each tilt angle is measured against the upright pen in its own plane.
/// The ray projected onto a y-down canvas determines brush orientation.
pub fn azimuth(tilt_x: f32, tilt_y: f32) -> f32 {
    if tilt_x == 0.0 && tilt_y == 0.0 {
        return 0.0;
    }
    let limit = std::f32::consts::FRAC_PI_2 - 1.0e-6;
    let project = |angle: f32| angle.clamp(-limit, limit).tan();
    project(tilt_y).atan2(project(tilt_x))
}

/// The mouse history uses unsigned 16-bit screen coordinates. Select the
/// representation closest to the current point on the virtual desktop.
pub fn signed_axis(value: i32, anchor: i32) -> i32 {
    anchor.saturating_add(value.wrapping_sub(anchor) as i16 as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

    #[test]
    fn retains_subpixel_offsets_on_secondary_displays() {
        assert_eq!(precise_axis(-970, 3803, Some((-1920, 0.25))), -969.25);
        assert_eq!(precise_axis(-970, 3803, Some((0, 0.25))), -970.0);
        assert_eq!(signed_axis(0xff00, -255), -256);
        assert_eq!(signed_axis(33_003, 33_000), 33_003);
    }

    #[test]
    fn clock_conversion_survives_rollover_and_long_uptime() {
        assert_eq!(message_us(99_000, 4, u32::MAX - 2), 92_000);
        assert_eq!(message_us(99_000, 4, 5), 99_000);
        assert_eq!(
            ticks_to_us(1_000_000_000_000_123, 10_000_000),
            100_000_000_000_012
        );
    }

    #[test]
    fn pen_direction_preserves_quadrants() {
        assert_eq!(azimuth(0.0, 0.0), 0.0);
        assert!((azimuth(0.3, 0.3) - FRAC_PI_4).abs() < 1e-6);
        assert!((azimuth(0.0, -FRAC_PI_2) + FRAC_PI_2).abs() < 1e-6);
        assert!(azimuth(-FRAC_PI_2, 0.01) > FRAC_PI_2);
    }

    #[test]
    fn delayed_message_dispatch_does_not_change_the_device_interval() {
        let mut anchor = TickAnchor::default();
        let first = anchor.align(100_000, u32::MAX - 7);
        let second = anchor.align(120_500, 8);
        assert_eq!(second - first, 16_000);
        assert_eq!(anchor.align(121_500, 8), second);
        assert_eq!(anchor.align(123_000, 16), 123_000);
        assert_eq!(anchor.align(13_000_000, 32), 13_000_000);
    }
}
