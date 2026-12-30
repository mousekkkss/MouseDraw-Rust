//! Synthetic, self-contained fixtures. The manual archive builders do not
//! use the production MDS writer or the production pixel encoder.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use mousedraw_canvas::{Blend, Depth, Layer, Selection, Tiles, rgba16};
use mousedraw_workset::Context;
use serde_json::json;
use std::{fs, io::Cursor, path::Path};
use tempfile::tempdir;

const LIMIT: usize = 64 << 20;
mod auxiliary;
mod compatibility;
mod effects;
mod identity;
mod originals;
mod patterns;
mod profiles;
mod refine;
mod repair;
mod text;
mod traces;
mod transfer;
mod vector;
mod virtual_paper;

fn fixture(meta: Value, streams: &[&[u32]], chunks: &[Vec<u8>], cover: &[u8]) -> Vec<u8> {
    let text = serde_json::to_vec(&meta).unwrap();
    let mut out = vec![0u8; 48];
    out[..8].copy_from_slice(b"MDS\x1a0001");
    for (offset, value) in [
        (16, text.len()),
        (20, cover.len()),
        (24, chunks.len()),
        (28, streams.len()),
    ] {
        out[offset..offset + 4].copy_from_slice(&(value as u32).to_le_bytes());
    }
    out[32..34].copy_from_slice(&256u16.to_le_bytes());
    out[34] = u8::from(meta["depth"] == 16) * 2 + u8::from(!meta["assets"].is_null());
    for (offset, key) in [(36, "width"), (38, "height")] {
        out[offset..offset + 2]
            .copy_from_slice(&(meta[key].as_u64().unwrap() as u16).to_le_bytes());
    }
    out[40..44].copy_from_slice(&(meta["dpi"].as_f64().unwrap() as f32).to_le_bytes());
    out[44..46].copy_from_slice(&(meta["layers"].as_array().unwrap().len() as u16).to_le_bytes());
    out.extend_from_slice(cover);
    out.extend_from_slice(&text);
    for plane in streams {
        for reference in *plane {
            out.extend_from_slice(&reference.to_le_bytes());
        }
    }
    for chunk in chunks {
        out.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
        out.extend_from_slice(&Sha256::digest(chunk));
    }
    let length = out.len() as u32;
    out[8..12].copy_from_slice(&length.to_le_bytes());
    crc(&mut out);
    for chunk in chunks {
        out.extend_from_slice(chunk);
    }
    out
}

fn u32_at(data: &[u8], i: usize) -> usize {
    u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize
}

fn crc(bytes: &mut [u8]) {
    let sum = crc32fast::hash(&bytes[16..u32_at(bytes, 8)]);
    bytes[12..16].copy_from_slice(&sum.to_le_bytes());
}

fn open(bytes: &[u8], repair: bool) -> Result<Imported> {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("synthetic");
    fs::write(&path, bytes).unwrap();
    let result = read(&path, repair, LIMIT, &Context::standalone());
    assert_eq!(fs::read(path).unwrap(), bytes);
    result
}

fn load(path: &Path) -> Document {
    read(path, false, LIMIT, &Context::standalone())
        .unwrap()
        .doc
}

fn base() -> Value {
    json!({
        "width":1, "height":1, "dpi":72.5, "active":"a",
        "layers":[{"id":"a","name":"A","image":0}]
    })
}

fn png() -> Vec<u8> {
    png_variant(60)
}

fn png_variant(red:u8) -> Vec<u8> {
    let mut output = Cursor::new(vec![]);
    let pixels = image::RgbaImage::from_raw(2, 1, vec![23, 31, 45, 0, red, 80, 127, 255]).unwrap();
    image::DynamicImage::ImageRgba8(pixels)
        .write_to(&mut output, image::ImageFormat::Png)
        .unwrap();
    output.into_inner()
}

