use super::*;
use crate::{Brush, Depth, Document, Editor, InkPoint, StrokeSpec, Tool, rgba8, rgba16};
use std::cell::Cell;

// Simulate a fragmented address space independently on each test thread.
// Reject ordinary full planes, then optionally a specific directory/block.
#[derive(Clone, Copy)]
struct Pressure { fail: usize, planes: usize, slots: usize }
thread_local! {
    static PRESSURE: Cell<Option<Pressure>> = const { Cell::new(None) };
}
fn pressure(fail: usize, work: impl FnOnce()) -> Pressure {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { PRESSURE.set(None); }
    }
    let _reset = Reset;
    PRESSURE.set(Some(Pressure { fail, planes: 0, slots: 0 }));
    work();
    PRESSURE.get().unwrap()
}
impl Tile {
    pub(in crate::tiles) fn with_fragmented_ink(fail: usize, work: impl FnOnce()) {
        pressure(fail, work);
    }

    pub(in crate::tiles) fn reserve_test_slot() -> Option<()> { slot() }

    pub(in crate::tiles) fn reject_ink_plane() -> bool {
        let Some(mut p) = PRESSURE.get() else { return false; };
        p.planes += 1;
        PRESSURE.set(Some(p));
        true
    }
}
pub(super) fn slot() -> Option<()> {
    let Some(mut p) = PRESSURE.get() else { return Some(()); };
    let allowed = p.slots != p.fail;
    p.slots += 1;
    PRESSURE.set(Some(p));
    allowed.then_some(())
}
fn page(data: &Tiles) -> &Arc<Tile> { data.tile([0, 0]).unwrap() }
const OK: usize = usize::MAX;

#[test]
fn first_strip_is_atomic_and_following_mask_rows_reuse_the_same_block() {
    let blank = [0, 0, 0, 65535];
    for transient in [false, true] {
        for fail in 0..2 {
            let mut image = Tiles::default();
            pressure(fail, || {
                assert!(image.transient_row(5, 7, EDGE, blank, transient).is_none());
                assert!(image.is_empty());
            });
        }
        let mut image = Tiles::default();
        let p = pressure(OK, || {
            let bytes = size_of::<Dense>() + COUNT * size_of::<Part>() + LEN * size_of::<Color>();
            for y in 4..8 {
                let row = image.transient_row(0, y, EDGE, blank, transient).unwrap();
                assert_eq!(row, &[blank; SIDE]);
                row[4] = [2, 9, 11, 65535];
                assert!(page(&image).is_opaque());
                assert_eq!(page(&image).buffer_bytes(), bytes);
            }
            image.transient_row(6, 8, EDGE, blank, transient).unwrap()[0] = CLEAR;
            assert!(!page(&image).is_opaque());
            assert_eq!(page(&image).buffer_bytes(), bytes + 4096);
            assert_eq!(image.pixel(127, 127), blank);
            assert!(page(&image).contiguous_pixels().is_none());
        });
        assert_eq!((p.planes, p.slots), (1, 3));
    }
}

#[test]
fn all_copy_failures_retain_the_encoded_source_then_detach_readers_and_weak_tokens() {
    let data: Vec<_> = (0..PIXELS).map(|i| {
        let v = i as u16;
        [v, !v, v.rotate_left(5), if i % 5 == 0 { 0 } else { v }]
    }).collect();
    let source = Arc::new(Tile::split_samples(&data).unwrap());
    let token = Arc::downgrade(&source);
    let mut dst = source.clone();
    for fail in 0..=COUNT {
        let p = pressure(fail, || {
            assert!(Tile::working_span(&mut dst, true, LEN, SIDE).is_none());
        });
        assert_eq!(p.slots, fail + 1);
        assert!(Arc::ptr_eq(&dst, &source) && dst.matches_storage(&token));
        assert!(source.matches_pixels(&data) && source.contiguous_pixels().is_none());
    }
    pressure(OK, || Tile::working_span(&mut dst, true, LEN, SIDE).unwrap()[0] = CLEAR);
    assert!(!dst.matches_storage(&token) && dst.has_ink_strips());
    assert!(source.matches_pixels(&data) && source.contiguous_pixels().is_none());
    let held = dst.clone();
    let weak = Arc::downgrade(&held);
    let attempts = pressure(OK, || Tile::working_span(&mut dst, true, 0, 1).unwrap()[0] = CLEAR);
    assert_eq!(attempts.planes, 0);
    assert_eq!(held.pixel(0), data[0]);
    assert!(!dst.matches_storage(&weak));
    let token = Arc::downgrade(&dst);
    pressure(COUNT, || assert!(Tile::working_span(&mut dst, false, 3, 1).is_none()));
    assert!(dst.matches_storage(&token) && dst.pixel(3) == data[3]);
    pressure(OK, || Tile::working_span(&mut dst, false, 3, 1).unwrap()[0] = CLEAR);
    assert!(token.upgrade().is_none());
    assert_eq!(dst.pixel(3), CLEAR);
}

