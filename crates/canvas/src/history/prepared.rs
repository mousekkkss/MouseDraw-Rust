//! A worker has already paid for a complete returned document. Test the
//! owner-side transaction against the old replace-inside-edit path.
use super::*;

fn many(n: usize) -> Document {
    let mut d = Document::new(16384, 8192, Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(2, 1, 16384)[0] = [17, 44, 58271, 0];
    let pixels = d.active_layer().pixels.clone();
    for i in 2..=n {
        let mut l = Layer::empty(i as LayerId, format!("Synthetic layer {i}"));
        l.pixels = pixels.clone();
        if i % 3 == 0 { l.mask = Some(pixels.clone()); }
        d.layers.push(l);
    }
    d
}

fn prepared(d: &Document) -> Document {
    let mut out = d.try_history_copy().unwrap();
    out.active = 2;
    out.active_mut().pixels.row_mut(2, 1, 16384)[0] = [1181, 21, 62320, 0];
    out
}

#[inline(never)]
fn apply(e: &mut Editor, fast: bool, next: Document) -> Result<(), String> {
    if fast {
        e.edit_document("replace", next)
    } else {
        e.edit("replace", move |d| { *d = next; Ok(()) })
    }
}

#[test]
fn owned_result_preserves_validation_revisions_and_history_even_on_refusal() {
    let original = many(128);
    let mut prior = Editor::new(original.clone());
    let mut owned = Editor::new(original.clone());
    let mut cost = None;
    for (e, fast) in [(&mut prior, false), (&mut owned, true)] {
        let initial = e.revision();
        let mut invalid = prepared(&original);
        invalid.layers[1].id = invalid.layers[0].id;
        assert!(apply(e, fast, invalid).is_err());
        assert_eq!(e.revision(), initial);
        assert!(!e.can_undo());
        assert!(e.begin(StrokeSpec {
            brush: Brush::default(), tool: Tool::Brush, color: [65535; 4], seed: 33,
        }));
        assert!(apply(e, fast, prepared(&original)).is_err() && e.drawing());
        e.cancel();
        assert_eq!(e.revision(), initial);
        apply(e, fast, prepared(&original)).unwrap();
        let edited = e.revision();
        assert_ne!(initial, edited);
        assert_eq!(e.history().collect::<Vec<_>>(), ["replace"]);
        assert_eq!(e.history_bytes(), *cost.get_or_insert(e.history_bytes()));
        assert!(e.undo());
        assert_eq!(e.revision(), initial);
        assert!(e.doc().layers[1].pixels.same(&original.layers[1].pixels));
        assert_eq!(e.doc().current_plane().pixel(2,1), [17, 44, 58271, 0]);
        assert!(e.redo());
        assert_eq!(e.revision(), edited);
        assert_eq!(e.doc().current_plane().pixel(2,1), [1181, 21, 62320, 0]);
        assert!(e.doc().layers[2].mask.as_ref().unwrap().same(&original.active_layer().pixels));
    }
}

#[test]
#[ignore = "release comparison of UI ownership after a synthetic worker reply"]
fn prepared_commit_cost() {
    use std::{hint::black_box, time::Instant};
    for n in [24, 48, 128, 256, 512] {
        let original = many(n);
        let next = prepared(&original);
        let mut ns = [[0u128; 101]; 2];
        for i in 0..109 {
            for fast in [i % 2 == 0, i % 2 == 1] {
                let mut e = Editor::new(original.clone());
                let proposal = next.clone();
                let start = Instant::now();
                apply(black_box(&mut e), fast, proposal).unwrap();
                let elapsed = start.elapsed().as_nanos();
                if i >= 8 { ns[usize::from(fast)][i - 8] = elapsed; }
                assert!(e.doc().current_plane().same(next.current_plane()));
                assert!(e.undo() && e.doc().current_plane().same(original.current_plane()));
                assert!(e.redo() && e.doc().current_plane().same(next.current_plane()));
            }
        }
        let bytes = n * size_of::<Layer>() + original.layers.iter().map(|l| l.name.len()).sum::<usize>();
        for s in &mut ns { s.sort_unstable(); }
        println!("prepared_commit {n} {bytes} {} {} {} {}", ns[0][50], ns[1][50], ns[0][95], ns[1][95]);
    }
}
