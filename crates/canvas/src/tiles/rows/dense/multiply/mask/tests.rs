use super::*;
use crate::{Depth, Document, Editor, StrokeSpec, history::MASK_PRESSURE};
use crate::tiles::rows::dense::handle;
use mousedraw_ink::{Brush, Contact, InkPoint, PaintMode, StrokeMemory, Texture, Tool};
use std::cell::Cell;

thread_local! {
    static VERIFIED: Cell<Option<fn(&Tile)>> = const { Cell::new(None) };
    static FAIL: Cell<Option<StrokeMemory>> = const { Cell::new(None) };
    static MOVES: Cell<usize> = const { Cell::new(0) };
}

pub(super) fn after_verification(page: &Tile) {
    if let Some(action) = VERIFIED.take() { action(page); }
}

pub(super) fn after_transfer() {
    MOVES.set(MOVES.get() + 1);
    if let Some(memory) = FAIL.take() { memory.refuse(); }
}

struct Guard;
impl Drop for Guard {
    fn drop(&mut self) {
        MASK_PRESSURE.set(None);
        VERIFIED.set(None);
        FAIL.set(None);
        MOVES.set(0);
        handle::DENY.set(false);
    }
}

fn base() -> Document {
    let mut doc = Document::new(243, 211, Depth::Sixteen).unwrap();
    for y in 0..211 {
        for x in [0, 128] {
            for (i, p) in doc.active_mut().pixels.row_mut(x, y, 243).iter_mut().enumerate() {
                let v = ((x + i as u32) + y * 243) as u16;
                *p = [!v, v.wrapping_mul(941), v.rotate_left(9), [0, 1, 51727, 65535][i % 4]];
            }
        }
    }
    doc
}

fn point(i: u64) -> InkPoint {
    InkPoint::new(77.5 + i as f32 * 185., 53.125 + (i % 3) as f32 * 61., 0.85, 4167 * i)
}

fn start(doc: &Document, probes: [bool; 2]) -> Editor {
    MASK_PRESSURE.set(Some(probes));
    MOVES.set(0);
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
    assert!(ed.begin(StrokeSpec { brush, tool: Tool::Brush, color: [1751, 32133, 27997, 65535], seed: 4005 }));
    ed.pack_large_on_release();
    assert!(ed.try_push_batch_into(&[point(0)], &mut Vec::new()));
    assert!(ed.doc().current_plane().iter().all(|(_, t)| t.multiply_tint().is_some()));
    ed
}

fn finish(ed: &mut Editor) -> bool {
    ed.try_end_batch_at(&[point(1), point(2), point(3)], point(4), &mut Vec::new()).unwrap()
}

fn reference(doc: &Document) -> (Tiles, Tiles) {
    let mut ed = start(doc, [false, false]);
    let prefix = ed.doc().current_plane().clone();
    assert!(finish(&mut ed) && !ed.stroke_refused());
    assert_eq!(MOVES.get(), 0);
    (prefix, ed.doc().current_plane().clone())
}

fn equality(a: &Tiles, b: &Tiles) {
    assert_eq!(a.len(), b.len());
    for (key, tile) in a.iter() { assert!(tile.same_pixels(b.tile(key).unwrap())); }
}

fn raw_weights(tile: &Tile) -> *const u16 {
    let Some(Storage::Dense(p)) = tile.storage() else { panic!("expected dense") };
    let guard = p.encoded.read().unwrap();
    let Some(Samples::Multiply(v)) = &*guard else { panic!("expected explicit weights") };
    v.weights.as_ptr()
}