#[test]
fn unavailable_a16_and_mixed_color_preserve_hidden_rgb_until_actual_erasure() {
    let rgb = [317, 1801, 65013];
    let pigment = [317, 1801, 65013, 331];
    let hidden = [317, 1801, 65013, 0];
    let mut image = Tiles::default();
    for fail in 0..2 {
        pressure(fail, || {
            assert!(!image.deposit_pigment(4, 2, rgb, &[pigment], true));
            assert!(image.is_empty());
        });
    }
    pressure(OK, || {
        assert_eq!(image.deposit_levels(4, 2, rgb, &[331], true), None);
        assert!(image.deposit_pigment(4, 2, rgb, &[pigment], true));
        let prefix = image.clone();
        assert!(image.deposit_pigment(4, 2, rgb, &[hidden], true));
        image.prune(&BTreeSet::from([[0, 0]]));
        assert_eq!(image.pixel(4, 2), hidden);
        assert_eq!(prefix.pixel(4, 2), pigment);
        assert!(image.deposit_pigment(4, 2, rgb, &[CLEAR], true));
        assert!(page(&image).is_empty());
        image.prune(&BTreeSet::from([[0, 0]]));
        assert!(image.is_empty());
    });
}

#[test]
fn partial_flat_quantization_stages_every_edge_before_rounding_any_sample() {
    let hidden = [977, 12401, 75, 0];
    let size = [97, 113];
    let dirty = BTreeSet::from([[0, 0]]);
    let mut image = Tiles::default();
    pressure(OK, || image.ink_row(0, 127, EDGE, hidden).unwrap()[0] = hidden);
    let bytes = page(&image).buffer_bytes();
    let original = vec![hidden; PIXELS];
    for fail in 0..(size[1] as usize).div_ceil(ROWS) {
        pressure(fail, || assert_eq!(image.quantize_visible::<true>(size, &dirty), None));
        assert_eq!(page(&image).buffer_bytes(), bytes);
        assert!(page(&image).matches_pixels(&original));
    }
    let held = image.clone();
    let p = pressure(OK, || assert_eq!(image.quantize_visible::<false>(size, &dirty), Some(false)));
    assert_eq!(p.planes, 0);
    assert!(page(&held).matches_pixels(&original));
    for y in 0..EDGE {
        for x in 0..EDGE {
            let inside = x < size[0] && y < size[1];
            assert_eq!(image.pixel(x, y), if inside { rgba16(rgba8(hidden)) } else { hidden });
        }
    }
    assert!(page(&image).contiguous_pixels().is_none());
}

fn paint(editor: &mut Editor, y: f32) -> (Tiles, bool) {
    assert!(editor.begin(StrokeSpec {
        brush: Brush { size: 27., spacing: 0.117, opacity: 0.66, hardness: 0.56,
            contact: mousedraw_ink::Contact::Legacy, ..Default::default() },
        tool: Tool::Brush, color: [301, 2193, 65331, 50129], seed: 24,
    }));
    let mut preview = Tiles::default();
    for i in 0..16 {
        editor.push(InkPoint::new(12. + 6. * i as f32, y, 0.8, i * 4167));
        if i == 8 { preview = editor.doc().active_layer().pixels.clone(); }
    }
    (preview, editor.end_at(InkPoint::new(104., y, 0., 70000)))
}

