//! Vertical sections of the decorative heads. Integrating fractional
//! spans keeps a hairline or the end of a leaf even between pixel centres.
use super::{Program, alpha};

/// Four concave sides. On a quadrant, solve x(t) for the distance to
/// the vertical axis, then evaluate the height at that same parameter.
fn star(x: f64) -> f64 {
    let u = x.abs();
    if u >= 0.85 { return 0.; }
    let t = 2. * u / (0.2 + (0.04 + 2.6 * u).sqrt());
    (1. - t) * (1. - 0.8 * t)
}

/// The slanted leaf has a cubic upper edge and a quadratic lower edge.
/// Both are monotone in x. The upper derivative is at least 1.44, so
/// a fixed number of inverse iterations works up to the very tips.
fn leaf(x: f64) -> (f64, f64) {
    let dx = 1. + x;
    let mut t = 0.5 * dx;
    for _ in 0..5 {
        let error = t * (1.44 + t * (0.42 + t * 0.14)) - dx;
        t -= error / (1.44 + t * (0.84 + 0.42 * t));
    }
    let s = dx / (1.28 + (1.6384 - 0.56 * dx).sqrt());
    let top = 0.2 + t * (-2.1 + t * (1.5 + t * 0.03));
    let bottom = 0.2 + s * (0.64 - s * 1.21);
    (top, bottom)
}

pub(super) fn render(dst: &mut [u16], n: usize, kind: Program) {
    const STRIPS: usize = 8;
    let mut column = vec![0_f64; n];
    let radius = n as f64 * 0.5;
    let slopes = (3.58_f64.tan(), 4.15_f64.tan());
    for i in 0..n {
        column.fill(0.);
        let mut fill = |top: f64, bottom: f64| {
            if top >= bottom { return; }
            let lo = (top + 1.) * radius;
            let hi = (bottom + 1.) * radius;
            let first = (lo.floor() as usize).min(n);
            let end = (hi.ceil() as usize).min(n);
            for (j, value) in column[first..end].iter_mut().enumerate() {
                let y = (first + j) as f64;
                *value += hi.min(y + 1.) - lo.max(y);
            }
        };
        for index in 0..STRIPS {
            let offset = (index as f64 + 0.5) / STRIPS as f64;
            let x = (i as f64 + offset) / radius - 1.;
            match kind {
                Program::Star => {
                    let height = star(x);
                    fill(-height, height);
                }
                Program::Leaf => {
                    let (top, bottom) = leaf(x);
                    fill(top, bottom);
                }
                Program::Ring => {
                    let half = |r: f64| (r * r - x * x).max(0.).sqrt();
                    // Full outer band and a separately clipped crescent
                    // in the top left, with straight radial ends.
                    let (outer, inner) = (half(0.959), half(0.901));
                    fill(-outer, -inner);
                    fill(inner, outer);
                    if x < 0. {
                        let a = half(0.64).max(-x * slopes.0);
                        let b = half(0.78).min(-x * slopes.1);
                        fill(-b, -a);
                    }
                }
                _ => unreachable!("unsupported geometric head"),
            }
        }
        for (v, value) in dst[i..].iter_mut().step_by(n).zip(&column) {
            *v = alpha(*value / STRIPS as f64);
        }
    }
}