fn md_raw(mut root: Value, body: &[u8]) -> Vec<u8> {
    root["planes"] = json!([{"size":body.len(), "hash":format!("{:x}",Sha256::digest(body))}]);
    let json = serde_json::to_vec(&root).unwrap();
    let mut out = b"MDRAW001".to_vec();
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(&json);
    out.extend_from_slice(body);
    out
}

#[test]
fn borrowed_streams_match_file_import_without_repair_or_path_resolution(){
    let ctx=Context::standalone();
    let mut root=base();
    root["depth"]=json!(16);
    let layers=fixture(root,&[&[0],&[1]],&[vec![0,8,27,91,0],vec![0,1,3,5,0]],&[]);
    let mut root=base();
    root["width"]=json!(2);
    let old=md_raw(root,&png());
    for mut bytes in [layers,old]{
        let before=hash(&bytes);
        let expected=open(&bytes,false).unwrap().doc;
        let d=from_bytes(&bytes,LIMIT,&ctx).unwrap().doc;
        assert_eq!(d.dimensions(),expected.dimensions());
        assert_eq!(d.depth,expected.depth);
        assert_eq!(d.active_layer().pixels.pixel(0,0),expected.active_layer().pixels.pixel(0,0));
        assert_eq!(d.active_layer().pixels.pixel(0,0)[3],0);
        assert!(from_bytes(&bytes,64,&ctx).is_err());
        assert!(from_bytes(&bytes[..bytes.len()-1],LIMIT,&ctx).is_err());
        assert_eq!(hash(&bytes),before);
        *bytes.last_mut().unwrap()^=1;
        assert!(from_bytes(&bytes,LIMIT,&ctx).is_err());
    }
}

#[test]
fn md_raw_checks_each_png_keeps_hidden_rgb_and_migrates_to_a_new_path() {
    let image = png();
    let mut root = base();
    root["width"] = json!(2);
    root["preview"] = json!(format!("data:image/png;base64,{}", STANDARD.encode(&image)));
    let original = md_raw(root.clone(), &image);
    let temp = tempdir().unwrap();
    let old = temp.path().join("drawing.mdraw");
    fs::write(&old, &original).unwrap();
    assert_eq!(preview(&old).unwrap(), image);
    let doc = load(&old);
    assert_eq!(doc.depth, Depth::Eight);
    assert_eq!(
        doc.active_layer().pixels.pixel(0, 0),
        rgba16([23, 31, 45, 0])
    );
    let dest = temp.path().join("converted.mds");
    write(&dest, &doc, &image, &Context::standalone()).unwrap();
    assert_eq!(
        load(&dest).active_layer().pixels.pixel(1, 0),
        rgba16([60, 80, 127, 255])
    );
    assert!(preview(&dest).unwrap().starts_with(b"RIFF"));
    assert_eq!(fs::read(old).unwrap(), original);
    let mut damaged = original;
    *damaged.last_mut().unwrap() ^= 1;
    assert!(open(&damaged, false).is_err());
    assert!(open(&md_raw(base(), &image), false).is_err());
    root["depth"] = json!(16);
    assert!(open(&md_raw(root, &image), false).is_err());
}

