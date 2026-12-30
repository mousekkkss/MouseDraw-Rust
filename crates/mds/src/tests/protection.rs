use super::*;

#[test]
fn repeated_damaged_pages_do_not_multiply_long_names_in_the_recovery_report() {
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("many-links.mds");
    let name="甲🙂".repeat(8192);
    let mut d=Document::new(16384,129,Depth::Sixteen).unwrap();
    let mut row=Tiles::default();
    row.row_mut(0,0,16384)[0]=[1,12341,52022,8];
    let tile=row.tile([0,0]).unwrap().clone();
    for x in 1..128 {row.set([x,0],Some(tile.clone()));}
    let l=d.active_mut();
    l.name=name.clone();
    l.pixels=row.clone();
    l.mask=Some(row.clone());
    let safe=[65533,2,1,0];
    l.pixels.row_mut(0,128,16384)[0]=safe;
    for id in 2..=4{
        let mut copy=Layer::empty(id,format!("copy {id}"));
        copy.mask=Some(row.clone());
        d.layers.push(copy);
    }
    d.planes.insert(name.clone(),row);
    checkpoint(&path,&d,None,7,&ctx).unwrap();
    let mut reader=Reader::open(&path).unwrap();
    let grid=reader.body.grid();
    let records=reader.body.layers[0].pixels.entries(&mut reader.input,grid,RGBA).unwrap();
    assert_eq!(records[0].1,records[127].1);
    drop(reader);
    flip(&path,records[0].1.at);
    let damaged=fs::read(&path).unwrap();
    assert!(load_with_limit(&path,64<<20,&ctx).is_err());
    let recovered=recover_with_limit(&path,64<<20,&ctx).unwrap();
    assert_eq!(fs::read(&path).unwrap(),damaged);
    assert_eq!(recovered.doc.active_layer().name,name);
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0,128),safe);
    assert!(recovered.doc.planes[&name].is_empty());
    assert!(recovered.doc.layers.iter().all(|l|!l.visible));
    assert!(recovered.warnings.iter().any(|s|s.contains("4 个图层的蒙版")));
    assert!(recovered.warnings[0].contains("甲🙂"));
    assert!(recovered.warnings.iter().all(|s|s.len()<1024));
    assert!(recovered.warnings.iter().map(String::len).sum::<usize>()<=64<<10);
    assert_eq!(recovered.warnings.iter().filter(|s|s.contains("截断列表")).count(),1);
}

#[test]
fn path_only_migrated_masks_require_projection_and_disable_uncovered_previews(){
    use mousedraw_canvas::{effect,vector_mask};
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    for (i,(row,needs)) in [
        (r#"{"vectorMask":{"items":[]}}"#,true),
        (r#"{"vector\u004dask":true}"#,true),
        (r#"{"vectorMask":null}"#,false),
        (r#"{"vectorMask":{"items":[]},"vectorMaskEnabled":false}"#,false),
        (r#"{"other":{"vectorMask":true}}"#,false),
    ].into_iter().enumerate(){
        let mut d=Document::new(32,8,Depth::Eight).unwrap();
        d.paper=None;
        d.active_mut().pixels.row_mut(0,0,32)[0]=[65535;4];
        d.active_mut().metadata.insert(effect::OLD_ROW.into(),row.into());
        let file=tmp.path().join(format!("mask-{i}.mds"));
        let first=save(&file,&d,None,1,&ctx).unwrap();
        let mut r=Reader::open(&file).unwrap();
        assert_eq!(r.needs_mask_projection(8<<20,&ctx).unwrap(),needs);
        assert_eq!(r.summary().has_preview,!needs);
        assert_eq!(r.preview_pixels(64,8<<20,&ctx).is_err(),needs);
        drop(r);
        let mut a=Selection::new(d.dimensions(),0);
        a.row_mut(15,0)[0]=5123;
        vector_mask::set(&mut d,1,Some(&a)).unwrap();
        save(&file,&d,Some(&first.stamp),2,&ctx).unwrap();
        let mut r=Reader::open(&file).unwrap();
        assert!(!r.needs_mask_projection(8<<20,&ctx).unwrap());
        assert!(r.summary().has_preview);
        assert_eq!(r.preview_pixels(64,8<<20,&ctx).unwrap().1[3],0);
    }
}

#[test]
fn damaged_positive_default_masks_never_uncover_source_colour_on_recovery(){
    use mousedraw_canvas::{sample,vector_mask};
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    for vector in [false,true]{
        for index in [false,true]{
            let path=dir.path().join(format!("hidden-{vector}-{index}.mds"));
            let mut d=Document::new(257,3,Depth::Sixteen).unwrap();
            d.paper=None;
            let colour=[63333,1112,2345,65535];
            d.active_mut().pixels.row_mut(0,0,257)[0]=colour;
            let mut selection=Selection::new(d.dimensions(),65535);
            selection.row_mut(0,0)[0]=0;
            selection.row_mut(256,0)[0]=13017;
            if vector{
                vector_mask::set(&mut d,1,Some(&selection)).unwrap();
            }else{
                selection.install_mask(d.active_mut());
                let mut disabled=Layer::empty(2,"disabled");
                disabled.mask=d.active_layer().mask.clone();
                disabled.mask_enabled=false;
                d.layers.push(disabled);
            }
            assert_eq!(sample(&d,0,0,true)[3],0);
            checkpoint(&path,&d,None,1,&ctx).unwrap();
            let mut reader=Reader::open(&path).unwrap();
            let grid=reader.body.grid();
            let plane=if vector{reader.body.planes[&vector_mask::key(1)]}else{reader.body.layers[0].mask.unwrap()};
            let at=if index{plane.index.unwrap().at}else{
                plane.entries(&mut reader.input,grid,RGBA).unwrap()[0].1.at
            };
            drop(reader);
            flip(&path,at);
            let original=fs::read(&path).unwrap();
            assert!(load(&path,&ctx).is_err());
            let repair=recover(&path,&ctx).unwrap();
            assert!(repair.warnings.iter().any(|s|s.contains("蒙版不完整")));
            let layer=repair.doc.active_layer();
            assert!(!layer.visible);
            assert_eq!(layer.pixels.pixel(0,0),colour);
            if !vector{assert!(repair.doc.layer(2).unwrap().visible);}
            if !index{assert_eq!(vector_mask::weight(&repair.doc,layer,256,0),13017);}
            assert_eq!(sample(&repair.doc,0,0,true)[3],0);
            let copy=path.with_extension("copy.mds");
            save(&copy,&repair.doc,None,2,&ctx).unwrap();
            let reopened=load(&copy,&ctx).unwrap().0;
            assert!(!reopened.active_layer().visible);
            assert_eq!(sample(&reopened,0,0,true)[3],0);
            assert_eq!(fs::read(&path).unwrap(),original);
        }
    }
}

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
