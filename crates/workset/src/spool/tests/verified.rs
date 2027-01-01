use super::*;

#[test]
fn wake_preserves_exact_weak_origins_across_aliases_masks_and_extensions() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 384, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = solid(1);
    doc.active_mut().pixels.row_mut(13, 0, 256)[0] = [519, 172, 65534, 0];
    let original = Arc::downgrade(doc.current_plane().tile([0, 0]).unwrap());
    doc.active_mut().mask = Some(solid(17));
    for id in 2..=33 {
        let mut layer = Layer::empty(id, "Sheet");
        layer.mask = Some(Tiles::default());
        if id == 33 { layer.pixels = doc.current_plane().clone(); }
        doc.layers.push(layer);
    }
    doc.planes.insert("z".into(), solid(37));
    doc.planes.insert("a".into(), solid(38));
    let tokens: Vec<_> = planes(&doc).map(Tiles::token).collect();
    let cap = Spool::restore_charge(&doc);
    let frozen = spool.freeze_owned_history(doc, None, cap, &ctx).unwrap();
    assert!(original.upgrade().is_none());
    // Populate weak residents through the ordinary cold read first.
    let older = frozen.thaw_with_limit(&ctx, cap).unwrap();
    let wake = frozen.thaw_verified(&ctx, cap).unwrap();
    drop(frozen);
    let live = wake.document();
    assert!(Arc::ptr_eq(older.current_plane().tile([0, 0]).unwrap(),
        live.layers[32].pixels.tile([0, 0]).unwrap()));
    for (i, (before, after)) in tokens.iter().zip(planes(live)).enumerate() {
        let original = wake.original(i).unwrap();
        assert!(original.same_origin(before));
        assert!(!original.matches(after));
    }
    assert!(wake.original(0).unwrap().same_origin(wake.original(64).unwrap()));
    assert!(!wake.original(2).unwrap().same_origin(wake.original(3).unwrap()));
    assert!(wake.original(tokens.len()).is_none());
    assert!(wake.original(usize::MAX).is_none());
    assert_eq!(live.planes["a"].pixel(0, 0)[0], 38);
    assert_eq!(live.planes["z"].pixel(0, 0)[0], 37);
    let rebound = live.current_plane().token();
    let mut editable = wake.into_document();
    assert!(rebound.matches(editable.current_plane()));
    editable.active_mut().pixels.row_mut(13, 0, 256)[0] = [123; 4];
    assert!(!rebound.matches(editable.current_plane()));
    assert_eq!(editable.layers[32].pixels.pixel(13, 0), [519, 172, 65534, 0]);
    assert_eq!(older.current_plane().pixel(13, 0), [519, 172, 65534, 0]);
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn a_single_unproven_record_disables_only_its_plane_and_plain_freeze_has_no_origins() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 384, Depth::Sixteen).unwrap();
    let mask = solid(315);
    doc.active_mut().pixels = noise();
    doc.active_mut().pixels.set([0, 0], mask.tile([0, 0]).cloned());
    doc.active_mut().mask = Some(mask.clone());
    let cap = Spool::restore_charge(&doc);
    let frozen = spool.freeze_history(&doc, None, cap, &ctx).unwrap();
    let entries = &frozen.0.pages.0.planes[0];
    assert!(entries[0].1.identity.proof.is_some());
    assert!(entries[1].1.identity.proof.is_none());
    let wake = frozen.thaw_verified(&ctx, cap).unwrap();
    assert!(wake.original(0).is_none());
    assert!(wake.original(1).unwrap().matches(&mask));
    assert_eq!(wake.document().current_plane().row(128, 256, 256),
        doc.current_plane().row(128, 256, 256));
    let plain = spool.freeze(&doc, &ctx).unwrap();
    let wake = plain.thaw_verified(&ctx, plain.restore_bytes()).unwrap();
    assert!(wake.original(0).is_none() && wake.original(1).is_none());
}

