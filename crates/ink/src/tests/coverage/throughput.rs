//! Paired throughput for immutable coating. Every marker covers a complete
//! observed plane, never a few selected coordinates. No upload or GPU time.
use super::*;
use sha2::{Digest, Sha256};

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
    let points = packet_fixture();
    let original = Field { pixels: (0..WIDTH * HEIGHT).map(pigment).collect(), writes: 0 };
    for size in [256u32, 512, 1024, 2048, 4096] {
        for high in [false, true] {
            for kind in ["mask", "paper", "rgb", "multiply"] {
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
                let mut pen = Stroke::new(b.for_precision(high), Tool::Brush, INK, 181);
                assert!(pen.can_batch_layer());
                let mut image = Painting { original: &original, immutable: true,
                    current: Field { pixels: original.pixels.clone(), writes: 0 } };
                let mut dabs = vec![];
                let mut hash = Sha256::new();
                let mut total = 0;
                let mut marks = 0;
                for span in [0..8, 8..24] {
                    dabs.clear();
                    let at = Instant::now();
                    pen.push_batch_into(&points[span], &mut image, &mut dabs);
                    total += at.elapsed().as_nanos();
                    marks += dabs.len();
                    add(&mut hash, &image.current.pixels);
                }
                dabs.clear();
                let at = Instant::now();
                pen.finish_batch_at_into(&points[24..49], points[49], &mut image, &mut dabs);
                total += at.elapsed().as_nanos();
                marks += dabs.len();
                add(&mut hash, &image.current.pixels);
                assert_ne!(image.current.writes, 0);
                assert!(marks > 1);
                println!("coat_case {kind} {size} {high} {marks} {total} {:x}", hash.finalize());
            }
        }
    }
}
