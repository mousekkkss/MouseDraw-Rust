use super::*;
use crate::{Stroke, Surface, blend::Pigment};

const W: usize = 107;
const H: usize = 21;

#[derive(Clone)]
struct Sheet {
    original: Vec<Color>,
    pixels: Vec<Color>,
    weights: bool,
    accepted: usize,
    refused: usize,
}

fn span(x: u32, y: u32) -> std::ops::Range<usize> {
    let offset = W * y as usize;
    offset + x as usize..offset + W.min((x as usize / 43 + 1) * 43)
}

impl Surface for Sheet {
    fn size(&self) -> [u32; 2] { [W as u32, H as u32] }
    fn row(&self, x: u32, y: u32) -> &[Color] { &self.pixels[span(x, y)] }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { &mut self.pixels[span(x, y)] }
    fn has_baseline(&self) -> bool { true }
    fn immutable_pickup(&self) -> bool { true }
    fn unmasked_layer(&self) -> bool { true }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(&self.original[span(x, y)])
    }
    fn recover_multiply(&self) -> bool { self.weights }

    // Alternate an accepted A16 weight row and a refusal. Accepted rows
    // project through the generic blend without ever touching the fast path.
    fn update_multiply(&mut self, x: u32, y: u32, [r, g, b]: [u16; 3],
                       weights: &[u16], touched: &[bool]) -> bool {
        assert!(self.weights);
        if y % 2 != 0 {
            self.refused += 1;
            return false;
        }
        self.accepted += 1;
        let range = span(x, y);
        assert!(range.len() >= weights.len());
        for (i, &w) in weights.iter().enumerate() {
            if !touched[i] { continue; }
            let k = range.start + i;
            self.pixels[k] = crate::blend::blend(self.original[k], [r,g,b,w], 65535, Blend::Multiply);
        }
        true
    }
}

fn fixture_plane(high: bool, weights: bool) -> Sheet {
    let original: Vec<_> = (0..W*H).map(|i| {
        let v = (i as u16).wrapping_mul(24713);
        let alpha = [0, 1, 65535, 65534, 32768, v][i % 6];
        let pixel = base(v, alpha);
        if high { pixel } else { pixel.map(|q| (q >> 8) * 257) }
    }).collect();
    Sheet { pixels: original.clone(), original, weights, accepted: 0, refused: 0 }
}

#[test]
fn direct_then_packet_previews_and_lift_match_the_scalar_multiply_word_for_word() {
    let points: Vec<_> = [51., 97., 5., -17., 121., 73., 1., 81., 29., 77., 10.]
        .into_iter().enumerate().map(|(i, x)| {
            InkPoint::new(x + 0.25, (i * 7 % H) as f32 + 0.375,
                0.49 + (i % 4) as f32 * 0.135, i as u64 * 4167)
        }).collect();
    let up = InkPoint::new(99.125, 8.5, 0.13, 11 * 4167);
    for high in [false, true] {
        for (size, paper) in [(256, false), (1024, true), (4096, false)] {
            let (mut b, _) = fixture(false, high, size);
            b.spacing = 0.011;
            b.opacity = 0.79;
            if paper { b.paper = Some(Paper { depth: 0.71, stretch: 1.25 }); }
            let mut ink = INK;
            ink[3] = 42109;
            assert!(Fixed::bitmap(&b, ink).is_some());
            let mut serial = Stroke::new(b.clone(), Tool::Brush, ink, 157).scalar_reference();
            let mut batched = Stroke::new(b, Tool::Brush, ink, 157);
            assert!(batched.can_batch_layer());
            let mut output = fixture_plane(high, high && size == 4096);
            let mut reference = output.clone();
            reference.weights = false;
            let (mut raw, mut actual) = (Vec::new(), Vec::new());
            DIRECT.set(0);
            PACKETS.set(0);
            let mut begin = 0;
            for end in [1, 5, 7] {
                for &p in &points[begin..end] {
                    serial.push_into(p, &mut reference, &mut raw);
                }
                if begin == 0 { batched.push_into(points[0], &mut output, &mut actual); }
                else { batched.push_batch_into(&points[begin..end], &mut output, &mut actual); }
                assert_eq!(actual, raw);
                check(&reference.pixels, &output.pixels);
                begin = end;
            }
            assert!(DIRECT.get() > 0 && PACKETS.get() > 0);
            PACKETS.set(0);
            for &p in &points[begin..] { serial.push_into(p, &mut reference, &mut raw); }
            let _ = serial.finish_at_into(up, &mut reference, &mut raw);
            let _ = batched.finish_batch_at_into(&points[begin..], up, &mut output, &mut actual);
            assert!(PACKETS.get() > 0);
            assert_eq!(raw, actual);
            check(&reference.pixels, &output.pixels);
            assert_ne!(output.pixels, output.original);
            if output.weights { assert!(output.accepted > 0 && output.refused > 0); }
        }
    }
}

#[test]
fn tint_changes_and_noneligible_pigments_keep_generic_transfer() {
    let (mut b, _) = fixture(false, true, 1024);
    let other = [0, 65535, 9, 3];
    let dst = [911, 45099, 863, 41793];
    let verify = |b: &Brush, src| {
        DIRECT.set(0);
        let visible = Custom::new(b, INK).apply(dst, src, 12719, 7, 3);
        assert_eq!(visible, b.lay_ink(dst, src, 12719, false, 7, 3));
        assert_eq!(DIRECT.get(), 0);
    };
    verify(&b, other);
    b.tip = fixture(true, true, 1024).0.tip;
    verify(&b, INK);
    b.tip = Texture::new(1, 1, vec![65535]);
    b.paint_mode = PaintMode::Color(Blend::Dissolve);
    verify(&b, INK);
    b.paint_mode = PaintMode::default();
    b.controls.pigment = Some(Pigment { mode: Blend::Multiply, strength: 0.73, suggestion: None });
    verify(&b, INK);
}