#[test]
fn independent_modes_differential_wrap_and_row_reset() {
    let (w, h) = (48usize, 3usize);
    let n = w * h;
    for mode in [2u8, 3] {
        let mut data = vec![0u8; n * (mode as usize + 1)];
        data[0] = 250;
        data[1] = 10;
        data[n] = 9;
        data[n * 2] = 252;
        if mode == 3 {
            data[n * 3] = 12;
        }
        let mut packed = vec![mode];
        packed.extend(lz4_flex::block::compress(&data));
        let codec::Bytes::Pixels(decoded) = codec::decode(&packed, w, h).unwrap() else {
            panic!()
        };
        let alpha = if mode == 3 { 12 } else { 255 };
        assert_eq!(&decoded[0..8], &[3, 250, 246, alpha, 13, 4, 0, alpha]);
        assert_eq!(
            &decoded[4 * w..4 * w + 4],
            &[0, 0, 0, if mode == 3 { 0 } else { 255 }]
        );
    }
    let raw = [1, 2, 3, 4].repeat(n);
    let mut compressed = vec![4];
    compressed.extend(lz4_flex::block::compress(&raw));
    let codec::Bytes::Pixels(decoded) = codec::decode(&compressed, w, h).unwrap() else {
        panic!()
    };
    assert_eq!(decoded, raw);
    let codec::Bytes::Pixels(decoded) = codec::decode(&[1, 9, 8, 7, 0], 1, 1).unwrap() else {
        panic!()
    };
    assert_eq!(decoded, [9, 8, 7, 0]);
    assert!(codec::decode(&[1, 1, 2], 1, 1).is_err());
    assert!(codec::decode(&[4, 0], 1, 1).is_err());
    assert!(codec::decode(&[5, 1, 2, 3, 4], 1, 1).is_err());
    assert!(codec::decode(&compressed, w, h + 1).is_err());
}

#[test]
fn high_and_low_bytes_are_matched_per_plane_and_edge_geometry() {
    let mut root = base();
    root["depth"] = json!(16);
    root["width"] = json!(257);
    root["height"] = json!(513);
    root["layers"][0]["mask"] = json!(1);
    root["layers"][0]["visible"] = json!(false);
    let data = fixture(
        root,
        &[&[0; 6], &[1; 6], &[1; 6], &[0; 6]],
        &[vec![0, 7, 8, 9, 0], vec![0, 1, 2, 3, 0]],
        &[],
    );
    let doc = open(&data, false).unwrap().doc;
    let layer = doc.active_layer();
    assert!(!layer.visible);
    for (x, y) in [(0, 0), (127, 128), (255, 255), (256, 512)] {
        assert_eq!(layer.pixels.pixel(x, y), [1793, 2050, 2307, 0]);
        assert_eq!(layer.mask.as_ref().unwrap().pixel(x, y), [263, 520, 777, 0]);
    }
    assert_eq!(layer.pixels.pixel(257, 512), [0; 4]);
}

#[test]
fn writer_round_trip_keeps_group_order_links_masks_paper_and_live_selection() {
    let mut doc = Document::new(257, 129, Depth::Sixteen).unwrap();
    doc.dpi = 240.25;
    let mut layer = Layer::empty(901, "空白透明色");
    layer.visible = false;
    layer.alpha_lock = true;
    layer.parent = Some(202);
    layer.link = Some(701);
    layer.opacity = 13789;
    layer.mask = Some(Tiles::default());
    layer.mask_density = 60222;
    layer.set_mask_feather(2.25).unwrap();
    layer.mask_enabled = false;
    layer.mask_linked = false;
    layer.blend = Blend::ColorBurn;
    layer.pixels.row_mut(256, 128, 257)[0] = [0x0001, 0xbaff, 0x1000, 0];
    let mut group = Layer::empty(202, "组");
    group.group = true;
    group.expanded = false;
    group.passthrough = true;
    group.mask = Some(Tiles::default());
    group.mask_default = 65535;
    doc.layers = vec![layer, group];
    doc.active = 901;
    doc.edit_mask = true;
    let mut selection = Selection::new([257, 129], 65535);
    selection.row_mut(256, 128)[0] = 113;
    doc.selection = Some(selection);
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("export.mds");
    write(&file, &doc, &[], &Context::standalone()).unwrap();
    let bytes = fs::read(&file).unwrap();
    assert_eq!(&bytes[..8], b"MDS\x1a0001");
    assert_eq!(u32_at(&bytes, 28), 10);
    assert!(u32_at(&bytes, 24) < 20);
    assert!(preview(&file).unwrap().starts_with(b"RIFF"));
    let new = load(&file);
    assert_eq!(new.paper, doc.paper);
    assert_eq!(new.layers.len(), 2);
    assert_eq!(new.active, 901);
    assert!(new.edit_mask);
    let l = new.active_layer();
    assert_eq!(l.link, Some(701));
    assert_eq!(l.parent, Some(202));
    assert!(!l.visible && !l.mask_enabled && !l.mask_linked && l.alpha_lock);
    assert_eq!(l.opacity, 13789);
    assert_eq!(l.mask_density, 60222);
    assert_eq!(l.mask_feather(), 2.25);
    assert_eq!(l.blend, Blend::ColorBurn);
    assert_eq!(l.pixels.pixel(256, 128), [1, 0xbaff, 0x1000, 0]);
    let g = new.layer(202).unwrap();
    assert!(g.group && g.passthrough && !g.expanded);
    assert_eq!(g.mask_default, 65535);
    assert!(g.mask.as_ref().unwrap().is_empty());
    assert_eq!(g.mask_weight(111, 0), 65535);
    let s = new.selection.unwrap();
    assert_eq!(s.value(2, 4), 65535);
    assert_eq!(s.value(256, 128), 113);
}

