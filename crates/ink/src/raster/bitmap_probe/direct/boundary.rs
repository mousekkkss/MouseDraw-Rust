//! Exercise dispatch and source addressing without changing the input
//! stream of the stroke or the paired component timings.
use super::*;

// W=157 gives four full density blocks and a 29-pixel tail.
const PER_ROW: usize = 4 * SIDE + 28;

fn compare_prefixes(b: &Brush, sequence: &[(Dab, usize)], transparent_origin: bool) {
    let fine = b.contact == Contact::Fine;
    let tip = b.tip.as_ref().unwrap();
    let mut scalar = Raster::default();
    scalar.scalar = true;
    let mut single = Raster::default();
    let mut current = Raster::default();
    let mut reference = Sheet::new(fine, W);
    let mut previous = reference.clone();
    let mut output = reference.clone();
    for (step, &(dab, grouped_rows)) in sequence.iter().enumerate() {
        let label = format!("{}x{} rgb={} fine={fine} size={} step={step} radius={} mirror={:?}",
            tip.width(), tip.height(), tip.rgb().is_some(), b.size, dab.radius, dab.mirror);
        let projection = || Projection {
            mark: Mark::fixed(dab, 4004), prior: None, arm: Arm::Original,
            index: 0, overlaps: 0, all: &[], crop: None,
        };
        QUAD_TAPS.set(0);
        scalar.draw(&mut reference, Tool::Brush, b, projection());
        SINGLE_TAPS.set(true);
        single.draw(&mut previous, Tool::Brush, b, projection());
        SINGLE_TAPS.set(false);
        assert_eq!(QUAD_TAPS.get(), 0, "reference entered group: {label}");
        current.draw(&mut output, Tool::Brush, b, projection());
        assert_eq!(QUAD_TAPS.get(), grouped_rows * PER_ROW, "{label}");
        assert_eq!(output.packets.get(), 0, "{label}");
        for (i, &rgba) in reference.now.iter().enumerate() {
            assert_eq!(previous.now[i], rgba, "single, {label}, pixel={i}");
            assert_eq!(output.now[i], rgba, "current, {label}, pixel={i}");
        }
        assert!(output.now != output.base, "empty fixture: {label}");
        if transparent_origin && step == 0 {
            assert_eq!(output.base[0][3], 0);
            assert_ne!(output.base[0][..3], [0; 3]);
            assert_eq!(output.now[0], output.base[0], "hidden RGB: {label}");
        }
    }
}

#[test]
fn stride_crossing_reenters_quads_on_a_mirrored_contact() {
    for fine in [false, true] {
        for rgb in [false, true] {
            for size in [2048, 4096] {
                let (brush, mut d) = centered(rgb, fine, size);
                // At zero angle the native horizontal texel stride is
                // exactly the tip width divided by the dab diameter.
                d.angle = 0.;
                let threshold = 97. / (2. * 0.14);
                d.radius = threshold + 0.125;
                let slower = Dab { radius: threshold - 0.125, x: d.x + 0.25, ..d };
                let reverse = Dab { mirror: [true, true], y: d.y + 0.125, ..d };
                compare_prefixes(&brush, &[(d, H), (slower, 0), (reverse, H)], false);
            }
        }
    }
}

#[test]
fn single_axis_and_last_bilinear_neighbour_keep_exact_edge_words() {
    for fine in [false, true] {
        for rgb in [false, true] {
            for (w, h) in [(1, 1), (1, 7), (7, 1), (2, 2)] {
                let (mut brush, mut d) = centered(rgb, fine, 2048);
                let pixels: Vec<Color> = (0..w*h).map(|i| {
                    let v = (i as u16).wrapping_mul(21089);
                    let alpha = if w == 2 { [0, 1, 32768, 65535][i as usize] }
                        else { 32769 + v / 4 };
                    [!v, v.rotate_left(7), v ^ 0x7315, alpha]
                }).collect();
                brush.tip = if rgb { Texture::colored(w, h, pixels) }
                    else { Texture::new(w, h, pixels.iter().map(|p| p[3]).collect()) };
                d.angle = 0.;
                d.ratio = 1.;
                if w == 1 || h == 1 {
                    // No second texel on one axis. The entire impression
                    // must use clamped interpolation, even in the centre.
                    let flip = Dab { angle: 0.413, mirror: [true, false], ..d };
                    compare_prefixes(&brush, &[(d, 0), (flip, 0)], false);
                    continue;
                }
                // A 1024 px radius places texel centres at +/-512.
                // The first source centre admits a neighbour. The last
                // source centre is clamped, even if only one row reaches it.
                d.x = 512.5;
                d.y = 512.5;
                let bottom = Dab { y: H as f32 - 0.5 - 512., ..d };
                let right = Dab { x: W as f32 - 0.5 - 512., ..d };
                let flip = Dab { mirror: [true, true], x: 78.375, y: 8.625, ..d };
                compare_prefixes(&brush, &[(d, H), (bottom, H - 1), (right, 0), (flip, H)], true);
            }
        }
    }
}
