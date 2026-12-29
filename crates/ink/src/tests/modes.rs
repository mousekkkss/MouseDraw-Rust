use super::*;
use crate::blend::{Blend, blend, blend_at};

#[test]
fn all_pen_modes_hold_the_original_for_the_whole_deposit() {
    let previous = [13457, 53042, 22822, 31763];
    for (index, mode) in PaintMode::all().enumerate() {
        assert_eq!(mode.index(), index as u32);
        for opacity in [1., 0.5] {
            let brush = Brush {
                size: 12.,
                stabilization: 0.,
                paint_mode: mode,
                opacity,
                ..Brush::studio_default(Tool::Brush)
            };
            let mut g = Grid::blank(5);
            g.pixels.fill(previous);
            let points = [
                point(6.5, 16.5),
                point(73.5, 16.5),
                point(9.5, 16.5),
                point(62.5, 16.5),
            ];
            run(&mut g, Tool::Brush, brush.clone(), &points);
            let weight = crate::color::unit(opacity);
            for x in 14..57 {
                let expected = match mode {
                    PaintMode::Color(op) => blend_at(previous, INK, weight, op, x, 16),
                    PaintMode::Behind => blend(
                        [INK[0], INK[1], INK[2], weight],
                        previous,
                        65535,
                        Blend::Normal,
                    ),
                    PaintMode::Clear => crate::color::erase(previous, weight),
                };
                assert_eq!(
                    g.at(x as usize, 16),
                    expected,
                    "{mode:?} opacity={opacity} x={x}"
                );
            }
            assert_eq!(g.at(71, 38), previous);
        }
    }
}

#[test]
fn custom_ink_obeys_alpha_lock_and_a_fractional_selection() {
    let prior = [15704, 35219, 4241, 3452];
    for mode in PaintMode::all() {
        let mut g = Grid::blank(7);
        g.locked = true;
        g.mask = Some(vec![13070; W * H]);
        g.pixels[15 * W + 8] = prior;
        let b = Brush {
            paint_mode: mode,
            ..Brush::studio_default(Tool::Brush)
        };
        run(&mut g, Tool::Brush, b, &[point(8.5, 15.5)]);
        let c = g.at(8, 15);
        assert_eq!(c[3], prior[3]);
        assert_eq!(g.at(9, 15), [0; 4]);
        if let PaintMode::Color(op) = mode {
            let e = blend_at([prior[0], prior[1], prior[2], 65535], INK, 13070, op, 8, 15);
            assert_eq!(c[..3], e[..3], "{mode:?}");
        } else {
            assert_eq!(c, prior);
        }
    }
}