fn extended() -> Vec<u8> {
    let image = png();
    let pins:Vec<_>=[[0,0],[1,0],[1,1],[0,1]].into_iter().map(|[x,y]|
        json!({"from":{"x":x,"y":y},"to":{"x":x,"y":y}})
    ).collect();
    let root = json!({
        "width":1, "height":1, "dpi":72, "active":"l",
        "layers":[{
            "id":"l", "image":3, "mask":1, "name":"A", "group":"g",
            "smart":{"source":2, "matrix":[1,0,0,1,0,0], "attachment":0, "format":"png"},
            "filterBase":0, "filters":[{
                "id":"lensBlur","values":[],"mask":4,"depthMap":5,
                "gallery":{"version":1,"mode":"lens","lens":{"depth":"alpha"}}
            }],
            "warpSelection":8, "perspectiveWarp":{
                "version":1,"selected":true,"sourceId":"source",
                "sourceHash":"1".repeat(64),"resultHash":"2".repeat(64),
                "options":{"outer":"full","radius":8},"filter":"linear",
                "layout":{"pins":pins,"faces":[[0,1,2,3]],"locks":[{"axis":"h","a":0,"b":1}]},
                "region":{"x":0,"y":0,"w":1,"h":1}
            },
            "style":{"future":{"opaque":true}}, "future":"kept"
        }],
        "groups":[{"id":"g","mask":7}],
        "channels":[{"name":"通道","id":"saved","mask":6}],
        "margins":{"3":[{"x":-1,"y":0,"w":1,"h":1,"attachment":1}]},
        "assets":[{"size":image.len(),"parts":[1,2]}, {"size":5,"parts":[0]}],
        "extra":{"future":{"key":[42,"a"]}}, "futureRoot":true
    });
    let plane: &[u32] = &[0];
    fixture(
        root,
        &[plane; 9],
        &[
            vec![0, 2, 3, 4, 5],
            image[..10].to_vec(),
            image[10..].to_vec(),
        ],
        &[],
    )
}

#[test]
fn extension_planes_attachment_boundaries_and_margins_move_with_their_owner() {
    let mut doc = open(&extended(), false).unwrap().doc;
    assert_eq!(doc.planes.len(), 6);
    assert_eq!(doc.assets.len(), 2);
    assert_eq!(doc.assets[&assets::key(0)].as_ref(), png());
    doc.layers.insert(0, Layer::empty(300, "新增"));
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("changed.mds");
    write(&file, &doc, &[], &Context::standalone()).unwrap();
    let new = load(&file);
    assert_eq!(new.assets, doc.assets);
    assert_eq!(new.planes.len(), 6);
    assert_eq!(new.metadata[assets::PARTS], doc.metadata[assets::PARTS]);
    let restored: Value = serde_json::from_str(&new.metadata[manifest::ROOT]).unwrap();
    assert_eq!(restored["margins"]["1"][0]["x"], -1);
    assert_eq!(restored["extra"]["future"]["key"], json!([42, "a"]));
    let raw: Value = serde_json::from_str(&new.active_layer().metadata[manifest::ROW]).unwrap();
    assert_eq!(raw["future"], "kept");
    assert_eq!(raw["smart"]["matrix"], json!([1, 0, 0, 1, 0, 0]));
    assert_eq!(raw["style"]["future"]["opaque"], true);
    assert_eq!(raw["image"], 1);
    let key = manifest::plane_key(count(&raw["filters"][0]["depthMap"]).unwrap());
    assert_eq!(new.planes[&key].pixel(0, 0), rgba16([2, 3, 4, 5]));
}

