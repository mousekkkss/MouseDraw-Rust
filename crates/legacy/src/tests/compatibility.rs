use super::*;

#[test]
fn mdraw_rechecks_embedded_png_even_if_directory_hash_matches() {
    let mut root = base();
    root["width"] = json!(2);
    let good = png();
    let mut bad_crc = good.clone();
    *bad_crc.last_mut().unwrap() ^= 1;
    let mut junk = good.clone();
    junk.push(5);
    let mut oversized = good.clone();
    oversized[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    for broken in [&good[..good.len()-12], &bad_crc, &junk, &oversized] {
        let bytes = md_raw(root.clone(),broken);
        assert!(open(&bytes, false).is_err());
        assert!(open(&bytes, true).is_err());
    }

    root["layers"] = json!([
        {"id":"a","name":"A","image":0},
        {"id":"b","name":"B","image":1}
    ]);
    root["planes"] = json!([
        {"size":good.len(),"hash":format!("{:x}",Sha256::digest(&good))},
        {"size":bad_crc.len(),"hash":format!("{:x}",Sha256::digest(&bad_crc))}
    ]);
    let text = serde_json::to_vec(&root).unwrap();
    let mut archive = b"MDRAW001".to_vec();
    archive.extend_from_slice(&(text.len() as u32).to_le_bytes());
    archive.extend_from_slice(&text);
    archive.extend_from_slice(&good);
    archive.extend_from_slice(&bad_crc);
    assert!(open(&archive, false).is_err());
    let repair = open(&archive, true).unwrap();
    assert!(repair.warnings.iter().any(|w|w.contains("PNG")));
    assert_eq!(repair.doc.layers[0].pixels.pixel(0,0), rgba16([23,31,45,0]));
    assert!(repair.doc.layers[1].pixels.is_empty());
}

#[test]
fn maximum_legacy_area_keeps_sparse_deep_pixels_without_materializing_the_canvas() {
    let mut meta = base();
    meta["width"] = json!(16384);
    meta["height"] = json!(4096);
    meta["depth"] = json!(16);
    meta["layers"] = json!([
        {"id":"a","name":"A","image":0,"mask":1,"visible":false}
    ]);
    let parameters = json!({"pressure":[0.0625,0.25,1.0],"angle":-15.25,"flow":0.007});
    meta["extra"] = json!({"futureStroke":parameters});
    let mut grid = vec![0u32;64*16];
    grid[1023] = 1;
    let mut low = grid.clone();
    low[1023] = 2;
    let mut coverage = grid.clone();
    coverage[1023] = 3;
    let blank = vec![0u32;64*16];
    let data = fixture(meta,&[&grid,&blank,&low,&coverage],&[
        vec![0,0,0,0,0],vec![0,0,0x12,0xff,0],vec![0,1,0x34,0xfe,0],vec![0,0,0,0,17]
    ],&[]);
    let doc = open(&data,false).unwrap().doc;
    let mut over = doc.clone();
    over.layers.push(Layer::empty(55,"Additional"));
    let temp = tempdir().unwrap();
    let path = temp.path().join("too-many.mds");
    let ctx = Context::standalone();
    assert!(write(&path,&over,&png(),&ctx).unwrap_err().contains("像素总量"));
    assert!(!path.exists());
    let snapshot = mousedraw_mds::encode(&over,7,&ctx).unwrap();
    assert_eq!(mousedraw_mds::decode_with_limit(&snapshot,LIMIT,&ctx).unwrap().layers.len(),2);
    let copy = round_trip(&doc);
    for d in [&doc,&copy] {
        assert_eq!(d.dimensions(),[16384,4096]);
        assert_eq!(d.depth,Depth::Sixteen);
        let l = d.active_layer();
        assert!(!l.visible);
        assert_eq!(l.pixels.len(),4);
        assert_eq!(l.pixels.pixel(16383,4095),[1,0x1234,0xfffe,0]);
        assert_eq!(l.pixels.pixel(16127,4095),[0;4]);
        assert_eq!(l.mask.as_ref().unwrap().pixel(16383,4095)[3],17);
        let root:Value = serde_json::from_str(&d.metadata[manifest::ROOT]).unwrap();
        assert_eq!(root["extra"]["futureStroke"],parameters);
    }
}

#[test]
fn both_copies_keep_16_bit_margins_and_mask_attachments_after_reordering() {
    let mut meta = base();
    meta["depth"] = json!(16);
    meta["layers"][0]["mask"] = json!(1);
    meta["channels"] = json!([{"id":"saved","name":"Saved","mask":2}]);
    meta["assets"] = json!([{"size":10,"parts":[6,7]},{"size":10,"parts":[8,9]}]);
    meta["margins"] = json!({
        "0":[{"x":-1,"y":0,"w":1,"h":1,"attachment":0,"extra":{"sub":7}}],
        "1":[{"x":1,"y":0,"w":1,"h":1,"attachment":1}]
    });
    let chunks:Vec<_> = (1u8..=10).map(|n|vec![0,n,n*2,n*3,if n%3==1 {0}else{n}]).collect();
    let src = fixture(meta,&[&[0],&[1],&[2],&[3],&[4],&[5]],&chunks,&[]);
    let original = open(&src,false).unwrap().doc;
    let mut e = mousedraw_canvas::Editor::new(original.clone());
    let copies = e.duplicate_layers(&[original.active]).unwrap();
    e.move_layers(&copies,-1).unwrap();
    assert!(e.undo() && e.undo());
    assert_eq!(e.doc().layers.len(),1);
    assert!(e.redo() && e.redo());
    let got = round_trip(e.doc());
    assert_eq!(got.layers.len(),2);
    assert_eq!(got.layers[0].id,copies[0]);
    assert_eq!(got.assets,original.assets);
    let root:Value = serde_json::from_str(&got.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root["margins"].as_object().unwrap().len(),4);
    for layer in &got.layers {
        assert_eq!(layer.pixels.pixel(0,0), [0x0104,0x0208,0x030c,0]);
        assert_eq!(layer.mask.as_ref().unwrap().pixel(0,0)[3],0x0205);
        let row:Value = serde_json::from_str(&layer.metadata[manifest::ROW]).unwrap();
        let a = row["image"].as_u64().unwrap().to_string();
        let b = row["mask"].as_u64().unwrap().to_string();
        assert_eq!(root["margins"][a.as_str()][0]["extra"]["sub"],7);
        assert_eq!(root["margins"][a.as_str()][0]["attachment"],0);
        assert_eq!(root["margins"][b.as_str()][0]["attachment"],1);
    }
    let saved = count(&root["channels"][0]["mask"]).unwrap();
    assert_eq!(got.planes[&manifest::plane_key(saved)].pixel(0,0)[3],0x0306);
}

#[test]
fn legacy_desktop_surface_budget_is_inclusive_and_counts_outer_strips() {
    let mut d = Document::new(8000,8000,Depth::Eight).unwrap();
    d.paper = None;
    for id in 2..=5 {
        d.layers.push(Layer::empty(id,"Surface"));
    }
    let ctx = Context::standalone();
    assert_eq!(export::plan(&d,LIMIT,&ctx).unwrap().planes.len(),5);
    let mut root = json!({"margins":{"1":[{"x":-1,"y":0,"w":1,"h":1,"attachment":0}]}});
    let map = std::collections::HashMap::from([(1,vec![0,1])]);
    let mut exact = root.clone();
    assets::move_margins(&mut exact,&map,319_999_998,&mut Budget(LIMIT)).unwrap();
    assert!(assets::move_margins(&mut root,&map,319_999_999,&mut Budget(LIMIT)).is_err());
}

fn paper() -> Value {
    json!({
        "id":"rust-paper","name":"纸张","blend":"source-over","locked":true,
        "visible":true,"image":0,"background":true,"opacity":1,
        "mouseDrawRustV1":{"paper":[65535,65535,65535,65535]}
    })
}

fn round_trip(doc: &Document) -> Document {
    let ctx = Context::standalone();
    let snapshot = mousedraw_mds::encode(doc, 42, &ctx).unwrap();
    let native = mousedraw_mds::decode_with_limit(&snapshot, LIMIT, &ctx).unwrap();
    let dir = tempdir().unwrap();
    let file = dir.path().join("copy.mds");
    write(&file, &native, &png(), &ctx).unwrap();
    load(&file)
}

#[test]
fn restored_paper_and_discontinuous_masked_folder_have_disjoint_ids() {
    let mut meta = base();
    meta["layers"] = json!([
        paper(),
        {"id":"a","name":"A","group":"f","image":1},
        {"id":"b","name":"B","image":2},
        {"id":"c","name":"C","group":"f","image":3,"visible":false}
    ]);
    meta["groups"] = json!([{"id":"f","name":"G","mask":4}]);
    let src = fixture(meta, &[&[0], &[1], &[1], &[1], &[2]], &[
        vec![0,255,255,255,255], vec![0,81,49,3,0], vec![0,0,0,0,111]
    ], &[]);
    let imported = open(&src, false).unwrap();
    assert!(imported.warnings.iter().any(|s| s.contains("不连续")));
    let restored = round_trip(&imported.doc);
    for doc in [&imported.doc, &restored] {
        doc.validate().unwrap();
        assert_eq!(doc.paper, Some([65535;4]));
        assert_eq!(doc.active_layer().name,"A");
        let names: Vec<_> = doc.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["A","G","B","C","G"]);
        assert_ne!(doc.layers[0].parent, doc.layers[3].parent);
        assert!(!doc.layers[3].visible);
        assert_eq!(doc.layers[3].pixels.pixel(0,0),rgba16([81,49,3,0]));
        for i in [1,4] {
            assert_eq!(doc.layers[i].mask.as_ref().unwrap().pixel(0,0)[3], 111 * 257);
        }
    }
}

