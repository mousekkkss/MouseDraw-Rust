//! Force a retained RGBA display over a previous Multiply. Use the
//! production 4096 px pressure recipe and an off-origin, clipped tile.
use super::*;
use crate::{Depth, Document, Editor, StrokeSpec, history::MASK_PRESSURE};
use crate::tiles::rows::dense::handle;
use mousedraw_ink::{Brush, Contact, InkPoint, PaintMode, Texture, Tool};

const KEY: [u32; 2] = [1, 1];
const AT: usize = 17 * SIDE + 31;
const MARK: [bool; 5] = [false, true, true, false, true];
const PATCH: [u16; 5] = [65535, 65535, 1, 0, 31999];

struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        MASK_PRESSURE.set(None);
        handle::DENY.set(false);
    }
}

fn down(doc: &Document) -> Editor {
    let brush = Brush {
        size: 4096., spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., pressure_size: false, pressure_opacity: false, contact: Contact::Fine,
        paint_mode: PaintMode::Color(Blend::Multiply), angle: 0.43, ratio: 0.82,
        tip: Texture::new(97, 89, (0..97*89).map(|i| (i as u16).wrapping_mul(21701)).collect()),
        texture: Texture::new(67, 59, (0..67*59).map(|i| (i as u16).wrapping_mul(23501)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        ..Brush::studio_default(Tool::Brush)
    };
    let mut ed = Editor::new(doc.clone());
    assert!(ed.begin(StrokeSpec {
        brush, tool: Tool::Brush, color: [1751, 32133, 27997, 65535], seed: 4005,
    }));
    ed.pack_large_on_release();
    assert!(ed.try_push_batch_into(&[point(0)], &mut Vec::new()));
    ed
}

fn point(i: u64) -> InkPoint {
    InkPoint::new(77.5 + i as f32 * 185., 53.125 + (i % 3) as f32 * 61., 0.85, 4167 * i)
}

fn finish(ed: &mut Editor) {
    assert_eq!(ed.try_end_batch_at(&[point(1), point(2), point(3)], point(4), &mut Vec::new()), Some(true));
    assert!(!ed.stroke_refused());
}

fn fixture() -> (Document, Tiles, Tiles, MultiplyMask, Tiles) {
    MASK_PRESSURE.set(Some([true, true]));
    let mut doc = Document::new(243, 211, Depth::Sixteen).unwrap();
    let pixels = (0..PIXELS).map(|i| {
        let v = (i as u16).wrapping_mul(17351);
        [!v, v.rotate_left(3), v, [0, 1, 34341, 65535][i % 4]]
    }).collect();
    doc.active_mut().pixels.set(KEY, Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
    let archive = doc.current_plane().clone();
    assert!(doc.active_mut().pixels.write_multiply(&archive, 128, 128, [417, 12345, 7], &[5731; 32]));

    // The control's raw base gives us actual explicit A16 words at
    // down. Its retained reader owns the exact mask after transfer.
    let mut plain = doc.clone();
    let input = doc.current_plane().tile(KEY).unwrap().read_pixels().into_owned();
    plain.active_mut().pixels.set(KEY, Some(Arc::new(Tile::from_pixels(input).unwrap())));
    let mut reference = down(&plain);
    let first = reference.doc().current_plane().clone();
    let mut raw = Tiles::default();
    let visible = first.tile(KEY).unwrap().read_pixels().into_owned();
    raw.set(KEY, Some(Arc::new(Tile::from_pixels(visible).unwrap())));
    finish(&mut reference);
    let Some(Storage::Dense(page)) = first.tile(KEY).unwrap().storage() else { panic!() };
    let state = page.encoded.read().unwrap();
    let Some(Samples::First(reader, _)) = state.as_ref() else { panic!("missing real mask") };
    (doc, archive, raw, reader.mask.clone(), reference.doc().current_plane().clone())
}

fn patch(image: &mut Tiles, original: &Tiles, mask: &MultiplyMask) -> Option<bool> {
    image.apply_multiply(original, 128 + 31, 128 + 17, mask.rgb(), &PATCH, &MARK,
                         Some(mask), #[cfg(feature = "heap-trace")] None)
}

fn table(tile: &Tile) -> Vec<u16> {
    let Some(Storage::Dense(page)) = tile.storage() else { panic!("expected new A16 writer") };
    let state = page.encoded.read().unwrap();
    let Some(Samples::Multiply(v)) = state.as_ref() else { panic!("expected actual weights") };
    assert!(Multiply::accepts(&v.base));
    v.weights.to_vec()
}

#[test]
fn a_real_terminal_packet_keeps_one_weight_table_and_the_held_rgba_reader() {
    let _reset = Reset;
    let (doc, archive, raw, _, reference) = fixture();
    let mut ed = down(&doc);
    let old = ed.doc().current_plane().clone();
    let reader = old.tile(KEY).unwrap();
    let address = reader.contiguous_pixels().unwrap().as_ptr();
    assert!(reader.same_pixels(raw.tile(KEY).unwrap()));
    drop(archive);
    finish(&mut ed);
    let current = ed.doc().current_plane().tile(KEY).unwrap();
    assert_eq!(table(current), table(reference.tile(KEY).unwrap()));
    assert!(current.same_pixels(reference.tile(KEY).unwrap()));
    assert!(ed.undo() && ed.redo());
    assert!(reader.same_pixels(raw.tile(KEY).unwrap()));
    assert_eq!(reader.contiguous_pixels().unwrap().as_ptr(), address);
}

#[test]
fn held_repack_requires_a_sealed_base_and_a_complete_exact_projection() {
    let _reset = Reset;
    let (doc, archive, mut raw, mask, _) = fixture();
    let original = doc.current_plane();
    let reader = raw.clone();
    let input = original.tile(KEY).unwrap();
    assert_eq!(patch(&mut raw, original, &mask), None);
    assert!(raw.same(&reader));
    drop(archive);
    assert!(input.settle_previous_multiply());
    for (at, channel) in [(PIXELS - 4, 2), (SIDE + 5, 3)] {
        let mut pixels = reader.tile(KEY).unwrap().read_pixels().into_owned();
        if at == PIXELS - 4 { assert_eq!(pixels[at][3], 0); }
        pixels[at][channel] ^= 1;
        let mut changed = Tiles::default();
        changed.set(KEY, Some(Arc::new(Tile::from_pixels(pixels.clone()).unwrap())));
        let held = changed.clone();
        assert_eq!(patch(&mut changed, original, &mask), None);
        assert!(changed.same(&held) && changed.tile(KEY).unwrap().matches_pixels(&pixels));
    }
    let mut expected = vec![0; PIXELS];
    for (y, row) in expected.chunks_exact_mut(SIDE).enumerate() {
        mask.project(mask.origin(KEY).unwrap(), y * SIDE, row);
    }
    assert_eq!(raw.apply_multiply(original, 159, 145, mask.rgb(), &expected[AT..AT + 5], &MARK,
                                  Some(&mask), #[cfg(feature = "heap-trace")] None), None);
    handle::DENY.set(true);
    assert_eq!(patch(&mut raw, original, &mask), None);
    assert!(!handle::DENY.get() && raw.same(&reader));
    assert_eq!(patch(&mut raw, original, &mask), Some(true));
    for i in 0..MARK.len() {
        if MARK[i] { expected[AT + i] = PATCH[i]; }
    }
    assert_eq!(table(raw.tile(KEY).unwrap()), expected);
    assert!(reader.tile(KEY).unwrap().raw_backing_bytes().is_some());
    assert!(raw.tile(KEY).unwrap().raw_backing_bytes().is_none());
}

#[test]
fn a_weak_identity_or_sole_owner_never_reconstructs_an_rgba_prefix() {
    let _reset = Reset;
    let (doc, archive, mut raw, mask, _) = fixture();
    drop(archive);
    let original = doc.current_plane();
    assert!(original.tile(KEY).unwrap().settle_previous_multiply());
    assert_eq!(patch(&mut raw, original, &mask), None);
    let token = raw.token();
    let page = Arc::downgrade(raw.tile(KEY).unwrap());
    assert_eq!(patch(&mut raw, original, &mask), None);
    assert!(token.matches(&raw));
    assert!(raw.tile(KEY).unwrap().matches_storage(&page));
}

#[test]
fn archive_retired_after_terminal_scan_is_detected_at_the_first_held_change() {
    let _reset = Reset;
    for has_mask in [false, true] {
        let (doc, archive, mut raw, mask, _) = fixture();
        let reader = raw.clone();
        let old = reader.tile(KEY).unwrap().read_pixels().into_owned();
        let input = doc.current_plane();
        let before = input.tile(KEY).unwrap();
        let unchanged = before.read_pixels().into_owned();
        let keys = std::collections::BTreeSet::from([KEY]);
        assert_eq!(raw.settle_multiply_prefix(input, &keys), 0);
        assert!(!Multiply::accepts(before));
        drop(archive);
        if has_mask {
            assert_eq!(patch(&mut raw, input, &mask), Some(true));
            assert_eq!(table(raw.tile(KEY).unwrap())[AT + 1], PATCH[1]);
        } else {
            assert!(!raw.write_multiply(input, 159, 145, mask.rgb(), &PATCH));
            assert!(raw.same(&reader));
        }
        assert!(Multiply::accepts(before));
        assert!(before.matches_pixels(&unchanged));
        assert!(reader.tile(KEY).unwrap().matches_pixels(&old));
    }
}