#[test]
fn damaged_attachment_requires_opt_in_and_warns_about_downgraded_copy() {
    let mut bytes = extended();
    *bytes.last_mut().unwrap() ^= 1;
    assert!(open(&bytes, false).is_err());
    let imported = open(&bytes, true).unwrap();
    assert!(imported.warnings.iter().any(|w| w.contains("附件")));
    // The final block is part of smart attachment 0. Slot 1 (an
    // off-canvas strip) and all six extension planes are independent.
    assert_eq!(imported.doc.assets.len(),2);
    assert!(imported.doc.assets[&assets::key(0)].is_empty());
    assert_eq!(imported.doc.assets[&assets::key(1)].as_ref(),[0,2,3,4,5]);
    assert_eq!(imported.doc.planes.len(),6);
    let row:Value=serde_json::from_str(&imported.doc.active_layer().metadata[manifest::ROW]).unwrap();
    assert!(row["smart"]["attachment"].is_null());
    assert_eq!(row["style"]["future"]["opaque"],true);
    let root:Value=serde_json::from_str(&imported.doc.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root["margins"]["3"][0]["attachment"],1);
    assert!(imported.doc.active_layer().mask.is_some());
    assert_eq!(
        imported.doc.active_layer().pixels.pixel(0, 0),
        rgba16([2, 3, 4, 5])
    );
}

#[test]
fn high_damage_is_clear_and_truncated_low_falls_back_to_the_high_byte() {
    let mut root = base();
    root["width"] = json!(257);
    root["depth"] = json!(16);
    let original = fixture(
        root,
        &[&[0, 1], &[2, 3]],
        &[
            vec![0, 30, 50, 70, 90],
            vec![0, 3, 5, 7, 9],
            vec![0, 11, 22, 33, 44],
            vec![0, 1, 2, 3, 4],
        ],
        &[],
    );
    let mut high = original.clone();
    let pos = u32_at(&high, 8);
    high[pos + 1] ^= 1;
    assert!(open(&high, false).is_err());
    let repaired = open(&high, true).unwrap();
    assert_eq!(repaired.doc.active_layer().pixels.pixel(0, 0), [0; 4]);
    assert_eq!(
        repaired.doc.active_layer().pixels.pixel(256, 0),
        [769, 1282, 1795, 2308]
    );
    assert!(repaired.warnings.iter().any(|s| s.contains("透明块")));
    let low = &original[..original.len() - 1];
    assert!(open(low, false).is_err());
    let repaired = open(low, true).unwrap();
    assert_eq!(
        repaired.doc.active_layer().pixels.pixel(256, 0),
        rgba16([3, 5, 7, 9])
    );
    assert!(repaired.warnings.iter().any(|s| s.contains("低位")));
    assert!(open(&original[..pos], true).is_err());
}

#[test]
fn broken_directory_and_extra_file_bytes_are_never_repaired() {
    let original = fixture(base(), &[&[0]], &[vec![0, 1, 2, 3, 4]], &[]);
    for pos in [12, 16, 20, 24, 28, 32, 34, 36, 38, 40, 44, 46] {
        let mut copy = original.clone();
        copy[pos] ^= 1;
        if pos != 12 {
            crc(&mut copy);
        }
        assert!(open(&copy, true).is_err(), "accepted modified offset {pos}");
    }
    let mut longer = original;
    longer.push(1);
    assert!(open(&longer, true).is_err());
}