#[test]
fn numeric_links_cannot_coalesce_unrelated_names_before_or_after_relink() {
    let mut meta = base();
    meta["layers"] = json!([
        {"id":"a","name":"A","image":0,"link":"new"},
        {"id":"b","name":"B","image":1,"link":"old","mouseDrawRustV1":{"link":"1"}},
        {"id":"c","name":"C","image":2,"link":"split","mouseDrawRustV1":{"link":"1"}},
        {"id":"d","name":"D","image":3,"link":"old"}
    ]);
    let src = fixture(meta,&[&[0],&[0],&[0],&[0]],&[vec![0,1,2,3,4]],&[]);
    let mut doc = open(&src,false).unwrap().doc;
    let links: Vec<_> = doc.layers.iter().map(|l|l.link.unwrap()).collect();
    assert_eq!(links, [2,1,3,1]);
    doc.layers[3].link = Some(77);
    let copy = round_trip(&doc);
    for (before, after) in doc.layers.iter().zip(&copy.layers) {
        assert_eq!(before.link, after.link);
    }
}

#[test]
fn repurposed_background_and_named_channel_preserve_extensions() {
    let mut meta = base();
    let mut backdrop = paper();
    backdrop["future"] = json!({"detail":37});
    meta["layers"] = json!([backdrop, {"id":"a","name":"A","image":1}]);
    meta["channels"] = json!([{
        "id":"rust-selection","name":"当前选区","mask":2,
        "mouseDrawRustV1":{"selection":0},"future":{"detail":11}
    }]);
    let src=fixture(meta,&[&[0],&[1],&[2]],&[
        vec![0,255,255,255,255],vec![0,4,5,6,7],vec![0,0,0,0,29]
    ],&[]);
    let doc = open(&src,false).unwrap().doc;
    let copy = round_trip(&doc);
    for d in [&doc,&copy] {
        assert!(d.paper.is_none() && d.selection.is_none());
        assert_eq!(d.layers.len(),2);
        let raw:Value=serde_json::from_str(&d.layers[0].metadata[manifest::ROW]).unwrap();
        assert_eq!(raw["future"]["detail"],37);
        let root:Value=serde_json::from_str(&d.metadata[manifest::ROOT]).unwrap();
        let ch=&root["channels"][0];
        assert_eq!(ch["future"]["detail"],11);
        let key = manifest::plane_key(count(&ch["mask"]).unwrap());
        assert_eq!(d.planes[&key].pixel(0,0)[3], 29 * 257);
    }
}
