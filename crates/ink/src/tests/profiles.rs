use super::*;

fn profile() -> Curve {
    Curve(vec![[0., 0.25], [1., 0.75]])
}

fn settings() -> Controls {
    Controls { head_profile: profile(), ..Default::default() }
}

#[test]
fn compact_contact_shape_is_shared_by_preview_and_raster_without_a_recipe_per_dab() {
    assert_eq!(std::mem::size_of::<DabShape>(), 1);
    assert!(std::mem::size_of::<Dab>() <= 96);
    for (shape, expected) in [
        (TipShape::Round, DabShape::Round), (TipShape::Rectangle, DabShape::Rectangle),
        (TipShape::Diamond, DabShape::Diamond), (TipShape::Pixel, DabShape::Pixel),
        (Program::Bundle(Bristles::default()).shape(), DabShape::Procedural),
        (TipShape::Procedural { kind: Program::Ring, flip_x: true, flip_y: true }, DabShape::Procedural),
    ] {
        let b = Brush { shape, size: 10., ..Default::default() };
        let mut grid = Grid::blank(3);
        let p = point(20.5, 10.5);
        let mut dabs = vec![];
        PreviewSampler::new(b.clone(), Tool::Brush, INK, 17, grid.size()).push_into(p, &mut dabs);
        let live = Stroke::new(b, Tool::Brush, INK, 17).push(p, &mut grid);
        assert_eq!(dabs, live);
        assert_eq!(dabs[0].shape, expected);
    }
}

#[test]
fn generated_profile_changes_pixel_density_without_rotating_or_moving_the_grid() {
    for high in [false, true] {
        for mapped in [false, true] {
            let mut b = Brush {
                shape: TipShape::Pixel, size: 5.22, ratio: 0.75, angle: 1.2,
                pressure_size: false, contact: Contact::Legacy, ..Default::default()
            };
            if mapped { b.controls.head_profile = Curve(vec![[0., 0.], [1., 0.5]]); }
            let mut grid = Grid::blank(3);
            run(&mut grid, Tool::Brush, b.for_precision(high), &[point(32.18, 20.37)]);
            for y in 0..H {
                for x in 0..W {
                    let inside = (30..35).contains(&x) && (18..22).contains(&y);
                    let a = if !inside { 0 } else if mapped { 128 * 257 } else { 65535 };
                    assert_eq!(grid.at(x,y)[3], a, "{x} {y} {high} {mapped}");
                }
            }
        }
    }
}

#[test]
fn local_source_id_uses_only_original_little_endian_planes_including_hidden_rgb() {
    use sha2::{Digest, Sha256};
    let source = Texture::colored(2, 1, vec![
        [0x1234, 0xabcd, 0x9876, 0], [1, 2, 3, 0x4532]
    ]).unwrap();
    let mut canonical = b"MD-texture-v1".to_vec();
    canonical.extend_from_slice(&[
        2,0,0,0, 1,0,0,0, 1, 0,0, 0x32,0x45,
        0x34,0x12, 0xcd,0xab, 0x76,0x98, 1,0, 2,0, 3,0,
    ]);
    let id: [u8; 32] = Sha256::digest(&canonical).into();
    let mut b = Brush { tip: Some(source.clone()), controls: settings(), ..Default::default() };
    b.prepare_procedural();
    let prepared = b.tip.as_ref().unwrap();
    prepared.prepare();
    assert_ne!(source.coverage(), prepared.mip(0).2);
    assert!(!prepared.is_generated());
    assert_eq!(prepared.source_id(), id);
    assert_eq!(source.source_id(), id);
    let changed = Texture::colored(2, 1, vec![
        [0x1235, 0xabcd, 0x9876, 0], [1, 2, 3, 0x4532]
    ]).unwrap();
    assert_ne!(changed.source_id(), id);
    let mut pen = Brush { shape: Program::Chalk.shape(), ..Default::default() };
    pen.prepare_procedural();
    assert!(pen.tip.unwrap().is_generated());

    let data: Vec<u16> = (0..4093).map(|v| v * 7).collect();
    let mut bytes = b"MD-texture-v1".to_vec();
    bytes.extend_from_slice(&[0xfd,0x0f,0,0, 1,0,0,0, 0]);
    bytes.extend(data.iter().flat_map(|v| v.to_le_bytes()));
    let expected: [u8; 32] = Sha256::digest(&bytes).into();
    assert_eq!(Texture::new(4093, 1, data.clone()).unwrap().source_id(), expected);
    assert_ne!(Texture::new(1, 4093, data).unwrap().source_id(), expected);
}