#[test]
fn invalid_references_duplicate_hashes_and_cycles_are_rejected() {
    let color = vec![0, 1, 2, 3, 4];
    let mut root = base();
    root["width"] = json!(257);
    for refs in [&[0, 1], &[0, 0], &[0, 2]] {
        let bytes = fixture(root.clone(), &[refs], &[color.clone(), color.clone()], &[]);
        assert!(open(&bytes, false).is_err());
    }
    let mut root = base();
    root["layers"][0]["mask"] = json!(0);
    assert!(
        open(
            &fixture(root, &[&[0], &[0]], std::slice::from_ref(&color), &[]),
            false
        )
        .is_err()
    );
    let mut root = base();
    root["groups"] = json!([{"id":"a1","parent":"a2"},{"id":"a2","parent":"a1"}]);
    assert!(open(&fixture(root, &[&[0]], &[color], &[]), false).is_err());
}

#[test]
fn low_budget_large_canvas_wrong_precision_and_existing_path_fail_safely() {
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("existing.mds");
    let bytes = fixture(base(), &[&[0]], &[vec![0, 7, 5, 3, 1]], &[]);
    fs::write(&file, &bytes).unwrap();
    let ctx = Context::standalone();
    assert!(read(&file, false, 8, &ctx).is_err());
    let mut doc = Document::new(2, 1, Depth::Eight).unwrap();
    assert!(write(&file, &doc, &[], &ctx).is_err());
    assert_eq!(fs::read(&file).unwrap(), bytes);
    let new = tmp.path().join("never-created.mds");
    doc.active_mut().pixels.row_mut(0, 0, 2)[0] = [0, 0, 0, 1];
    assert!(write(&new, &doc, &[], &ctx).is_err());
    let huge = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    assert!(write(&new, &huge, &[], &ctx).is_err());
    assert!(!new.exists());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
}

#[test]
fn gradient_spanning_partial_legacy_blocks_deduplicates_unchanged_layers() {
    let mut doc = Document::new(255, 257, Depth::Sixteen).unwrap();
    doc.paper = None;
    for y in 0..257 {
        for x in [0, 128] {
            let row = doc.active_mut().pixels.row_mut(x, y, 255);
            for (n, c) in row.iter_mut().enumerate() {
                let u = x + n as u32;
                *c = [
                    (u * 251 + y) as u16,
                    (y * 223 + u) as u16,
                    (u * y) as u16,
                    if (u + y).is_multiple_of(13) { 0 } else { 65535 },
                ];
            }
        }
    }
    let mut copy = doc.active_layer().clone();
    copy.id = 2;
    doc.layers.push(copy);
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("gradient.mds");
    write(&path, &doc, &png(), &Context::standalone()).unwrap();
    let data = fs::read(&path).unwrap();
    assert!(u32_at(&data, 24) <= 4);
    let restored = load(&path);
    assert!(std::sync::Arc::ptr_eq(
        restored.layers[0].pixels.tile([0, 0]).unwrap(),
        restored.layers[1].pixels.tile([0, 0]).unwrap()
    ));
    for y in 0..257 {
        for x in [0, 128] {
            assert_eq!(
                restored.active_layer().pixels.row(x, y, 255),
                doc.active_layer().pixels.row(x, y, 255)
            );
        }
    }
}

