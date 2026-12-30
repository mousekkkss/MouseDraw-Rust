use super::*;

#[test]
fn read_only_source_allows_recovery_and_save_as_but_no_commit_or_retirement() {
    let temp = tempdir().unwrap();
    let path = temp.path().join("fe1-2-3.mds");
    let copy = temp.path().join("copy.mds");
    let ctx = Context::standalone();
    let mut d = scene();
    d.metadata.insert("mousedraw.recovery.title".into(), r#""Synthetic""#.into());
    let saved = save(&path, &d, None, 19, &ctx).unwrap();
    let state = fs::read(&path).unwrap();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut locked = original.clone();
    locked.set_readonly(true);
    fs::set_permissions(&path, locked).unwrap();

    let (loaded, stamp) = load(&path, &ctx).unwrap();
    assert_same(&d, &loaded);
    assert!(!preview(&path).unwrap().is_empty());
    let recovered = recover(&path, &ctx).unwrap();
    assert_same(&d, &recovered.doc);
    assert!(recovered.warnings.is_empty());
    let mut changed = loaded;
    changed.active_mut().name = "Renamed".into();
    let err = save(&path, &changed, Some(&stamp), 20, &ctx).err().unwrap();
    assert!(err.contains("只读"), "{err}");
    assert!(checkpoint(&path, &changed, Some(&stamp), 20, &ctx).is_err());
    assert!(checkpoint_log(&path, &changed, Some(&stamp), 20, &ctx).is_err());
    assert!(compact(&path, &stamp, 1, &ctx).is_err());
    assert!(JournalCache::default().retire(&path, &saved.stamp, false, &ctx).is_err());
    save(&copy, &recovered.doc, None, 19, &ctx).unwrap();
    assert_same(&d, &load(&copy, &ctx).unwrap().0);
    assert_eq!(state, fs::read(&path).unwrap());
    fs::set_permissions(&path, original).unwrap();
}

#[test]
fn sparse_maximum_canvas_carries_undo_state_and_opaque_attachments_through_compaction() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("sparse.mds");
    let ctx = Context::standalone();
    let mut first = Document::new(65536, 65536, Depth::Sixteen).unwrap();
    first.paper = None;
    first.active_mut().pixels.row_mut(65535, 65535, 65536)[0] = [1, 255, 65534, 0];
    first.active_mut().metadata.insert("future.paint".into(), r#"{"pressure":[0.07,0.25,1.0],"ink":53}"#.into());
    first.assets.insert("future.raw".into(), Arc::from([0u8, 255, 7, 0, 48]));
    let mut top = Layer::empty(87, "Second");
    top.pixels.row_mut(65535, 65535, 65536)[0] = [0xabcd, 1, 511, 32769];
    top.visible = false;
    first.layers.push(top);
    let one = checkpoint(&path, &first, None, 9, &ctx).unwrap();
    let mut next = first.clone();
    next.layers[1].visible = true;
    next.active_mut().pixels.row_mut(65535, 65535, 65536)[0][0] = 3;
    let two = checkpoint(&path, &next, Some(&one.stamp), 10, &ctx).unwrap();
    assert_eq!(two.stats.encoded_tiles, 1);
    assert_eq!(two.stats.shared_assets, 1);
    let three = checkpoint(&path, &first, Some(&two.stamp), 9, &ctx).unwrap();
    let packed = compact(&path, &three.stamp, 3, &ctx).unwrap();
    assert!(packed.stamp.len() < 1 << 20);
    let versions = history(&path, &ctx).unwrap();
    assert_eq!(versions.iter().map(|v|v.revision).collect::<Vec<_>>(), [9,10,9]);
    let cap = 64 << 20;
    assert_same(&first, &load_with_limit(&path, cap, &ctx).unwrap().0);
    assert_same(&next, &load_version_with_limit(&path, 2, cap, &ctx).unwrap());
    assert_same(&first, &recover_with_limit(&path, cap, &ctx).unwrap().doc);
}