fn byte_reference(v: u16) -> u16 {
    // Independent oracle for y = 1/4 + x/2. The numerator is always
    // odd, so the two nearest integers cannot be tied.
    if v == 0 { 0 } else { ((255 + 2 * (v / 257) + 2) / 4) * 257 }
}

#[test]
fn named_profile_is_optional_and_distinct_from_all_motion_controls() {
    let empty = Controls::default();
    assert_eq!(serde_json::from_str::<Controls>("{}").unwrap(), empty);
    let v = serde_json::to_value(&empty).unwrap();
    assert_eq!(v.as_object().unwrap().len(), 11);
    assert!(v.get("head_profile").is_none());
    let mut b = Brush { controls: settings(), ..Default::default() };
    assert!(b.has_head_profile() && b.painter_effects());
    assert!(!b.supports_ink6() && !b.continuous(Tool::Brush));
    assert!(b.procedural_bytes() > 0);
    let style = b.style_only();
    b.prepare_procedural();
    let encoded = serde_json::to_value(&b).unwrap();
    assert!(encoded["tip"].is_null());
    assert_eq!(encoded["controls"]["head_profile"][1][1], 0.75);
    assert_eq!(serde_json::from_value::<Brush>(encoded).unwrap(), style);
    b.controls.head_profile = Curve(vec![[0., 0.], [1., 1.]]);
    let plain = b.normalized();
    assert!(plain.tip.is_none() && plain.supports_ink6());
    assert_eq!(plain.controls, empty);
    assert_eq!(plain.procedural_bytes(), 0);
}

#[test]
fn translucent_rgba16_is_profiled_once_before_color_weighted_reduction() {
    let pixels = vec![
        [12345, 34567, 45678, 0], [65535, 0, 0, 1],
        [0, 65535, 0, 12345], [0, 0, 65535, 65535],
    ];
    let original = Brush {
        controls: settings(), tip: Texture::colored(2, 2, pixels), ..Default::default()
    };
    let mut b = original.clone();
    assert!(!b.attach_prepared());
    let raw = [0, 1, 12345, 65535];
    let output = [0, 16384, 22556, 49151];
    for _ in 0..2 {
        b.prepare_procedural();
        let tex = b.tip.as_ref().unwrap();
        tex.prepare();
        assert_eq!(tex.coverage(), raw);
        assert_eq!(tex.mip(0).2, output);
        assert_eq!(tex.mip(1).2, [22023]);
        let total = 88091_u64;
        let expected = [16384_u64, 22556, 49151]
            .map(|v| ((65535 * v + total / 2) / total) as u16);
        assert_eq!(tex.mip(1).3.unwrap(), [expected]);
        let saved = serde_json::to_vec(&b).unwrap();
        assert_eq!(saved, serde_json::to_vec(&original).unwrap());
        b = serde_json::from_slice(&saved).unwrap();
        assert_eq!(b, original);
    }
    let mut preview = original.style_only().with_resources_from(&original);
    assert!(preview.attach_prepared());
    assert_eq!(preview.tip.as_ref().unwrap().mip(0).2, output);
    preview.controls.head_profile = Curve(vec![[0., 0.], [1., 0.5]]);
    assert!(!preview.attach_prepared());
    assert_eq!(preview.tip.as_ref().unwrap().mip(0).2, output);
    preview.prepare_procedural();
    let changed = preview.tip.as_ref().unwrap();
    changed.prepare();
    assert_eq!(changed.mip(0).2[3], 32768);
    preview.controls.head_profile = Curve::default();
    assert_eq!(preview.normalized().tip.unwrap().mip(0).2, raw);
}