#[test]
fn wrapped_mask_default_preserves_an_explicit_all_zero_hole() {
    let mut doc = Document::new(256, 3, Depth::Sixteen).unwrap();
    doc.paper = None;
    doc.edit_mask = true;
    doc.active_mut().mask_default = u16::MAX;
    let mut mask = Tiles::default();
    mask.set(
        [0, 0],
        Some(std::sync::Arc::new(mousedraw_canvas::Tile::default())),
    );
    doc.active_mut().mask = Some(mask);
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("mask.mds");
    write(&path, &doc, &png(), &Context::standalone()).unwrap();
    let restored = load(&path);
    let l = restored.active_layer();
    assert_eq!(l.mask_default, u16::MAX);
    assert_eq!(l.mask_weight(0, 0), 0);
    assert_eq!(l.mask_weight(127, 2), 0);
    assert_eq!(l.mask_weight(128, 2), u16::MAX);
    assert_eq!(l.mask.as_ref().unwrap().len(), 1);
}

#[test]
fn margin_geometry_asset_accounting_and_nested_dimensions_are_strict() {
    let mut meta = base();
    meta["assets"] = json!([{"size":5,"parts":[0]}]);
    let color = vec![0, 50, 0, 70, 0];
    let archive = |root: &Value| fixture(root.clone(), &[&[0]], std::slice::from_ref(&color), &[]);
    assert!(open(&archive(&meta), false).is_err());
    meta["margins"] = json!({"0":[{"x":0,"y":0,"w":1,"h":1,"attachment":0}]});
    assert!(open(&archive(&meta), true).is_err());
    meta["margins"]["0"][0]["x"] = json!(-1);
    assert!(open(&archive(&meta), false).is_ok());
    meta["assets"][0]["size"] = json!(6);
    assert!(open(&archive(&meta), false).is_err());

    let nested = archive(&base());
    let mut wrapper = base();
    wrapper["assets"] = json!([{"size":nested.len(),"parts":[1]}]);
    wrapper["cropSource"] = json!({"data":0,"width":1,"height":1});
    let chunks = [color, nested];
    assert!(open(&fixture(wrapper.clone(), &[&[0]], &chunks, &[]), false).is_ok());
    wrapper["cropSource"]["width"] = json!(2);
    assert!(open(&fixture(wrapper, &[&[0]], &chunks, &[]), false).is_err());
}

#[test]
fn cover_inspection_never_claims_payload_integrity() {
    let mut bytes = fixture(base(), &[&[0]], &[vec![0, 1, 2, 3, 4]], &png());
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("cover.mds");
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert_eq!(preview(&path).unwrap(), png());
    assert!(open(&bytes, false).is_err());
    bytes[12] ^= 1;
    fs::write(&path, &bytes).unwrap();
    assert!(preview(&path).is_err());
}

#[test]
fn discontinuous_folder_runs_preserve_bottom_to_top_order() {
    let mut root = base();
    root["layers"] = json!([
        {"id":"a","name":"A","group":"folder","image":0},
        {"id":"b","name":"B","image":1},
        {"id":"c","name":"C","group":"folder","image":2}
    ]);
    root["groups"] = json!([{"id":"folder","name":"F"}]);
    let data = fixture(root, &[&[0], &[0], &[0]], &[vec![0, 0, 0, 0, 0]], &[]);
    let imported = open(&data, false).unwrap();
    assert!(imported.warnings.iter().any(|s| s.contains("不连续")));
    let names: Vec<_> = imported
        .doc
        .layers
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(names, ["A", "F", "B", "C", "F"]);
    assert_ne!(imported.doc.layers[0].parent, imported.doc.layers[3].parent);
}

#[test]
fn missing_extension_or_nonlegacy_metadata_never_silently_disappears() {
    let mut doc = open(&extended(), false).unwrap().doc;
    doc.planes.clear();
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("incomplete.mds");
    let ctx = Context::standalone();
    assert!(write(&path, &doc, &[], &ctx).is_err());
    let mut other = Document::new(1, 1, Depth::Eight).unwrap();
    other.metadata.insert("other.format".into(), "{}".into());
    assert!(write(&path, &other, &[], &ctx).is_err());
    assert!(!path.exists());
}

