//! Paired throughput for immutable coating. Every marker covers a complete
//! observed plane, never a few selected coordinates. No upload or GPU time.
use super::*;
use sha2::{Digest, Sha256};

// Match the actual editor's selection-free layer explicitly. The generic
// Field has the conservative Surface defaults and would bypass batching.
struct Layer(Field);

impl Surface for Layer {
    fn size(&self) -> [u32; 2] { self.0.size() }
    fn row(&self, x: u32, y: u32) -> &[Color] { self.0.row(x, y) }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] { self.0.row_mut(x, y) }
    fn unmasked_layer(&self) -> bool { true }
}

fn add(hash: &mut Sha256, pixels: &[Color]) {
    for row in pixels.chunks_exact(WIDTH) {
        let mut raw = [0u8; WIDTH * 8];
        for (c, p) in raw.chunks_exact_mut(8).zip(row) {
            for (word, v) in c.chunks_exact_mut(2).zip(p) {
                word.copy_from_slice(&v.to_le_bytes());
            }
        }
        hash.update(raw);
    }
}

#[test]
#[ignore = "paired immutable bitmap packets on a hosted runner"]
fn bitmap_material_cost() {
    let singles = std::env::var_os("MD_MEASURE_SINGLES").is_some();
    let dry = std::env::var_os("MD_MEASURE_DRY_ROUNDS").is_some();
    let kinds = if dry { ["blank", "painted", "first", "solo"] }
        else { ["mask", "paper", "rgb", "multiply"] };
    let points = packet_fixture();
    let clear = Layer(Field { pixels: vec![[0; 4]; WIDTH * HEIGHT], writes: 0 });
    let original = Layer(Field { pixels: (0..WIDTH * HEIGHT).map(pigment).collect(), writes: 0 });
    for size in [256u32, 512, 1024, 2048, 4096] {
        for high in [false, true] {
            for kind in kinds {
                let singles = singles || matches!(kind, "first" | "solo");
                let original = if matches!(kind, "blank" | "first") { &clear } else { &original };
                let mut b = crate::tests::round::brush(size as f32, true);
                b.opacity = 0.76;
                b.stabilization = 0.;
                b.flow = 0.52;
                b.spacing = 0.085;
                b.minimum_size = 0.41;
                b.pressure_size = true;
                b.document_per_pixel = 1.;
                b.texture_angle = 0.39;
                b.texture_scale = 1.31;
                b.ratio = 0.82;
                b.angle = 0.43;
                b.tip = Some(if kind == "rgb" {
                    Texture::colored(97, 89, (0..97*89).map(pigment).collect()).unwrap()
                } else {
                    Texture::new(97, 89, (0..97*89).map(|i| pigment(i)[3]).collect()).unwrap()
                });
                if matches!(kind, "paper" | "rgb") {
                    b.paper = Some(Paper { depth: 0.71, stretch: 1.25 });
                }
                if kind == "multiply" {
                    b.paint_mode = PaintMode::Color(crate::blend::Blend::Multiply);
                }
                if dry {
                    b.tip = None;
                    b.ratio = 1.;
                    b.angle = 0.;
                    b.hardness = 0.63;
                    b.texture = Some(Texture::new(67, 59,
                        (0..67 * 59).map(|i| pigment(i)[3]).collect()).unwrap());
                    b.texture_strength = 0.81;
                }
                let mut pen = Stroke::new(b.for_precision(high), Tool::Brush, INK, 181);
                assert!(pen.can_batch_layer());
                if dry { assert!(pen.can_batch()); }
                let mut image = Painting { original, immutable: true,
                    current: Layer(Field { pixels: original.0.pixels.clone(), writes: 0 }) };
                assert!(image.immutable_pickup() && image.unmasked_layer());
                use crate::tests::measurement::{COATED, INTERIOR};
                COATED.set(0);
                INTERIOR.set(0);
                let mut dabs = vec![];
                let mut hash = Sha256::new();
                let mut total = 0;
                let mut marks = 0;
                for span in [0..8, 8..24] {
                    dabs.clear();
                    let at = Instant::now();
                    if singles {
                        for &point in &points[span] { pen.push_into(point, &mut image, &mut dabs); }
                    } else {
                        pen.push_batch_into(&points[span], &mut image, &mut dabs);
                    }
                    total += at.elapsed().as_nanos();
                    marks += dabs.len();
                    add(&mut hash, &image.current.0.pixels);
                }
                dabs.clear();
                let at = Instant::now();
                if singles {
                    for &point in &points[24..49] { pen.push_into(point, &mut image, &mut dabs); }
                    pen.finish_at_into(points[49], &mut image, &mut dabs);
                } else {
                    pen.finish_batch_at_into(&points[24..49], points[49], &mut image, &mut dabs);
                }
                total += at.elapsed().as_nanos();
                marks += dabs.len();
                add(&mut hash, &image.current.0.pixels);
                assert_ne!(image.current.0.writes, 0);
                let (packed, inside) = (COATED.get(), INTERIOR.get());
                println!("coat_visits {kind} {size} {high} {packed} {inside}");
                if dry {
                    assert_eq!(packed, 0);
                } else {
                    assert_eq!(packed == 0, singles, "wrong path for the benchmark");
                }
                assert!(marks > 1);
                println!("coat_case {kind} {size} {high} {marks} {total} {:x}", hash.finalize());
            }
        }
    }
}