#[test]
fn generated_alpha_uses_byte_lookup_before_interpolation_and_preserves_holes() {
    for shape in [TipShape::Round, TipShape::Rectangle, TipShape::Pixel,
        Program::Chalk.shape(), Program::Charcoal.shape(), Program::InkWash.shape()] {
        let mut b = Brush {
            shape, controls: settings(), size: 17., hardness: 0.61, pressure_size: false,
            contact: Contact::Legacy, sampling: Sampling::Native, ..Default::default()
        };
        let mut other = b.clone();
        other.controls.head_profile = Curve(vec![[0., 1.], [1., 1.]]);
        other.prepare_procedural();
        let mut contrast = b.clone();
        contrast.prepare_procedural();
        let prepared = contrast.tip.as_ref().unwrap();
        let opaque = other.tip.as_ref().unwrap().coverage();
        assert!(opaque.iter().all(|&v| v == 0 || v == 65535));
        assert_ne!(prepared.coverage(), opaque);
        assert!(prepared.coverage().iter().zip(opaque)
            .all(|(&p, &q)| (p == 0) == (q == 0) && p % 257 == 0));
        let mut raw = b.clone();
        raw.controls = Controls::default();
        raw.prepare_procedural();
        if let Some(t) = raw.tip.as_ref() {
            assert!(t.coverage().iter().copied().map(byte_reference)
                .eq(prepared.coverage().iter().copied()));
        }
        for high in [false, true] {
            let trace = [point(16.5, 12.5), point(38.5, 25.5), point(68.5, 19.5)];
            let mut a = Grid::blank(7);
            let mut c = Grid::blank(21);
            run(&mut a, Tool::Brush, b.clone().for_precision(high), &trace);
            run(&mut c, Tool::Brush, contrast.clone().for_precision(high), &trace);
            assert!(a.writes > 0);
            assert_eq!(a.pixels, c.pixels);
        }
        b.prepare_procedural();
        assert_eq!(b.tip.unwrap().coverage(), prepared.coverage());
    }
}

#[test]
fn sequence_and_both_heads_share_the_curve_but_leave_the_paper_unchanged() {
    let source = [0, 257, 127 * 257, 128 * 257, 65535];
    let mapped = [0, 64 * 257, 127 * 257, 128 * 257, 191 * 257];
    let image = |a: [u16; 5]| Texture::new(5, 1, a.to_vec()).unwrap();
    let brush = |alpha, controls| {
        let mut rev = alpha;
        let tex = image(alpha);
        rev.reverse();
        Brush {
            size: 14., pressure_size: false, contact: Contact::Legacy, sampling: Sampling::Native,
            controls, tip: Some(tex.clone()), texture: Some(image(source)),
            sequence: Some(TipSequence { tips: vec![tex.clone(), image(rev)], ..Default::default() }),
            dual: Some(DualTip {
                tip: Some(tex), independent: Some(DualStroke {
                    scatter: 0., press: false, ..Default::default()
                }), ..Default::default()
            }),
            ..Default::default()
        }
    };
    let mut b = brush(source, settings());
    let reference = brush(mapped, Controls::default());
    b.prepare_procedural();
    let mut rev = mapped;
    rev.reverse();
    for (tex, expected) in [(b.tip_at(0).unwrap(), mapped), (b.tip_at(1).unwrap(), rev),
        (b.dual.as_ref().unwrap().tip.as_ref().unwrap(), mapped),
        (b.texture.as_ref().unwrap(), source)] {
        tex.prepare();
        assert_eq!(tex.mip(0).2, expected);
    }
    for high in [false, true] {
        let trace = [point(12.5, 20.5), point(52.5, 20.5), point(28.5, 20.5)];
        let mut a = Grid::blank(7);
        let mut c = Grid::blank(23);
        run(&mut a, Tool::Brush, b.clone().for_precision(high), &trace);
        run(&mut c, Tool::Brush, reference.clone().for_precision(high), &trace);
        assert!(a.writes > 0);
        assert_eq!(a.pixels, c.pixels);
    }
}
