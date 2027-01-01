use super::*;
use mousedraw_canvas::{Blend, Depth};
use std::{hint::black_box, time::Instant};

fn reference(doc: &Document, lut: Option<&Lut>) -> ColorImage {
    let factor = (288. / doc.width as f64).min(196. / doc.height as f64).min(1.);
    let w = (doc.width as f64 * factor).round().max(1.) as usize;
    let h = (doc.height as f64 * factor).round().max(1.) as usize;
    let mut out = ColorImage::new([w,h], C::TRANSPARENT);
    let columns = centers(doc.width,w);
    let plan = sections(&columns);
    let mut row = [[0u16;4]; SIDE];
    for (y,sy) in centers(doc.height,h).into_iter().enumerate() {
        for section in &plan {
            sample_span(doc, section.origin, sy, true, &mut row[..section.count]);
            for x in section.texels.clone() {
                let offset = (columns[x]-section.origin) as usize;
                let [r,g,b,a] = rgba8(crate::display::in_proof(row[offset],lut));
                out.pixels[y*w+x] = C::from_rgba_unmultiplied(r,g,b,a);
            }
        }
    }
    out
}

fn table() -> Lut {
    (0..33u16.pow(2) * 33).map(|n| {
        let a = n.wrapping_mul(173);
        [a, !a, a.rotate_left(4), 65535]
    }).collect::<Vec<_>>().into()
}

fn fixture(edge: u32, layers: u32, full: u32) -> Document {
    let mut doc = crate::paint::layered_fixture(edge, layers, Depth::Sixteen, false, full);
    for (i, l) in doc.layers.iter_mut().enumerate() {
        if i % 4 == 2 { l.clip = true; }
        if i % 3 == 2 { l.opacity = 27191; l.blend = Blend::Multiply; }
    }
    doc.paper = Some([17, 58001, 1193, 31177]);
    doc
}

#[test]
fn miniature_preserves_masked_and_clipped_proof_colours() {
    let doc = fixture(512, 10, 1);
    for lut in [None, Some(table())] {
        let old = reference(&doc,lut.as_ref());
        let image = preview(&doc,lut.as_ref(),&Work::standalone()).unwrap();
        assert!(old.size == image.size && old.pixels == image.pixels);
    }
}

#[test]
fn group_and_cancellation_keep_the_existing_row_path() {
    let mut doc = fixture(512, 10, 1);
    doc.layers[0].group = true;
    doc.layers[0].pixels = Default::default();
    doc.layers[0].visible = true;
    doc.layers[1].parent = Some(doc.layers[0].id);
    let old = reference(&doc, None);
    let next = preview(&doc, None, &Work::standalone()).unwrap();
    assert!(old.size == next.size && old.pixels == next.pixels);
    let cancelled = Work::from_stop(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)));
    assert!(preview(&doc, None, &cancelled).is_err());
}

#[test]
#[ignore = "release comparison of full navigator refresh at the same resolution"]
fn navigator_footprint() {
    for (edge, layers, full) in [
        (2048,24,0), (4096,48,0), (4096,48,1), (8192,128,0), (16384,256,0)
    ] {
        let doc = fixture(edge, layers, full);
        let work = Work::standalone();
        let mut t = [[0u128;7]; 2];
        for rep in 0..8 {
            let mut images = [None, None];
            for i in [rep % 2, (rep + 1) % 2] {
                let at = Instant::now();
                let img = if i == 0 { reference(black_box(&doc), None) }
                    else { preview(black_box(&doc),None,&work).unwrap() };
                let us = at.elapsed().as_micros();
                if rep > 0 { t[i][rep-1] = us; }
                images[i] = Some(img);
            }
            let [Some(a), Some(b)] = images else { unreachable!() };
            assert!(a.size == b.size && a.pixels == b.pixels);
        }
        for samples in &mut t { samples.sort_unstable(); }
        println!("nav_pair {edge} {layers} {full} {} {} {} {}",t[0][3],t[1][3],t[0][6],t[1][6]);
    }
}
