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
}
