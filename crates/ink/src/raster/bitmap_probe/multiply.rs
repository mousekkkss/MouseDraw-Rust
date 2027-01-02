//! Isolate the ordinary full-strength Multiply call, not the A16 page
//! shortcut. Keep the same f64 expression order as blend::compute.
use super::*;
use crate::raster::bitmap_multiply::{Custom, DIRECT, Fixed, PACKETS};

mod strokes;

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