#[test]
fn a_cold_read_cannot_seed_a_trusted_resident_from_a_crc_only_match() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 256, Depth::Eight).unwrap();
    doc.active_mut().pixels = solid(71);
    let mut frozen = spool.freeze_owned_history(doc, None, BYTES, &ctx).unwrap();
    // A second test-only slot points at the same payload and header, but
    // has an inconsistent proof. No alteration of either CRC or the file.
    let frozen_data = Arc::get_mut(&mut frozen.0).unwrap();
    let directory = Arc::get_mut(&mut frozen_data.pages.0).unwrap();
    let block = &mut Arc::get_mut(&mut directory.planes[0]).unwrap()[0].1;
    assert_eq!(block.slot, 0);
    let mut proof = block.identity.proof.unwrap();
    proof[0] ^= 1;
    block.segment.records.insert_with_retry(1, Record {
        offset: block.offset,
        header: block.header,
        identity: Identity {
            proof: Some(proof),
            resident: Mutex::new(Resident::Rgba(Weak::new())),
        },
    }, |_| false).unwrap();
    block.slot = 1;
    let mut codec = Codec::new();
    block.read(&mut codec).unwrap();
    codec.decode(block.header).unwrap();
    assert!(frozen.thaw_with_limit(&ctx, BYTES).is_err());
    assert!(frozen.thaw_verified(&ctx, BYTES).is_err());
    let stored = &frozen.0.pages.0.planes[0][0].1;
    assert!(lock(&stored.identity.resident).expired());
}

#[test]
fn wake_rejects_budget_cancellation_and_damage_even_with_a_live_restored_page() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 256, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = solid(91);
    let frozen = spool.freeze_owned_history(doc, None, BYTES, &ctx).unwrap();
    let cap = frozen.restore_bytes();
    assert!(frozen.thaw_verified(&ctx, cap - 1).is_err());
    let stopped = Context::from_stop(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    assert!(frozen.thaw_verified(&stopped, cap).is_err());
    let held = frozen.thaw_verified(&ctx, cap).unwrap();
    assert!(held.original(0).is_some());
    let block = &frozen.0.pages.0.planes[0][0].1;
    lock(&block.segment.file).set_len(block.offset + HEADER as u64 + 1).unwrap();
    assert!(frozen.thaw_verified(&ctx, cap).is_err());
    assert_eq!(held.document().current_plane().pixel(0, 0)[0], 91);
}

#[cfg(target_endian = "little")]
#[test]
fn mixed_sixteen_bit_background_requires_proofs_for_both_opaque_random_pages() {
    // A single 20-page background from the synthetic 16K session. Its
    // third random channel has just eight significant bits. A small
    // scratch allowance permits prediction even on these two pages.
    let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    for i in 0..20u32 {
        let slot = i * 17;
        let id = (i + 1) * 31;
        let mut rng = id;
        let pixels = (0..PIXELS).map(|p| {
            if id % 8 == 0 {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                return [(rng >> 8) as u16, (rng >> 16) as u16, (rng >> 24) as u16, 65535];
            }
            let x = p as u32 % EDGE;
            let y = p as u32 / EDGE;
            let n = id + x * 3 + y / (4 + id % 13);
            [(id / 256) as u16, id as u16, n as u16, if x < 5 { 0 } else { (n * 7) as u16 }]
        }).collect();
        doc.active_mut().pixels.set([slot % 128, slot / 128],
            Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
    }
    let ctx = Context::standalone();
    let cap = Spool::restore_charge(&doc);
    for (scratch, compact) in [(1024u64, true), (4096, false)] {
        let dir = tempdir().unwrap();
        let spool = Spool::new(dir.path(), scratch << 20).unwrap();
        let frozen = spool.freeze_history(&doc, None, cap, &ctx).unwrap();
        let plane = &frozen.0.pages.0.planes[0];
        for i in [7, 15] {
            assert_eq!(plane[i].1.header.predictive(), compact);
            assert_eq!(plane[i].1.identity.proof.is_some(), compact);
        }
        let wake = frozen.thaw_verified(&ctx, cap).unwrap();
        assert_eq!(wake.original(0).is_some(), compact);
        let restored = wake.document().current_plane();
        assert_eq!(restored.len(), 20);
        for (key, tile) in doc.current_plane().iter() {
            assert!(restored.tile(key).unwrap().matches_pixels(tile.read_pixels().as_ref()));
        }
    }
}