fn check_reader(old: &Tile, original: &Tile) {
    let mut expected = vec![CLEAR; PIXELS];
    original.copy_pixels(&mut expected);
    assert!(old.expired_opening());
    assert!(Tile::any_opening());
    assert_eq!(old.multiply_tint(), original.multiply_tint());
    assert!(!Multiply::accepts(old) && !Multiply::accepts_restore(old));
    assert!(old.buffer_bytes() < original.buffer_bytes());
    assert!(old.restore_payload_bytes() >= BYTES);
    assert!(old.matches_pixels(&expected));
    assert_eq!(old.is_opaque(), original.is_opaque());
    let Some(Storage::Dense(page)) = old.storage() else { panic!("missing page") };
    let mut pixels = [CLEAR; SIDE * 2 + 19];
    let mut alpha = [0; SIDE * 2 + 19];
    for at in [0, 31, SIDE - 1, 32 * SIDE - 4, PIXELS - pixels.len()] {
        page.copy(at, &mut pixels);
        page.copy_alpha(at, &mut alpha);
        assert_eq!(pixels, expected[at..at + pixels.len()]);
        assert_eq!(alpha, pixels.map(|p| p[3]));
    }
    let xs = [127, 2, 31, 32, 67, 95, 127, 0];
    let ys = [36, 127, 8, 31, 32, 0];
    let mut grid = [[111; 4]; 60];
    old.copy_grid(&xs, &ys, 10, &mut grid);
    for (r, &y) in ys.iter().enumerate() {
        let mut row = [CLEAR; SIDE];
        let fetch = old.sample_row(y as usize, &xs, &mut row);
        for (c, &x) in xs.iter().enumerate() {
            let at = y as usize * SIDE + x as usize;
            assert_eq!(grid[10 * r + c], expected[at]);
            assert_eq!(old.pixel(at), expected[at]);
            assert_eq!(fetch(c), expected[at]);
        }
        assert_eq!(grid[10 * r + 8], [111; 4]);
    }
    assert!(old.contiguous_pixels().is_none());
}

