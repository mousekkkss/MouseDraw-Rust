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
        {"id":"a","name":"A","image":0,"mask":1,"visible":false},
        {"id":"b","name":"B","image":2}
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
    let data = fixture(meta,&[&grid,&blank,&blank,&low,&coverage,&blank],&[
        vec![0,0,0,0,0],vec![0,0,0x12,0xff,0],vec![0,1,0x34,0xfe,0],vec![0,0,0,0,17]
    ],&[]);
    let doc = open(&data,false).unwrap().doc;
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
