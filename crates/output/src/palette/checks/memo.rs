use super::*;

#[test]
fn exact_slots_preserve_distance_ties_collisions_hidden_rgb_and_cross_row_hits() {
    let ctx = Context::standalone();
    let left = [17, 30, 40, 13];
    let right = [19, 30, 40, 13];
    let tie = [18, 30, 40, 13];
    let samples = [left, right].map(|pixel| Sample { pixel, count: 1 }).to_vec();
    let mut mapper = Mapper::new(samples, true, true, 65536, true, &ctx).unwrap();
    assert_eq!(mapper.colors, [[0; 4], left, right]);
    let mut input = vec![tie];
    // Find different full RGBA words with the same initial slot. Distance
    // to either endpoint depends only on red; both sides must stay cached.
    input.extend((0..65536u32).map(|i| {
        [if i & 1 == 0 { 17 } else { 19 }, i as u8, (i >> 8) as u8, 222]
    }).filter(|&p| exact_slot(p) == exact_slot(tie)).take(16));
    assert_eq!(input.len(), 17);
    input.extend([left, right, [21, 22, 23, 0], [255, 9, 254, 0]]);
    let mut output = Vec::new();
    for _ in 0..3 {
        output.clear();
        mapper.line(&input, &mut output, &ctx).unwrap();
        assert_eq!(output.len(), input.len());
        for (p, &index) in input.iter().zip(&output) {
            assert_eq!(index, if p[3] == 0 { 0 } else if p[0] <= 18 { 1 } else { 2 });
        }
        input.reverse();
    }
    let Lookup::Exact(slots) = &mapper.lookup else { panic!("unexpected sampled lookup") };
    assert!(std::mem::size_of_val(slots.as_slice()) <= 8 << 10);
    assert_eq!(slots.iter().filter(|s| s.0[3] != 0).count(), 19);
}

#[test]
fn gif_uses_the_same_palette_and_raw_indices_on_both_sides_of_the_alpha_cutoff() {
    let ctx = Context::standalone();
    for colors in [8usize, 255, 256, 257] {
        let mut doc = Document::new(271, 6, Depth::Sixteen).unwrap();
        doc.paper = None;
        let mut src = Vec::new();
        for y in 0..6 {
            for x in 0..271 {
                let i = (271 * y + x) as usize;
                let slot = (i / 3) % colors;
                let alpha = [127, 128, 255][i % 3];
                let mut p = [slot as u8, (slot >> 8) as u8, !(slot as u8), alpha];
                doc.active_mut().pixels.row_mut(x, y, 271)[0] = rgba16(p);
                p[3] = if alpha < 128 { 0 } else { 255 };
                src.push(p);
            }
        }
        let s = Settings { format: Format::Gif, dither: true, ..Default::default() };
        let data = output(&doc, &s, CAP).unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::Indexed);
        let mut decoder = options.read_info(Cursor::new(data)).unwrap();
        let (palette, expected) = quantize(&src, 271, true, &ctx).unwrap();
        let rgb: Vec<_> = palette.iter().flat_map(|v| v[..3].iter().copied()).collect();
        assert_eq!(&decoder.global_palette().unwrap()[..rgb.len()], rgb.as_slice());
        let frame = decoder.read_next_frame().unwrap().unwrap();
        assert_eq!(frame.transparent, Some(0));
        assert_eq!(frame.buffer.as_ref(), expected.as_slice());
        for (&p, &index) in src.iter().zip(frame.buffer.iter()) {
            assert_eq!(p[3] == 0, index == 0);
            if colors < 256 && p[3] != 0 { assert_eq!(p, palette[index as usize]); }
        }
    }
}
