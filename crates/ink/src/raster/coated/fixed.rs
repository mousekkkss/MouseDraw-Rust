//! The monochrome packet guard is outside the pixel loop. A previous
//! pigment plane must never tint a newly touched slot, even at weight zero.
use super::*;
use crate::{blend::Blend, raster::bitmap_multiply::Fixed};

#[test]
fn fixed_output_replaces_old_tints_but_not_holes_or_hidden_zero_weight_words() {
    let ink = [56321, 173, 36087, 47777];
    let prior = [97, 9907, 1020, 32768];
    let mut line = Line {
        paint: [prior; 9], touched: [false; 9], sheet: [1.; 9], peak: [43117; 9],
    };
    let brush = Brush { paint_mode: PaintMode::Color(Blend::Multiply), ..Default::default() };
    let fixed = Fixed::new(ink);
    line.ink::<false, false>(1, ink, 11731, 0.);
    line.ink::<true, false>(2, ink, 0, 0.031);
    line.paint[3][3] = 0;
    line.ink::<true, false>(3, ink, 0, 0.25 / 65535.);
    let samples = [(0.25, ink), (1., ink), (0.04, ink), (0.13, ink)];
    assert!(line.fine_group::<false>(4, samples, 0.63, 0.77, true, false));
    let mut base = [[91, 32711, 0, 24195]; 9];
    base[2][3] = 65535;
    base[3][3] = 0;
    let mut current = base;
    current[0] = prior;
    current[8] = prior;
    let visited = std::cell::Cell::new(0usize);
    let range = line.project(&mut current, 56431, true, |i, pigment, weight| {
        visited.set(visited.get() | (1 << i));
        assert_eq!(pigment[..3], ink[..3]);
        if i == 3 { assert_eq!(weight, 0); }
        let value = fixed.apply(base[i], weight);
        assert_eq!(value, brush.lay_ink(base[i], pigment, weight, false, i as u32, 0));
        value
    });
    assert_eq!(visited.get(), 0b1111_1110);
    assert_eq!(range, (1, 8));
    assert_eq!(current[0], prior);
    assert_eq!(current[3], base[3]);
    assert_eq!(current[8], prior);
}
