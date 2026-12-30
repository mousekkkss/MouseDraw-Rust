//! One definition of coverage feathering for selections and pixel masks.
//! Keep the whole of each separable pass in floating point. In particular
//! no 8-bit conversion is allowed between horizontal and vertical passes.
#[derive(Clone, Debug)]
pub struct Kernel {
    radius: usize,
    edge: f64,
    taps: Vec<f64>,
    passes: usize,
}

impl Kernel {
    pub fn new(amount: f64, gaussian: bool) -> Self {
        let s = if amount.is_finite() {
            amount.clamp(0., 65536.)
        } else {
            0.
        };
        if !gaussian || s == 0. {
            return Self {
                radius: if gaussian {
                    0
                } else {
                    (s.round() as usize).max(1)
                },
                edge: 0.,
                taps: Vec::new(),
                passes: 1,
            };
        }
        if s <= 4. {
            let radius = (s * 4.).ceil() as usize;
            let mut taps: Vec<_> = (0..=radius)
                .map(|i| (-0.5 * (i as f64 / s).powi(2)).exp())
                .collect();
            let sum = 2. * taps.iter().sum::<f64>() - 1.;
            for v in &mut taps {
                *v /= sum;
            }
            return Self {
                radius,
                edge: 0.,
                taps,
                passes: 1,
            };
        }
        // Three equal-variance boxes with fractional endpoints retain
        // continuous radius control and a constant cost per pixel.
        let n = (s.hypot(0.5) - 0.5).floor();
        let variance = s * s / 3.;
        let edge = ((2. * n + 1.) * (variance - n * (n + 1.) / 3.)
            / (2. * ((n + 1.).powi(2) - variance)))
            .clamp(0., 1.);
        Self {
            radius: n as usize,
            edge,
            taps: Vec::new(),
            passes: 3,
        }
    }
    pub fn radius(&self) -> usize {
        self.radius
    }
    pub fn halo(&self) -> usize {
        self.passes * (self.radius + usize::from(self.edge > 0.))
    }
    fn step(&self, values: &mut [f64], keep: bool, pad: &mut Vec<f64>) {
        let n = values.len();
        if n == 0 || self.radius == 0 {
            return;
        }
        let margin = self.radius + 1;
        pad.resize(n + 2 * margin, 0.);
        pad[..margin].fill(if keep { values[0] } else { 0. });
        pad[margin..margin + n].copy_from_slice(values);
        pad[margin + n..].fill(if keep { values[n - 1] } else { 0. });
        if self.taps.is_empty() {
            let divisor = (2 * self.radius + 1) as f64 + 2. * self.edge;
            let mut total = pad[1..2 * margin].iter().sum::<f64>();
            for (i, v) in values.iter_mut().enumerate() {
                let right = pad[i + 2 * margin];
                *v = (total + (pad[i] + right) * self.edge) / divisor;
                total += right - pad[i + 1];
            }
        } else {
            for (i, v) in values.iter_mut().enumerate() {
                let k = i + margin;
                let mut sum = pad[k] * self.taps[0];
                for d in 1..=self.radius {
                    sum += self.taps[d] * (pad[k - d] + pad[k + d]);
                }
                *v = sum;
            }
        }
    }
    pub(super) fn line(&self, values: &mut [f64], keep: bool, pad: &mut Vec<f64>) {
        for _ in 0..self.passes {
            self.step(values, keep, pad);
        }
    }
    /// Callers processing a large field can cancel between line batches.
    pub fn apply<E>(
        &self,
        values: &mut [f64],
        [w, h]: [usize; 2],
        keep: bool,
        mut check: impl FnMut() -> Result<(), E>,
    ) -> Result<(), E> {
        if w == 0 || h == 0 {
            return Ok(());
        }
        assert_eq!(w.checked_mul(h), Some(values.len()));
        let mut pad = Vec::new();
        for (i, row) in values.chunks_exact_mut(w).enumerate() {
            if i % 32 == 0 {
                check()?;
            }
            self.line(row, keep, &mut pad);
        }
        let mut column = vec![0.; h];
        for x in 0..w {
            if x % 32 == 0 {
                check()?;
            }
            for (y, v) in column.iter_mut().enumerate() {
                *v = values[y * w + x];
            }
            self.line(&mut column, keep, &mut pad);
            for (y, &v) in column.iter().enumerate() {
                values[y * w + x] = v;
            }
        }
        Ok(())
    }
}
