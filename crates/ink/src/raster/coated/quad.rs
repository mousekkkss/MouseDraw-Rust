//! Evaluate four independent, fully covered fine bitmap contacts at once.
//! Preserve each tap's f32 coverage and the ordered f64 density update.
//! Empty lanes go through the scalar gate (a zero word is not a zero sample).
use super::*;

impl<const N: usize> Line<N> {
    #[inline(always)]
    pub(super) fn fine_group<const COLOR: bool, const ONCE: bool>(
        &mut self, at: usize, samples: [(f32, Color); 4],
        flow: f32, ceiling: f32, material: bool, per_tip: bool,
    ) -> bool {
        let mut coverage = samples.map(|(amount, _)| amount);
        if !COLOR && per_tip {
            for i in 0..4 { coverage[i] *= self.sheet[at + i]; }
        }
        if coverage.contains(&0.) { return false; }
        let pixels = &mut self.paint[at..at + 4];
        let old: [f64; 4] = std::array::from_fn(|i| f64::from(pixels[i][3]));
        let density = coverage.map(|v| f64::from(v) * f64::from(flow));
        let next: [f64; 4] = std::array::from_fn(|i| old[i] + (65535. - old[i]) * density[i]);
        let mut result = samples.map(|(_, c)| c);
        if COLOR && old != [0.; 4] {
            // At zero alpha the first deposit must replace even hidden
            // RGB. A unit gain is exact here: both channels and their
            // difference are small integers. x86 handles the choice
            // once per pixel. ARM is faster skipping hidden channels.
            let gain: [f64; 4] = std::array::from_fn(|i| {
                if cfg!(target_arch = "x86_64") && old[i] == 0. { 1. } else { 65535. * density[i] / next[i].max(1.) }
            });
            for c in 0..3 {
                for i in 0..4 {
                    if cfg!(target_arch = "x86_64") || old[i] != 0. {
                        let before = f64::from(pixels[i][c]);
                        let target = f64::from(result[i][c]);
                        result[i][c] = (before + (target - before) * gain[i] + 0.5) as u16;
                    }
                }
            }
        }
        for i in 0..4 {
            if !ONCE {
                let factor = if material { self.sheet[at + i] } else { 1. };
                self.peak[at + i] = self.peak[at + i].max(unit(ceiling * factor));
            }
            result[i][3] = (next[i] + 0.5) as u16;
            pixels[i] = result[i];
        }
        self.touched[at..at + 4].fill(true);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare<const COLOR: bool>() {
        let cases = [0., f32::MIN_POSITIVE, 0.25 / 65535., 0.5 / 65535., 0.01, 0.75, 0.99999, 1.];
        let alpha = [0, 0, 0, 0, 1, 32767, 65534, 65535];
        for (n, &amount) in cases.iter().enumerate() {
            for &flow in &cases[1..] {
                for (material, per_tip) in [(true, false), (false, true), (false, false)] {
                    let mut line = Line {
                        paint: std::array::from_fn(|i| [0, 34029, 433, alpha[(i + n) % 8]]),
                        touched: [false; 8], peak: [7, 0, 5, 109, 32768, 65534, 1, 2],
                        sheet: [0., 1., 0.1, 0.96, 0.5, 0.21, 1., 0.],
                    };
                    let values = [(amount, [65535, 13797, 2, 65535]), (0.72, [0, 34029, 433, 12]),
                                  (1., [65535, 65535, 65535, 4037]), (0.0000001, [3, 5, 7, 11])];
                    let mut reference = Line {
                        paint: line.paint, peak: line.peak, touched: line.touched, sheet: line.sheet,
                    };
                    let hit = line.fine_group::<COLOR, false>(2, values, flow, 0.72, material, per_tip);
                    assert_eq!(hit, amount != 0.);
                    if hit {
                        for (i, (mut a, paint)) in values.into_iter().enumerate() {
                            let i = i + 2;
                            if !COLOR && per_tip { a *= reference.sheet[i]; }
                            let factor = if material { reference.sheet[i] } else { 1. };
                            reference.peak[i] = reference.peak[i].max(unit(0.72 * factor));
                            reference.ink::<true, COLOR>(i, paint, 0, f64::from(a) * f64::from(flow));
                        }
                    }
                    assert_eq!(reference.paint, line.paint);
                    assert_eq!(reference.peak, line.peak);
                    assert_eq!(reference.touched, line.touched);
                }
            }
        }
    }

    #[test]
    fn a_mixed_group_replaces_every_hidden_word_even_below_half_a_density_unit() {
        let mut line = Line {
            paint: [[0; 4]; 4], touched: [false; 4], peak: [0; 4], sheet: [1.; 4],
        };
        for v in 0..=u16::MAX {
            let samples = [
                (f32::MIN_POSITIVE, [v, !v, v.rotate_left(4), 65535]),
                (0.25 / 65535., [!v, v, 0, 3]),
                (0.5, [65535, !v, v, 1]),
                (1., [v, 65535, 0, 0]),
            ];
            line.paint = [[!v, v, 65535, 0], [v, !v, 7, 0], [0, 1, 2, 1], [0, v, !v, 65535]];
            let prior = line.paint;
            assert!(line.fine_group::<true, false>(0, samples, 0.75, 0.73, true, false));
            for (i, (amount, ink)) in samples.into_iter().enumerate() {
                let mut d = Deposit { original: [0; 4], paint: prior[i] };
                d.add_density([0; 4], ink, f64::from(amount) * 0.75);
                assert_eq!(d.paint, line.paint[i]);
            }
        }
    }

    #[test]
    fn adjacent_fine_contacts_match_unscaled_peaks_and_each_rounded_channel() {
        compare::<false>();
        compare::<true>();
    }
}
