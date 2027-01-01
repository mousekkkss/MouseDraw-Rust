//! The archive can drop its last independent RGBA owner between the
//! first displayed packet and the terminal packet of the *same* stroke.
use super::*;
use std::collections::BTreeSet;

const KEY: [u32; 2] = [0, 0];

fn previous() -> (Document, Tiles) {
    let mut doc = Document::new(SIDE as u32, SIDE as u32, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.set(KEY, base().current_plane().tile(KEY).cloned());
    let input = doc.current_plane().clone();
    for y in 0..SIDE {
        let weights: [u16; SIDE] = std::array::from_fn(|x| {
            // Preserve some hidden RGB, including the very first pixel.
            if x % 7 == 0 { 0 } else { ((y * SIDE + x) as u16).wrapping_mul(59677) }
        });
        assert!(doc.active_mut().pixels.write_multiply(
            &input, 0, y as u32, [213, 64567, 5711], &weights,
        ));
    }
    (doc, input)
}

#[test]
fn settle_only_dirty_rgba_prefixes_with_retired_inputs_and_idle_readers() {
    let (doc, archive) = previous();
    let prior = doc.current_plane();
    let old = prior.tile(KEY).unwrap();
    let expected = old.read_pixels().into_owned();
    let before = old.buffer_bytes();
    let raw = archive.tile(KEY).unwrap();
    let address = raw.contiguous_pixels().unwrap().as_ptr();
    let weak = Arc::downgrade(raw);
    let mut prefix = prior.clone();
    prefix.transient_row(5, 4, SIDE as u32, CLEAR, true).unwrap()[0] = [1001, 2, 885, 0];
    let displayed = prefix.tile(KEY).unwrap().read_pixels().into_owned();
    let dirty = BTreeSet::from([KEY, [7, 8]]);
    assert_eq!(prefix.settle_multiply_prefix(prior, &dirty), 0);
    drop(archive);
    assert_eq!(prefix.settle_multiply_prefix(prior, &BTreeSet::new()), 0);
    assert_eq!(prior.settle_multiply_prefix(prior, &dirty), 0);
    let Some(Storage::Dense(page)) = old.storage() else { panic!("expected weights") };
    let reading = page.encoded.read().unwrap();
    assert_eq!(prefix.settle_multiply_prefix(prior, &dirty), 0);
    drop(reading);
    assert!(weak.upgrade().is_some());
    assert_eq!(prefix.settle_multiply_prefix(prior, &dirty), 1);
    assert_eq!(prefix.settle_multiply_prefix(prior, &dirty), 0);
    assert!(weak.upgrade().is_none());
    assert_eq!(old.contiguous_pixels().unwrap().as_ptr(), address);
    assert!(before >= old.buffer_bytes() + PIXELS * size_of::<u16>());
    assert!(old.matches_pixels(&expected));
    assert!(prefix.tile(KEY).unwrap().matches_pixels(&displayed));
}

fn down(doc: &Document) -> Editor {
    let brush = Brush {
        size: 4096., spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., pressure_size: false, pressure_opacity: false, contact: Contact::Fine,
        paint_mode: PaintMode::Color(Blend::Multiply), angle: 0.43, ratio: 0.82,
        tip: Texture::new(17, 19, (0..17*19).map(|i| 30001 + (i * 103) as u16).collect()),
        texture: Texture::new(11, 9, (0..99).map(|i| (i as u16).wrapping_mul(23501)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        ..Brush::studio_default(Tool::Brush)
    };
    let mut ed = Editor::new(doc.clone());
    assert!(ed.begin(StrokeSpec {
        brush, tool: Tool::Brush, color: [1751, 32133, 27997, 65535], seed: 4005,
    }));
    ed.pack_large_on_release();
    assert!(ed.try_push_batch_into(&[point(0)], &mut Vec::new()));
    assert!(!ed.stroke_refused());
    ed
}

#[test]
fn terminal_packet_revisits_previous_multiply_after_held_down_fell_back_to_rgba() {
    let _guard = Guard;
    MASK_PRESSURE.set(Some([true, true]));
    for release in [false, true] {
        let (doc, input) = previous();
        let prev = doc.current_plane().tile(KEY).unwrap();
        let before = prev.read_pixels().into_owned();
        let weak = Arc::downgrade(input.tile(KEY).unwrap());
        let mut archive = Some(input);

        // An independently materialized copy is eligible for the compact
        // first impression. Both branches must return the very same words.
        let mut plain = doc.clone();
        plain.active_mut().pixels.set(KEY, Some(Arc::new(Tile::from_pixels(before.clone()).unwrap())));
        let mut control = down(&plain);
        let first = control.doc().current_plane().clone();
        assert!(first.tile(KEY).unwrap().multiply_tint().is_some());
        assert!(finish(&mut control) && !control.stroke_refused());
        let result = control.doc().current_plane();

        let mut ed = down(&doc);
        let held = ed.doc().current_plane().clone();
        assert!(matches!(held.tile(KEY).unwrap().storage(), Some(Storage::Raw(_))));
        assert!(prev.multiply_tint().is_some());
        equality(&held, &first);
        if release { drop(archive.take()); }
        assert!(weak.upgrade().is_some());
        assert!(finish(&mut ed) && !ed.stroke_refused());
        let reclaimed = weak.upgrade().is_none();
        equality(ed.doc().current_plane(), result);
        equality(&held, &first);
        assert!(ed.undo());
        equality(ed.doc().current_plane(), plain.current_plane());
        assert!(ed.redo());
        equality(ed.doc().current_plane(), result);
        assert!(prev.matches_pixels(&before));
        assert_eq!(reclaimed, release);
        if let Some(archive) = archive {
            assert!(archive.tile(KEY).unwrap().same_pixels(base().current_plane().tile(KEY).unwrap()));
        }
    }
}
