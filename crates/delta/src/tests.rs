use super::*;
use mousedraw_canvas::{Blend, Depth, Layer, Selection, Tiles, tiles};
use std::sync::Arc;

const B: usize = 16 << 20;
const RED: [u16; 4] = [65001, 7, 21, 62397];
const BLUE: [u16; 4] = [19, 512, 61333, 65535];

fn empty() -> Document {
    Document::new(513, 259, Depth::Sixteen).unwrap()
}

fn paint(d: &mut Document, x: u32, y: u32, c: [u16; 4]) {
    let w = d.width;
    d.active_mut().pixels.row_mut(x, y, w)[0] = c;
}

fn full() -> Document {
    let mut d = empty();
    d.dpi = 319.15234;
    d.paper = Some([4333, 577, 31223, 60997]);
    paint(&mut d, 10, 11, [11, 387, 13, 0]);
    paint(&mut d, 512, 258, BLUE);
    let mut g = Layer::empty(2, "Group");
    g.group = true;
    g.passthrough = true;
    g.expanded = false;
    g.mask = Some(Tiles::default());
    let l = d.active_mut();
    l.name = "hidden".to_owned();
    l.parent = Some(2);
    l.visible = false;
    l.locked = true;
    l.lock_position = true;
    l.lock_pixels = true;
    l.link = Some(2);
    l.alpha_lock = true;
    l.tag = 3;
    l.clip = true;
    l.opacity = 21811;
    l.fill_opacity = 11291;
    l.blend = Blend::SoftLight;
    l.mask_enabled = false;
    l.mask_default = 33991;
    l.mask_density = 53301;
    l.mask_linked = false;
    l.mask = Some(Tiles::default());
    l.mask.as_mut().unwrap().row_mut(5, 7, 513)[0] = RED;
    l.metadata
        .insert("future.text".into(), Arc::from(r#"{"z":"画"}"#));
    let plane = l.pixels.clone();
    d.layers.push(g);
    d.edit_mask = true;
    d.metadata
        .insert("future".into(), Arc::from(r#" { "a" : 0.0100 } "#));
    d.assets.insert(
        "embedded".into(),
        Arc::from(vec![91u8; cells::PART * 3 + 1]),
    );
    d.assets.insert("zero".into(), Arc::from([]));
    d.planes.insert("extra".into(), plane);
    d.planes.insert("empty".into(), Tiles::default());
    let mut selection = Selection::new(d.dimensions(), 2399);
    selection.row_mut(131, 259 - 1)[0] = 64117;
    selection.row_mut(0, 0)[0] = 2399;
    d.selection = Some(selection);
    d
}

fn roundtrip(a: &Document, b: &Document) -> Document {
    let delta = diff(a, b, B).unwrap();
    assert_eq!(delta.base, digest(a).unwrap());
    assert_eq!(delta.target, digest(b).unwrap());
    let encoded = delta.encode(B).unwrap();
    let received = Delta::decode(&encoded, B).unwrap();
    assert_eq!(received, delta);
    let result = strict(a, &received, B).unwrap();
    assert_eq!(digest(&result).unwrap(), delta.target);
    result
}

#[test]
fn all_fields_extensions_masks_selection_precision_and_deletion() {
    let a = Document::new(3, 2, Depth::Eight).unwrap();
    let b = full();
    let result = roundtrip(&a, &b);
    assert_eq!(result.metadata, b.metadata);
    assert_eq!(result.assets, b.assets);
    assert_eq!(result.layers[0].metadata, b.layers[0].metadata);
    assert_eq!(result.layers[0].pixels.pixel(10, 11), [11, 387, 13, 0]);
    assert_eq!(result.layers[0].mask.as_ref().unwrap().pixel(5, 7), RED);
    assert!(result.layers[1].mask.as_ref().unwrap().is_empty());
    assert!(result.edit_mask && result.layers[0].locked && result.layers[1].passthrough);
    assert_eq!(result.selection.as_ref().unwrap().value(131, 258), 64117);
    assert!(result.selection.as_ref().unwrap().page([0, 0]).is_some());
    let back = roundtrip(&result, &a);
    assert_eq!(back.dimensions(), [3, 2]);
    assert!(back.assets.is_empty() && back.planes.is_empty() && back.selection.is_none());
}

#[test]
fn sparse_changes_reuse_unrelated_pages_and_skip_unchanged_planes() {
    let a = full();
    let original = digest(&a).unwrap();
    let copy = a.clone();
    assert!(Arc::ptr_eq(
        &cache::plane(&a.layers[0].pixels),
        &cache::plane(&copy.layers[0].pixels)
    ));
    let mut b = copy;
    paint(&mut b, 10, 11, [11, 387, 14, 0]);
    let patch = diff(&a, &b, B).unwrap();
    assert_eq!(patch.len(), 1);
    assert_eq!(patch.changed_pages(), 1);
    assert!(patch.encode(B).unwrap().len() < tiles::BYTES / 16);
    let c = strict(&a, &patch, B).unwrap();
    assert_eq!(c.layers[0].pixels.pixel(10, 11), [11, 387, 14, 0]);
    assert!(Arc::ptr_eq(
        a.layers[0].pixels.tile([4, 2]).unwrap(),
        c.layers[0].pixels.tile([4, 2]).unwrap()
    ));
    assert!(a.planes["extra"].same(&c.planes["extra"]));
    assert!(Arc::ptr_eq(&a.assets["embedded"], &c.assets["embedded"]));
    assert_eq!(original, digest(&a).unwrap());
    let unchanged = diff(&a, &a, B).unwrap();
    assert!(unchanged.is_empty());
    assert_eq!(
        digest(&strict(&a, &unchanged, B).unwrap()).unwrap(),
        original
    );
}

#[test]
fn additive_merge_into_same_absent_page_and_selective_undo_keep_neighbours() {
    let base = empty();
    let mut a = base.clone();
    paint(&mut a, 51, 66, BLUE);
    let mut b = base.clone();
    paint(&mut b, 52, 66, RED);
    let forward = diff(&base, &a, B).unwrap();
    assert!(strict(&b, &forward, B).is_err());
    let both = merge(&b, &forward, B).unwrap();
    assert_eq!(both.active_layer().pixels.pixel(51, 66), BLUE);
    assert_eq!(both.active_layer().pixels.pixel(52, 66), RED);
    let reverse = diff(&a, &base, B).unwrap();
    let undo = merge(&both, &reverse, B).unwrap();
    assert_eq!(digest(&undo).unwrap(), digest(&b).unwrap());
    let repeated = merge(&undo, &reverse, B).unwrap();
    assert_eq!(digest(&repeated).unwrap(), digest(&b).unwrap());
}

#[test]
fn conflicts_are_whole_pixels_and_never_apply_other_changes_in_packet() {
    let mut base = empty();
    paint(&mut base, 91, 74, BLUE);
    let mut a = base.clone();
    paint(&mut a, 91, 74, [25, 512, 61333, 65535]);
    paint(&mut a, 501, 200, RED);
    let mut b = base.clone();
    paint(&mut b, 91, 74, [19, 900, 61333, 65535]);
    let before = digest(&b).unwrap();
    let delta = diff(&base, &a, B).unwrap();
    assert!(merge(&b, &delta, B).is_err());
    assert!(conflicts(&b, &delta, B).unwrap()[0].contains("(91,74)"));
    assert_eq!(digest(&b).unwrap(), before);
    assert_eq!(b.active_layer().pixels.pixel(501, 200), [0; 4]);
    let mut far = base.clone();
    paint(&mut far, 93, 74, RED);
    paint(&mut far, 290, 205, BLUE);
    let merged = merge(&far, &delta, B).unwrap();
    assert_eq!(merged.active_layer().pixels.pixel(93, 74), RED);
    assert_eq!(merged.active_layer().pixels.pixel(290, 205), BLUE);
    assert_eq!(merged.active_layer().pixels.pixel(501, 200), RED);
    assert_eq!(
        merged.active_layer().pixels.pixel(91, 74),
        [25, 512, 61333, 65535]
    );
}

#[test]
fn selection_and_mask_pages_merge_over_implicit_coverage() {
    let mut a = empty();
    a.selection = Some(Selection::new(a.dimensions(), 12121));
    a.active_mut().mask_default = 64001;
    a.active_mut().mask = Some(Tiles::default());
    let draw = |doc: &mut Document, x: u32, amount: u16| {
        doc.selection.as_mut().unwrap().row_mut(x, 0)[0] = amount;
        doc.active_mut()
            .mask
            .as_mut()
            .unwrap()
            .row_mut_with(x, 0, 513, [0, 0, 0, 64001])[0][3] = amount;
    };
    let mut x = a.clone();
    draw(&mut x, 20, 71);
    let mut y = a.clone();
    draw(&mut y, 23, 88);
    let both = merge(&y, &diff(&a, &x, B).unwrap(), B).unwrap();
    let mut expected = x.clone();
    draw(&mut expected, 23, 88);
    assert_eq!(digest(&both).unwrap(), digest(&expected).unwrap());
    let back = merge(&both, &diff(&x, &a, B).unwrap(), B).unwrap();
    assert_eq!(digest(&back).unwrap(), digest(&y).unwrap());
}

#[test]
fn changed_defaults_conflict_with_an_offline_page_absent_from_the_patch() {
    for mask in [true, false] {
        let mut base = empty();
        let mut reset = empty();
        if mask {
            base.active_mut().mask = Some(Tiles::default());
            base.active_mut().mask_default = u16::MAX;
            reset.active_mut().mask = Some(Tiles::default());
        } else {
            base.selection = Some(Selection::new(base.dimensions(), u16::MAX));
            reset.selection = Some(Selection::new(reset.dimensions(), 0));
        }
        let mut local = base.clone();
        if mask {
            local.active_mut().mask.as_mut().unwrap()
                .row_mut_with(512, 258, 513, [0, 0, 0, u16::MAX])[0] = [127, 15, 61, 0];
        } else {
            local.selection.as_mut().unwrap().row_mut(512, 258)[0] = 31415;
        }
        let before = digest(&local).unwrap();
        let clear = diff(&base, &reset, B).unwrap();
        assert_eq!(clear.changed_pages(), 0);
        let bytes = clear.encode(B).unwrap();
        assert_eq!(bytes, postcard::to_allocvec(&clear).unwrap());
        let wire = Delta::decode(&bytes, B).unwrap();
        assert_eq!(digest(&strict(&base, &wire, B).unwrap()).unwrap(), wire.target);
        assert_eq!(digest(&merge(&reset, &wire, B).unwrap()).unwrap(), wire.target);
        assert!(!conflicts(&local, &wire, B).unwrap().is_empty());
        assert!(merge(&local, &wire, B).is_err());
        let reverse = diff(&base, &local, B).unwrap();
        assert!(!conflicts(&reset, &reverse, B).unwrap().is_empty());
        assert!(merge(&reset, &reverse, B).is_err());
        let saved = HistoryPatch::new(&base, &reset, B).unwrap();
        assert_eq!(saved.bytes(), bytes.len() + 32);
        assert!(saved.merge(&local, B).is_err());
        assert_eq!(digest(&local).unwrap(), before);
        // An unrelated colour operation is safe with the local coverage
        // witness. Re-delivery to an already reset plane is also harmless.
        paint(&mut base, 7, 11, RED);
        paint(&mut reset, 7, 11, RED);
        assert_eq!(digest(&saved.merge(&base, B).unwrap()).unwrap(), digest(&reset).unwrap());
        assert_eq!(digest(&merge(&reset, &wire, B).unwrap()).unwrap(), digest(&reset).unwrap());
    }
}

#[test]
fn mask_retraction_checks_the_new_default_and_missing_old_fill_is_not_guessed() {
    let mut base = empty();
    base.active_mut().mask = Some(Tiles::default());
    base.active_mut().mask_default = u16::MAX;
    let mut black = base.clone();
    black.active_mut().mask_default = 0;
    let mark = |d: &mut Document, x: u32, value| {
        let fill = [0, 0, 0, d.active_layer().mask_default];
        d.active_mut().mask.as_mut().unwrap().row_mut_with(x, 0, 513, fill)[0][3] = value;
    };
    let mut old = base.clone();
    mark(&mut old, 3, 0);
    let mut local = old.clone();
    mark(&mut local, 7, 7029);
    let delta = diff(&old, &black, B).unwrap();
    assert_eq!(delta.changed_pages(), 1);
    // Treating the removed page as white used to miss the collision at
    // (7, 0) and resurrect white pixels across the rest of this whole page.
    assert!(merge(&local, &delta, B).is_err());
    assert!(!conflicts(&local, &delta, B).unwrap().is_empty());
    assert!(HistoryPatch::new(&old, &black, B).unwrap().merge(&local, B).is_err());
    assert_eq!(local.active_layer().mask.as_ref().unwrap().pixel(7, 0)[3], 7029);

    // Both peers adopted black independently, but their original missing
    // page was white. A v1 message has only a hash of those old settings.
    let mut peer = black.clone();
    mark(&mut peer, 3, 9000);
    mark(&mut black, 7, 8100);
    let remote = diff(&base, &peer, B).unwrap();
    assert!(merge(&black, &remote, B).is_err());
    assert!(merge(&peer, &diff(&base, &black, B).unwrap(), B).is_err());
}

#[test]
fn context_ignores_only_local_focus_and_ordinary_color_pages() {
    let a = full();
    let mut b = a.clone();
    b.active = 2;
    b.edit_mask = false;
    paint(&mut b, 44, 45, RED);
    assert_ne!(digest(&a).unwrap(), digest(&b).unwrap());
    assert_eq!(context(&a).unwrap(), context(&b).unwrap());
    b.active_mut().mask.as_mut().unwrap().row_mut(43, 40, 513)[0] = BLUE;
    assert_ne!(context(&a).unwrap(), context(&b).unwrap());
    let mut locked = a.clone();
    locked.active_mut().locked = false;
    let mut painted = a.clone();
    paint(&mut painted, 9, 2, RED);
    assert!(merge(&locked, &diff(&a, &painted, B).unwrap(), B).is_err());
}

#[test]
fn reconciliation_transmits_only_changed_pages_and_rejects_stale_repair() {
    let authority = full();
    let mut client = authority.clone();
    client.active_mut().pixels.set([0, 0], None);
    paint(&mut client, 333, 188, BLUE);
    let marks = summary(&client, B).unwrap();
    let received = Summary::decode(&marks.encode(B).unwrap(), B).unwrap();
    assert_eq!(received, marks);
    let patch = repair(&authority, &received, B).unwrap();
    assert_eq!(patch.changed_pages(), 2);
    let restored = strict(&client, &patch, B).unwrap();
    assert_eq!(digest(&restored).unwrap(), digest(&authority).unwrap());
    paint(&mut client, 39, 19, RED);
    assert!(strict(&client, &patch, B).is_err());
    assert!(merge(&client, &patch, B).is_err());
}

#[test]
fn invalid_roots_proofs_and_decompression_budgets_are_rejected() {
    let a = empty();
    let mut b = a.clone();
    paint(&mut b, 0, 0, RED);
    let good = diff(&a, &b, B).unwrap();
    let bytes = good.encode(B).unwrap();
    assert!(Delta::decode(&bytes, tiles::BYTES - 1).is_err());
    assert!(diff(&a, &b, 64).is_err());
    assert!(summary(&a, 2).is_err());
    assert!(Delta::decode(&bytes[..bytes.len() - 1], B).is_err());
    let mut trailing = bytes.clone();
    trailing.push(1);
    assert!(Delta::decode(&trailing, B).is_err());
    for i in 0..4 {
        let mut bad = good.clone();
        match i {
            0 => bad.base[0] ^= 1,
            1 => bad.target[0] ^= 1,
            2 => {
                bad.proof.pop();
            }
            _ => bad.edits.push(bad.edits[0].clone()),
        }
        assert!(strict(&a, &bad, B).is_err());
        assert!(merge(&b, &bad, B).is_err());
    }
    let mut s = summary(&a, B).unwrap();
    s.marks[0].hash[5] ^= 1;
    assert!(repair(&b, &s, B).is_err());
}

#[test]
fn synchronizing_rows_preserves_wire_bytes_without_retaining_flat_copies() {
    fn compact(doc: &mut Document) -> Vec<Arc<mousedraw_canvas::Tile>> {
        let mut originals = Vec::new();
        let mut pack = |pages: &mut Tiles| {
            let source = pages.clone();
            for (key, tile) in source.iter() {
                let packed = Arc::new(tile.compact_rows().unwrap());
                pages.set(key, Some(packed.clone()));
                originals.push(packed);
            }
        };
        for layer in &mut doc.layers {
            pack(&mut layer.pixels);
            if let Some(mask) = &mut layer.mask {
                pack(mask);
            }
        }
        for plane in doc.planes.values_mut() {
            pack(plane);
        }
        originals
    }
    let raw = full();
    let mut updated = raw.clone();
    paint(&mut updated, 10, 11, [13, 513, 333, 0]);
    updated.active_mut().mask.as_mut().unwrap().row_mut(5, 7, 513)[0] = BLUE;
    updated.planes.get_mut("extra").unwrap().row_mut(127, 6, 513)[0] = RED;
    let mut a = raw.clone();
    let mut b = updated.clone();
    let mut pages = compact(&mut a);
    pages.extend(compact(&mut b));
    let bytes = || pages.iter().map(|t| t.buffer_bytes()).sum::<usize>();
    let before = bytes();
    assert!(before < pages.len() * tiles::BYTES / 8);
    assert_eq!(context(&raw).unwrap(), context(&a).unwrap());
    assert_eq!(summary(&updated, B).unwrap(), summary(&b, B).unwrap());
    assert_eq!(diff(&raw, &updated, B).unwrap(), diff(&a, &b, B).unwrap());
    let remote = summary(&a, B).unwrap();
    let patch = repair(&b, &remote, B).unwrap();
    assert_eq!(patch, repair(&updated, &remote, B).unwrap());
    let restored = strict(&a, &patch, B).unwrap();
    assert_eq!(digest(&restored).unwrap(), digest(&updated).unwrap());
    assert_eq!(digest(&roundtrip(&b, &a)).unwrap(), digest(&raw).unwrap());
    assert_eq!(bytes(), before);
}

#[cfg(target_os = "linux")]
mod pressure;

#[test]
fn verifying_cold_samples_keeps_wire_data_and_only_the_conflicting_original() {
    use mousedraw_canvas::{Tile, PIXELS};
    let mut a = empty();
    for i in 0..3u32 {
        let values: Vec<_> = (0..PIXELS).map(|k| match i {
            0 => [4097,931,618, (k*313) as u16],
            1 => [(k as u8) as u16*257, ((k/128) as u16)*257, 0, 0],
            _ => [k as u16, (k*2) as u16, 117, 65535],
        }).collect();
        let p = Tile::compact_samples(&values,true).unwrap();
        a.active_mut().pixels.set([i,0], Some(Arc::new(p)));
    }
    let sizes = || a.current_plane().iter().map(|(_,t)|t.buffer_bytes()).collect::<Vec<_>>();
    let start = sizes();
    let mut b = a.clone();
    for x in [0,128,256] { paint(&mut b,x,0,RED); }
    let patch = diff(&a,&b,B).unwrap();
    let packed = patch.encode(B).unwrap();
    assert_eq!(packed, postcard::to_allocvec(&patch).unwrap());
    let incoming = Delta::decode(&packed,B).unwrap();
    let check = incoming.verify(B,Purpose::Wire).unwrap();
    assert!(check.bodies.is_empty() && check.originals.is_empty());
    let checked = incoming.verify(B,Purpose::Strict).unwrap();
    assert!(checked.originals.iter().all(Option::is_none));
    assert_eq!(digest(&strict(&a,&incoming,B).unwrap()).unwrap(),digest(&b).unwrap());
    let mut local = a.clone();
    paint(&mut local,129,0,BLUE);
    let inventory = cells::collect(&local,false).unwrap();
    let conflict = incoming.verify(B,Purpose::Merge(&inventory)).unwrap();
    assert_eq!(conflict.originals.iter().flatten().count(),1);
    paint(&mut b,129,0,BLUE);
    assert_eq!(digest(&merge(&local,&incoming,B).unwrap()).unwrap(),digest(&b).unwrap());
    assert_eq!(start,sizes());
    assert!(wire::decode::<u32>(&[0x81,0], B).is_err());
    assert!(wire::decode::<u32>(&[1,0], B).is_err());
    assert_eq!(wire::decode::<u32>(&[1], B).unwrap(),1);
}

#[test]
fn staged_batch_preserves_added_and_deleted_pages_and_concurrent_edits() {
    use crate::apply::Body;
    let mut a = Document::new(4096, 128, Depth::Sixteen).unwrap();
    for i in 1..18 { paint(&mut a, i * 128, 0, RED); }
    let mut b = a.clone();
    for i in 0..17 { paint(&mut b, i * 128 + 1, 0, BLUE); }
    b.active_mut().pixels.set([17, 0], None);
    let patch = diff(&a, &b, B).unwrap();
    let bytes = patch.encode(B).unwrap();
    assert_eq!(bytes, postcard::to_allocvec(&patch).unwrap());
    let wire = Delta::decode(&bytes, B).unwrap();
    let strict_data = wire.verify(B, Purpose::Strict).unwrap();
    assert_eq!(strict_data.bodies.iter().filter(|v| matches!(v, Body::Prepared(_))).count(), 17);
    assert_eq!(digest(&strict(&a, &wire, B).unwrap()).unwrap(), digest(&b).unwrap());
    let mut local = a.clone();
    for i in 0..2 {
        paint(&mut local, i * 128 + 2, 0, RED);
        paint(&mut b, i * 128 + 2, 0, RED);
    }
    let index = cells::collect(&local, false).unwrap();
    let merge_data = wire.verify(B, Purpose::Merge(&index)).unwrap();
    assert_eq!(merge_data.bodies.iter().filter(|v| matches!(v, Body::Prepared(_))).count(), 15);
    assert_eq!(merge_data.originals.iter().flatten().count(), 1);
    assert_eq!(digest(&merge(&local, &wire, B).unwrap()).unwrap(), digest(&b).unwrap());
    paint(&mut local, 129, 0, RED);
    let unchanged = digest(&local).unwrap();
    assert!(merge(&local, &wire, B).is_err());
    assert_eq!(digest(&local).unwrap(), unchanged);
}
