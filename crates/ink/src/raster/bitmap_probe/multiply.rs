//! Isolate the ordinary full-strength Multiply call, not the A16 page
//! shortcut. Keep the same f64 expression order as blend::compute.
use super::*;

struct Fixed {
    rgb: [u16; 3],
    tint: [f64; 3],
}

const WHITE: f64 = 65535.;

impl Fixed {
    fn new([r, g, b, _]: Color) -> Self {
        let rgb = [r, g, b];
        Self { rgb, tint: rgb.map(|v| f64::from(v) / WHITE) }
    }

    #[inline]
    fn apply(&self, base: Color, weight: u16) -> Color {
        if weight == 0 { return base; }
        if base[3] == 0 {
            let [r, g, b] = self.rgb;
            return [r, g, b, weight];
        }
        let da = f64::from(base[3]) / WHITE;
        let sa = (f64::from(weight) * WHITE) / (WHITE * WHITE);
        let remain = da * (1. - sa);
        let cov = remain + sa;
        let pack = |v: f64| (v * WHITE + 0.5) as u16;
        let channel = |i: usize| {
            let a = f64::from(base[i]) / WHITE;
            let mixed = a * self.tint[i];
            if da == 1. && cov == 1. {
                pack(a * remain + sa * mixed)
            } else {
                pack((a * remain + sa * ((1. - da) * self.tint[i] + da * mixed)) / cov)
            }
        };
        [channel(0), channel(1), channel(2), pack(cov)]
    }
}

fn base(w: u16, a: u16) -> Color {
    [w.rotate_left(9), w.wrapping_mul(4597), !w, a]
}

fn brush() -> Brush {
    Brush { paint_mode: PaintMode::Color(Blend::Multiply), ..Default::default() }
}

#[test]
fn fixed_tint_matches_all_weights_and_hidden_destination_channels() {
    let b = brush();
    for ink in [INK, [0, 65535, 32768, 173], [65535, 65534, 1, 0]] {
        let fixed = Fixed::new(ink);
        for weight in 0..=u16::MAX {
            for alpha in [0, 1, weight.wrapping_mul(31513), 65534, 65535] {
                let dst = base(weight, alpha);
                let reference = b.lay_ink(dst, ink, weight, false, 9, 33);
                assert_eq!(fixed.apply(dst, weight), reference, "w={weight}, a={alpha}");
            }
        }
    }
}

pub(super) fn timings() {
    let b = brush();
    for kind in ["partial", "opaque", "mixed"] {
        let inputs: Vec<_> = (0..=u16::MAX).map(|w| {
            let varying = w.wrapping_mul(31513).clamp(1, 65534);
            let alpha = match kind {
                "partial" => varying,
                "opaque" => 65535,
                _ => [0, 1, varying, 65535, varying, varying, 65534, 65535][w as usize % 8],
            };
            (base(w, alpha), w.wrapping_mul(19249))
        }).collect();
        pair(&format!("blend kind=multiply base={kind}"), |trial, out| {
            let ink = black_box(INK);
            let input = black_box(inputs.as_slice());
            if trial {
                let tint = Fixed::new(ink);
                for (dst, &(d, w)) in out.iter_mut().zip(input) {
                    *dst = tint.apply(d, w);
                }
            } else {
                let brush = black_box(&b);
                for (i, (dst, &(d, w))) in out.iter_mut().zip(input).enumerate() {
                    *dst = brush.lay_ink(d, ink, w, false, i as u32 % 128, i as u32 / 128);
                }
            }
        });
    }
}