#[test]
fn cancellation_before_export_leaves_the_folder_empty() {
    use mousedraw_workset::{Priority, Scheduler};
    use std::sync::mpsc::channel;
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("cancelled.mds");
    let pool = Scheduler::new(1, 2, 16 << 20).unwrap();
    let (started, ready) = channel();
    let (resume, wait) = channel();
    let ticket = pool
        .submit(Priority::Save, 1 << 20, move |ctx| {
            started.send(()).unwrap();
            wait.recv().unwrap();
            let doc = Document::new(3, 2, Depth::Eight)?;
            write(&path, &doc, &[], ctx)
        })
        .unwrap();
    ready.recv().unwrap();
    ticket.cancel();
    resume.send(()).unwrap();
    assert!(ticket.join().is_err());
    assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 0);
}

fn extension_samples(doc: &Document) -> Vec<[u16; 4]> {
    let root: Value = serde_json::from_str(&doc.metadata[manifest::ROOT]).unwrap();
    let row: Value = serde_json::from_str(&doc.active_layer().metadata[manifest::ROW]).unwrap();
    [
        &row["filterBase"],
        &row["smart"]["source"],
        &row["filters"][0]["mask"],
        &row["filters"][0]["depthMap"],
        &row["warpSelection"],
        &root["channels"][0]["mask"],
    ]
    .map(|index| {
        let key = manifest::plane_key(count(index).unwrap());
        doc.planes[&key].pixel(0, 0)
    })
    .to_vec()
}

#[test]
fn mds_one_to_two_to_one_keeps_hidden_planes_and_opaque_attachments_bound_to_their_roles() {
    let mut doc = open(&extended(), false).unwrap().doc;
    // Distinct RGB in fully transparent pages makes an accidental reordering
    // or a premature alpha-only empty-page optimization observable.
    for (i, plane) in doc.planes.values_mut().enumerate() {
        plane.row_mut(0, 0, 1)[0] = rgba16([i as u8 + 1, 11, 22, 0]);
    }
    doc.active_mut().visible = false;
    doc.active_mut().pixels.row_mut(0, 0, 1)[0] = rgba16([91, 47, 5, 0]);
    doc.active_mut().mask.as_mut().unwrap().row_mut(0, 0, 1)[0] = rgba16([6, 30, 41, 0]);
    let expected = extension_samples(&doc);
    let ctx = Context::standalone();
    let checkpoint = mousedraw_mds::encode(&doc, 31, &ctx).unwrap();
    let mut current = mousedraw_mds::decode_with_limit(&checkpoint, LIMIT, &ctx).unwrap();
    assert_eq!(current.assets, doc.assets);
    assert_eq!(current.metadata, doc.metadata);
    assert_eq!(current.active_layer().metadata, doc.active_layer().metadata);
    assert_eq!(extension_samples(&current), expected);

    let mut visible = Layer::empty(911, "普通层");
    visible.pixels.row_mut(0, 0, 1)[0] = rgba16([6, 7, 8, 255]);
    current.layers.insert(0, visible);
    let folder = tempdir().unwrap();
    let copy = folder.path().join("copy.mds");
    write(&copy, &current, &[], &ctx).unwrap();
    let restored = load(&copy);
    assert_eq!(restored.assets, doc.assets);
    assert_eq!(
        restored.metadata[assets::PARTS],
        doc.metadata[assets::PARTS]
    );
    assert_eq!(extension_samples(&restored), expected);
    assert_eq!(
        restored.layers[0].pixels.pixel(0, 0),
        rgba16([6, 7, 8, 255])
    );
    let layer = restored.active_layer();
    assert!(!layer.visible);
    assert_eq!(layer.pixels.pixel(0, 0), rgba16([91, 47, 5, 0]));
    assert_eq!(
        layer.mask.as_ref().unwrap().pixel(0, 0),
        rgba16([6, 30, 41, 0])
    );
    let root: Value = serde_json::from_str(&restored.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root["margins"]["1"][0]["attachment"], 1);
    assert_eq!(root["extra"]["future"]["key"], json!([42, "a"]));
}
