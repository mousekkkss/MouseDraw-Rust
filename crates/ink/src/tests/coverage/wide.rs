//! A valid pencil diameter can trace a much wider bounding rectangle.
//! Verify both halves of a split scanline, its selection and its real lift.
use super::*;
use crate::tests::measurement::WIDE_PACKETS;

#[derive(Clone)]
struct Strip {
    width: usize,
    height: usize,
    pixels: Vec<Color>,
    mask: Option<Vec<u16>>,
}

impl Strip {
    fn range(&self, x: u32, y: u32) -> std::ops::Range<usize> {
        let col = x as usize;
        let start = col + y as usize * self.width;
        start..start + (127 - col % 127).min(self.width - col)
    }
}

impl Surface for Strip {
    fn size(&self) -> [u32; 2] { [self.width as u32, self.height as u32] }
    fn row(&self, x: u32, y: u32) -> &[Color] { &self.pixels[self.range(x,y)] }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let range = self.range(x,y);
        &mut self.pixels[range]
    }
    fn mask(&self, x: u32, y: u32) -> Option<&[u16]> {
        self.mask.as_ref().map(|v| &v[self.range(x,y)])
    }
}

#[test]
fn wider_than_one_scanline_keeps_each_contact_and_alpha_in_order() {
    for (vertical, high, immutable, masked, single_release) in [
        (false, true, true, false, false),
        (false, false, true, true, true),
        (false, true, false, true, false),
        (true, true, true, true, false),
        (true, false, false, false, true),
    ] {
        let (width,height) = if vertical { (11, 7997) } else { (7997, 19) };
        let length = width * height;
        let source = Strip {
            width, height,
            pixels: (0..length).map(|i| if i%5 == 0 { [71,21,57314,0] } else { pigment(i) }).collect(),
            mask: masked.then(|| (0..length).map(|i| if i%7 == 0 { 0 } else { pigment(i)[3] }).collect()),
        };
        let mut reference = source.clone();
        let mut target = Painting { original: &source, current: source.clone(), immutable };
        let b = Brush {
            size: 4096., spacing: 0.085, hardness: 0.63, opacity: 0.76, flow: 0.51,
            stabilization: 0., pressure_size: false, document_per_pixel: 1.,
            ..super::super::round::brush(4096., true)
        }.for_precision(high);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 1983);
        let mut slow = Stroke::new(b, Tool::Brush, INK, 1983).scalar_reference();
        assert!(pen.can_batch());
        let inputs: Vec<_> = (0..27).map(|i| {
            let x = 2310.5 + 259. * (13 - (i - 13i32).abs()) as f32;
            let y = 3.5 + (i%5) as f32;
            let (x,y) = if vertical { (y,x) } else { (x,y) };
            InkPoint::new(x, y, 0.92, i as u64 * 4167)
        }).collect();
        let (mut expected, mut actual) = (Vec::new(), Vec::new());
        WIDE_PACKETS.set(0);
        for &p in &inputs[..14] { slow.push_into(p, &mut reference, &mut expected); }
        pen.push_batch_into(&inputs[..14], &mut target, &mut actual);
        assert_eq!(actual, expected);
        assert!(reference.pixels == target.current.pixels, "wide prefix");
        assert!(WIDE_PACKETS.get() > 0, "wide packet fell back to single impressions");
        let (&last, rest) = inputs[14..].split_last().unwrap();
        for &p in rest { slow.push_into(p, &mut reference, &mut expected); }
        slow.finish_at_into(last, &mut reference, &mut expected);
        if single_release {
            pen.push_batch_into(rest, &mut target, &mut actual);
            pen.finish_at_into(last, &mut target, &mut actual);
        } else {
            pen.finish_batch_at_into(rest, last, &mut target, &mut actual);
        }
        assert_eq!(actual, expected);
        assert!(reference.pixels == target.current.pixels, "wide lift");
    }
}