fn reject_changed_low_bit(base: &Tiles, old: &Tile) {
    let key = [0, 0];
    let Some(Storage::Dense(page)) = old.storage() else { panic!() };
    let (source, origin) = {
        let data = page.encoded.read().unwrap();
        let Some(Samples::First(v, origin)) = data.as_ref() else { panic!() };
        (v.mask.clone(), *origin)
    };
    let mut weights = RawPage::<u16>::zeroed(false).unwrap();
    for (y, row) in weights.chunks_exact_mut(SIDE).enumerate() {
        source.project(origin, y * SIDE, row);
    }
    // A changed word in the *last* row is unrelated to the current span.
    weights[PIXELS - 1] ^= 1;
    let mut paint = base.clone();
    paint.install_multiply(key, base.tile(key).unwrap().clone(), source.rgb(), weights).unwrap();
    let held = paint.clone();
    let prior = held.tile(key).unwrap().read_pixels().into_owned();
    let moved = MOVES.get();
    let apply = |p: &mut Tiles, before: &Tiles, tint| p.apply_multiply(before, 0, 0, tint,
        &[65535], &[true], Some(&source), #[cfg(feature = "heap-trace")] None);
    assert_eq!(apply(&mut paint, base, [0; 3]), None);
    let unrelated = self::base();
    assert_eq!(apply(&mut paint, unrelated.current_plane(), source.rgb()), None);
    assert_eq!(apply(&mut paint, base, source.rgb()), Some(true));
    assert_eq!(MOVES.get(), moved);
    assert!(!held.tile(key).unwrap().expired_opening());
    assert!(held.tile(key).unwrap().matches_pixels(&prior));
    assert_ne!(paint.pixel(0, 0), prior[0]);
}

#[test]
fn terminal_mask_moves_the_table_and_preserves_old_grid_alpha_cow_and_history() {
    let _guard = Guard;
    let doc = base();
    let (before, after) = reference(&doc);
    let mut ed = start(&doc, [true, true]);
    let held = ed.doc().current_plane().clone();
    let raw: Vec<_> = held.iter().map(|(k, p)| (k, raw_weights(p), Arc::downgrade(p))).collect();
    assert!(finish(&mut ed) && !ed.stroke_refused());
    assert_eq!(MOVES.get(), held.len());
    equality(ed.doc().current_plane(), &after);
    for (key, ptr, weak) in raw {
        let old = held.tile(key).unwrap();
        let new = ed.doc().current_plane().tile(key).unwrap();
        assert!(old.matches_storage(&weak) && !new.matches_storage(&weak));
        assert_eq!(raw_weights(new), ptr);
        check_reader(old, before.tile(key).unwrap());
    }
    reject_changed_low_bit(doc.current_plane(), held.tile([0, 0]).unwrap());
    assert!(ed.undo());
    equality(ed.doc().current_plane(), doc.current_plane());
    assert!(ed.redo());
    equality(ed.doc().current_plane(), &after);
    let mut edit = held.clone();
    edit.row_mut(3, 4, 243)[0] = [1111; 4];
    assert_ne!(edit.pixel(3, 4), held.pixel(3, 4));
    equality(&held, &before);
    let p = held.tile([1, 1]).unwrap();
    let expected = before.tile([1, 1]).unwrap().read_pixels().into_owned();
    std::thread::scope(|s| {
        s.spawn(|| assert_eq!(p.pixels(), expected.as_slice()));
        s.spawn(|| assert!(p.matches_pixels(&expected)));
    });
    assert!(!p.expired_opening());
    equality(ed.doc().current_plane(), &after);
}

#[test]
fn terminal_mask_requires_both_pressure_probes_and_a_strong_reader() {
    let _guard = Guard;
    let doc = base();
    let (before, after) = reference(&doc);
    for probes in [[false, true], [true, false]] {
        let mut ed = start(&doc, probes);
        let held = ed.doc().current_plane().clone();
        assert!(finish(&mut ed));
        assert_eq!(MOVES.get(), 0);
        assert!(held.iter().all(|(_, p)| !p.expired_opening()));
        equality(&held, &before);
        equality(ed.doc().current_plane(), &after);
    }
    let mut ed = start(&doc, [true, true]);
    let token = ed.doc().current_plane().token();
    let weak = Arc::downgrade(ed.doc().current_plane().tile([0, 0]).unwrap());
    assert!(finish(&mut ed));
    assert_eq!(MOVES.get(), 0);
    assert!(!token.matches(ed.doc().current_plane()) && weak.upgrade().is_none());
    equality(ed.doc().current_plane(), &after);
}

#[test]
fn terminal_mask_rechecks_promotions_busy_readers_and_denied_storage() {
    let _guard = Guard;
    let doc = base();
    let (before, after) = reference(&doc);
    for action in 0..3 {
        let mut ed = start(&doc, [true, true]);
        let held = ed.doc().current_plane().clone();
        let Some(Storage::Dense(page)) = held.tile([0, 0]).unwrap().storage() else { panic!() };
        let busy = (action == 0).then(|| page.encoded.read().unwrap());
        if action == 1 {
            VERIFIED.set(Some(|t| { std::thread::scope(|s| { s.spawn(|| { let _ = t.pixels(); }); }); }));
        }
        if action == 2 { handle::DENY.set(true); }
        assert!(finish(&mut ed) && !ed.stroke_refused());
        drop(busy);
        assert!(VERIFIED.get().is_none() && !handle::DENY.get());
        assert!(MOVES.get() < held.len(), "no rejection for action {action}");
        equality(ed.doc().current_plane(), &after);
        equality(&held, &before);
    }
}

#[test]
fn terminal_mask_restores_the_whole_contact_after_a_later_refusal_or_cancel() {
    let _guard = Guard;
    let doc = base();
    let (before, _) = reference(&doc);
    let mut ed = start(&doc, [true, true]);
    let held = ed.doc().current_plane().clone();
    FAIL.set(Some(ed.test_stroke_memory()));
    assert!(!finish(&mut ed) && ed.stroke_refused());
    assert_eq!(MOVES.get(), 1);
    assert!(!ed.can_undo());
    equality(ed.doc().current_plane(), doc.current_plane());
    equality(&held, &before);
    let mut next = start(&doc, [true, true]);
    let prefix = next.doc().current_plane().clone();
    next.cancel();
    assert!(!next.can_undo() && MOVES.get() == 0);
    equality(next.doc().current_plane(), doc.current_plane());
    equality(&prefix, &held);
}

#[cfg(target_os = "linux")]
mod pressure;

mod held;