#[test]
fn preview_commit_undo_and_redo_match_full_pages_and_every_fault_restores_history() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let make = || {
            let mut editor = Editor::new(Document::new(119, 116, depth).unwrap());
            assert!(paint(&mut editor, 27.).1);
            editor
        };
        let mut oracle = make();
        let (prefix, ok) = paint(&mut oracle, 78.);
        assert!(ok);
        let mut test = make();
        let before = test.doc().active_layer().pixels.clone();
        let done = pressure(OK, || {
            let (preview, ok) = paint(&mut test, 78.);
            assert!(ok && !test.stroke_refused());
            assert!(page(&preview).same_pixels(page(&prefix)));
            assert!(page(&preview).has_ink_strips());
        });
        let after = test.doc().active_layer().pixels.clone();
        assert!(page(&after).has_ink_strips());
        assert!(page(&after).same_pixels(page(&oracle.doc().active_layer().pixels)));
        assert!(test.undo());
        assert!(page(&test.doc().active_layer().pixels).same_pixels(page(&before)));
        assert!(test.redo());
        assert!(page(&test.doc().active_layer().pixels).same_pixels(page(&after)));
        assert!(done.slots > 2);
        for fail in 0..done.slots {
            let mut editor = make();
            let revision = editor.revision();
            pressure(fail, || assert!(!paint(&mut editor, 78.).1));
            assert!(editor.stroke_refused());
            assert_eq!(editor.revision(), revision);
            assert!(page(&editor.doc().active_layer().pixels).same_pixels(page(&before)));
            assert!(editor.undo() && !editor.can_undo());
            assert!(editor.doc().active_layer().pixels.is_empty());
            assert!(editor.redo());
            assert!(page(&editor.doc().active_layer().pixels).same_pixels(page(&before)));
        }
    }
}

#[test]
fn one_refused_page_can_resume_after_verified_reclamation_without_mutating_readers() {
    let data: Vec<_> = (0..PIXELS).map(|i| [i as u16, 1, 65535, if i % 3 == 0 { 7 } else { 0 }]).collect();
    let source = Arc::new(Tile::from_pixels(data.clone()).unwrap());
    let token = Arc::downgrade(&source);
    for (fail, allow) in [(0, false), (0, true), (COUNT, true), (OK, true)] {
        let calls = Cell::new(0);
        let give_back = || { calls.set(calls.get() + 1); allow };
        let mut attempt: Option<&dyn Fn() -> bool> = Some(&give_back);
        let mut dst = source.clone();
        pressure(fail, || {
            let row = Tile::working_with(&mut dst, true, LEN, SIDE, &mut attempt);
            assert_eq!(row.is_some(), allow);
            if let Some(row) = row { row[5] = CLEAR; }
        });
        assert_eq!(calls.get(), usize::from(fail != OK));
        assert_eq!(attempt.is_some(), fail == OK);
        assert!(source.matches_storage(&token) && source.matches_pixels(&data));
        if allow {
            let mut reference = data.clone();
            reference[LEN + 5] = CLEAR;
            assert!(dst.matches_pixels(&reference));
            if fail != OK {
                let held = dst.clone();
                pressure(0, || assert!(Tile::working_with(&mut dst, true, 0, 1, &mut attempt).is_none()));
                assert!(Arc::ptr_eq(&held, &dst));
                assert_eq!(calls.get(), 1);
            }
        } else {
            assert!(Arc::ptr_eq(&source, &dst));
        }
    }
}

#[test]
fn blank_page_retries_after_both_allocators_refuse_once() {
    let mut fresh = Tiles::default();
    let blank = [1, 17, 513, 0];
    let mut resume: Option<&dyn Fn() -> bool> = Some(&|| true);
    pressure(0, || {
        let span = fresh.transient_with(5, 7, EDGE, blank, true, &mut resume).unwrap();
        assert_eq!(span[0], blank);
        span[0] = CLEAR;
    });
    assert!(resume.is_none());
    assert_eq!(page(&fresh).pixel(7 * SIDE + 5), CLEAR);
    assert_eq!(page(&fresh).pixel(7 * SIDE + 4), blank);
}
