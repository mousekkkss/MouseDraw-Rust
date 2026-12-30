//! Inspect the actual old-reader directory as well as the native round trip.
use super::*;
use crate::paper::{HIDDEN, TITLE};
use mousedraw_canvas::{Color, Editor};
use mousedraw_mds as mds;

fn exported(d: &Document) -> (Value, Document) {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("copy.mds");
    write(&path, d, &png(), &Context::standalone()).unwrap();
    let bytes = fs::read(&path).unwrap();
    let offset = 48 + u32_at(&bytes, 20);
    let root = serde_json::from_slice(&bytes[offset..offset + u32_at(&bytes, 16)]).unwrap();
    (root, load(&path))
}

fn check_sheet(d: &Document, visible: bool, title: Option<&str>, color: Color) {
    let (head, read) = exported(d);
    let row = &head["layers"][0];
    assert_eq!(head["layers"].as_array().unwrap().len(), 2);
    assert_eq!(row["name"], title.unwrap_or("纸张"));
    assert_eq!(row["visible"], visible);
    assert_eq!(row["background"], true);
    assert_eq!(row["locked"], true);
    assert_eq!(row["blend"], "source-over");
    assert_eq!(row["image"], 0);
    assert_eq!(row["opacity"], 1);
    assert_ne!(row["id"], head["active"]);
    assert_eq!(read.layers.len(), 1);
    assert_eq!(read.active, d.active);
    assert_eq!(read.depth, d.depth);
    assert_eq!(read.paper, visible.then_some(color));
    assert_eq!(read.metadata.get(TITLE).map(|s| s.as_ref()), title);
    let hidden = read.metadata.get(HIDDEN).map(|v| serde_json::from_str::<Color>(v).unwrap());
    assert_eq!(hidden, (!visible).then_some(color));
    assert_eq!(read.active_layer().pixels.pixel(0, 0), d.active_layer().pixels.pixel(0, 0));
}

#[test]
fn renamed_paper_preserves_visibility_and_both_bytes_across_old_and_new_history() {
    let ctx = Context::standalone();
    for (depth, color) in [
        (Depth::Eight, rgba16([18, 52, 86, 255])),
        (Depth::Sixteen, [0x1213, 0x3435, 0x5657, 65535]),
    ] {
        let mut doc = Document::new(261, 3, depth).unwrap();
        doc.paper = Some(color);
        doc.active_mut().pixels.row_mut(0, 0, 261)[0] = rgba16([9, 27, 13, 0]);
        doc.metadata.insert(TITLE.into(), "浅青".into());
        let (head, opened) = exported(&doc);
        assert_eq!(head["layers"][0]["paperColor"], "#123456");
        check_sheet(&opened, true, Some("浅青"), color);
        let mut editor = Editor::new(opened);
        let tmp = tempdir().unwrap();
        let history = tmp.path().join("native.mds");
        let a = mds::checkpoint(&history, editor.doc(), None, 1, &ctx).unwrap();
        editor.edit("隐藏并改名", |d| {
            let p = d.paper.take().unwrap();
            d.metadata.insert(TITLE.into(), "墨色试纸".into());
            d.metadata.insert(HIDDEN.into(), json!(p).to_string().into());
            Ok(())
        }).unwrap();
        let b = mds::checkpoint(&history, editor.doc(), Some(&a.stamp), 2, &ctx).unwrap();
        assert!(editor.undo());
        check_sheet(editor.doc(), true, Some("浅青"), color);
        assert!(editor.redo());
        check_sheet(editor.doc(), false, Some("墨色试纸"), color);
        for (stamp, visible, name) in [(&a.stamp, true, "浅青"), (&b.stamp, false, "墨色试纸")] {
            let old = mds::load_version_with_limit(&history, stamp.generation, LIMIT, &ctx).unwrap();
            check_sheet(&old, visible, Some(name), color);
        }
    }
}

#[test]
fn a_transparent_canvas_is_not_an_invisible_sheet_or_a_locked_layer_of_the_same_name() {
    let mut doc = Document::new(1, 1, Depth::Sixteen).unwrap();
    doc.paper = None;
    let (root, transparent) = exported(&doc);
    assert_eq!(root["layers"].as_array().unwrap().len(), 1);
    assert!(transparent.paper.is_none() && !transparent.metadata.contains_key(HIDDEN));
    let color = [9, 255, 514, 0];
    doc.metadata.insert(HIDDEN.into(), json!(color).to_string().into());
    check_sheet(&doc, false, None, color);
    doc.metadata.insert(TITLE.into(), "纸张".into());
    check_sheet(&doc, false, Some("纸张"), color);
    for name in ["背景", "纸张"] {
        let mut regular = transparent.clone();
        regular.active_mut().name = name.into();
        regular.active_mut().locked = true;
        let (head, copy) = exported(&regular);
        assert_eq!(head["layers"][0]["background"], false);
        assert_eq!(head["layers"].as_array().unwrap().len(), 1);
        assert!(copy.paper.is_none() && !copy.metadata.contains_key(HIDDEN));
        assert!(copy.active_layer().pixels.is_empty());
    }
}

fn legacy(row: Value, pixel: [u8; 4], referenced: bool) -> Document {
    let mut root = base();
    root["layers"] = json!([row, {"id": "a", "name": "Ink", "image": 1}]);
    if referenced {
        root["extra"] = json!({"artboards":[{"layerIds":["rust-paper"]}]});
    }
    let mut solid = vec![0];
    solid.extend_from_slice(&pixel);
    let bytes = fixture(root, &[&[0], &[1]], &[solid, vec![0, 9, 13, 21, 255]], &[]);
    open(&bytes, false).unwrap().doc
}

