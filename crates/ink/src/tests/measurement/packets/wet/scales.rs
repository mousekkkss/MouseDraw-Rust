//! Clipped 1536 x 768 marks with a generated pickup layer and transparent holes.
use super::*;
use sha2::{Digest, Sha256};

#[test]
#[ignore = "wet edges and transport with observed packets, release only"]
fn wash_material_cost() {
    let pts = packet_fixture();
    let mut base: Vec<_> = (0..WIDTH*HEIGHT).map(pigment).collect();
    for (i, p) in base.iter_mut().enumerate() {
        if (i % WIDTH / 128 + i / WIDTH / 128) % 5 == 0 { *p = [0;4]; }
    }
    for size in [256u32,512,1024,2048,4096] {
        for high in [false,true] {
            for kind in ["wet","smudge"] {
                let (b,tool) = if kind == "smudge" {
                    (Brush { size: size as f32, smudge_strength: 0.72,
                        smudge_blur: 0.37, drag: 0.57, spacing: 0.076,
                        stabilization: 0., minimum_size: 0.54,
                        ..Brush::studio_default(Tool::Smudge) }.for_precision(high), Tool::Smudge)
                } else { (wet_brush(high,size as f32,true,true), Tool::Brush) };
                let mut g = field(base.clone());
                let mut pen = Some(Stroke::new(b,tool,INK,17));
                let mut hash = Sha256::new();
                let mut total = 0;
                let mut marks = 0;
                let mut dabs = Vec::new();
                for range in [0..16,16..32,32..49] {
                    dabs.clear();
                    let now = Instant::now();
                    if kind == "smudge" {
                        for &p in &pts[range.clone()] { pen.as_mut().unwrap().push_into(p,&mut g,&mut dabs); }
                        if range.end == 49 { pen.take().unwrap().finish_at_into(pts[49], &mut g, &mut dabs); }
                    } else {
                        let mut image = Snapshot { image: &mut g, before: &base, complete: true };
                        if range.end == 49 {
                            pen.take().unwrap().finish_batch_at_into(&pts[range],pts[49],&mut image,&mut dabs);
                        } else {
                            pen.as_mut().unwrap().push_batch_into(&pts[range], &mut image, &mut dabs);
                        }
                    }
                    total += now.elapsed().as_nanos();
                    marks += dabs.len();
                    for row in g.pixels.chunks_exact(WIDTH) {
                        let mut bytes = [0u8;WIDTH*8];
                        for (out, &v) in bytes.chunks_exact_mut(2).zip(row.iter().flatten()) {
                            out.copy_from_slice(&v.to_le_bytes());
                        }
                        hash.update(bytes);
                    }
                }
                assert!(pen.is_none() && marks > 0 && g.pixels != base, "{size} {high} {kind}");
                println!("wash_case {kind} {size} {high} {marks} {total} {:x}", hash.finalize());
            }
        }
    }
}