#[test]
fn older_named_backgrounds_keep_real_pixels_and_explicit_opt_out() {
    let pixel = [12, 34, 56, 255];
    for name in ["背景", "纸张"] {
        let row = json!({"id":"old", "image":0, "name":name, "locked":true,
            "blend":"source-over", "opacity":1, "visible":false});
        let d = legacy(row.clone(), pixel, false);
        assert!(d.paper.is_none() && !d.layers[0].visible);
        let raw: Value = serde_json::from_str(&d.layers[0].metadata[manifest::ROW]).unwrap();
        assert_eq!(raw["background"], true);
        let (header, reloaded) = exported(&d);
        assert_eq!(header["layers"][0]["background"], true);
        assert_eq!(reloaded.layers[0].pixels.pixel(0, 0), rgba16(pixel));
        for (key, value) in [("background", json!(false)), ("opacity", json!(0.25)), ("locked", json!(false))] {
            let mut changed = row.clone();
            changed[key] = value;
            let d = legacy(changed, pixel, false);
            let raw: Value = serde_json::from_str(&d.layers[0].metadata[manifest::ROW]).unwrap();
            assert_ne!(raw["background"], true);
        }
    }
}

#[test]
fn changes_to_the_paper_record_never_discard_artwork_or_references() {
    let pixel = [12, 34, 56, 255];
    let row = json!({
        "id":"rust-paper", "name":"测试底", "blend":"source-over", "locked":true,
        "visible":false, "image":0, "background":true, "opacity":1, "paperColor":"#0c2238",
        "mouseDrawRustV1":{"virtualPaperV1":{"visible":false,"title":"测试底","color":rgba16(pixel)}}
    });
    let unchanged = legacy(row.clone(), pixel, false);
    assert_eq!(unchanged.layers.len(), 1);
    assert!(unchanged.metadata.contains_key(HIDDEN));
    for mode in 0..7 {
        let mut data = pixel;
        let mut changed = row.clone();
        match mode {
            0 => changed["name"] = json!("重新命名"),
            1 => changed["visible"] = json!(true),
            2 => changed["future"] = json!({"keep":3}),
            3 => changed["paperColor"] = json!("#000000"),
            4 => changed[manifest::STATE]["virtualPaperV1"]["future"] = json!([1, 2, 3]),
            5 => data = [2, 8, 13, 0],
            _ => {}
        }
        let d = legacy(changed.clone(), data, mode == 6);
        let (head, next) = exported(&d);
        for actual in [&d, &next] {
            assert!(actual.paper.is_none() && !actual.metadata.contains_key(HIDDEN));
            assert_eq!(actual.layers.len(), 2);
            assert_eq!(actual.layers[0].pixels.pixel(0, 0), rgba16(data));
            assert_eq!(actual.layers[0].visible, mode == 1);
        }
        assert_eq!(head["layers"][0]["name"], changed["name"]);
        assert_eq!(head["layers"][0]["future"], changed["future"]);
        assert_eq!(head["layers"][0][manifest::STATE]["virtualPaperV1"],
            changed[manifest::STATE]["virtualPaperV1"]);
        if mode == 6 {
            assert_eq!(head["extra"]["artboards"][0]["layerIds"][0], head["layers"][0]["id"]);
        }
    }
}

#[test]
fn changing_only_the_last_16_bit_channel_on_a_partial_page_prevents_collapse() {
    let mut root = base();
    root["width"] = json!(257);
    root["depth"] = json!(16);
    root["layers"] = json!([
        {"id":"rust-paper","name":"纸张","blend":"source-over","opacity":1,
            "image":0,"visible":true,"locked":true,"background":true,
            "mouseDrawRustV1":{"paper":[65535,65535,65535,65535]}},
        {"id":"a","name":"Ink","image":1}
    ]);
    // Two high-byte grids followed by the corresponding low-byte grids.
    let bytes = fixture(root, &[&[0, 0], &[1, 1], &[0, 2], &[1, 1]], &[
        vec![0, 255, 255, 255, 255], vec![0, 0, 0, 0, 0], vec![0, 255, 255, 255, 254]
    ], &[]);
    let d = open(&bytes, false).unwrap().doc;
    let (_, copy) = exported(&d);
    for actual in [&d, &copy] {
        assert!(actual.paper.is_none());
        assert_eq!(actual.layers.len(), 2);
        assert_eq!(actual.layers[0].pixels.pixel(255, 0), [65535; 4]);
        assert_eq!(actual.layers[0].pixels.pixel(256, 0), [65535, 65535, 65535, 65534]);
    }
}

#[test]
fn conflicting_or_unknown_paper_extensions_stop_publication() {
    let tmp = tempdir().unwrap();
    let file = tmp.path().join("unwritten.mds");
    let mut d = Document::new(1, 1, Depth::Eight).unwrap();
    for (has_paper, key, value) in [
        (true, HIDDEN, "[0,0,0,65535]"),
        (true, TITLE, "bad\nname"),
        (true, "mousedraw.paper.unknown", "42"),
        (false, HIDDEN, "[0,0,0]"),
        (false, HIDDEN, "[1,0,0,65535]"),
        (false, TITLE, "孤立名称"),
    ] {
        d.paper = has_paper.then_some([65535;4]);
        d.metadata.clear();
        d.metadata.insert(key.into(), value.into());
        let original = d.metadata.clone();
        assert!(write(&file, &d, &png(), &Context::standalone()).is_err());
        assert_eq!(d.metadata, original);
        assert!(!file.exists());
    }
}
