//! Exercise the local editor budget with a complete 4096 x 4096 tile grid.
//! Synthetic native files only. No external PSD parser is admitted here.
use super::*;
use mousedraw_canvas::{Layer, PIXELS, Tile, Tiles};
use std::sync::Arc;

const CAP: usize = 128 << 20;
const RAW: &str = "psd.channel.0";
const OLD: &str = mousedraw_psd::CHANNELS_KEY;

fn page(i: u32, v: u16) -> [u16; 4] {
    [((i & 255) as u16) * 257, ((i >> 8) as u16) * 257, v * 257, 0]
}

fn prepare(path: &std::path::Path, depth: Depth, ctx: &Context) -> mds::Stamp {
    let mut doc = Document::new(4096, 4096, depth).unwrap();
    let mut rgba = vec![[0; 4]; PIXELS];
    rgba[128] = [514, 23 * 257, 121 * 257, 37 * 257];
    for i in 0..1024 {
        rgba[0] = page(i, 7);
        let tile = Tile::compact_samples(&rgba, true).unwrap();
        doc.active_mut().pixels.set([i % 32, i / 32], Some(Arc::new(tile)));
    }
    let mut mask = Tiles::default();
    mask.row_mut(88, 79, 4096)[0][3] = 201 * 257;
    doc.planes.insert(RAW.into(), mask.clone());
    doc.metadata.insert(OLD.into(), r##"[{"name":"Spot","plane":"psd.channel.0","display":"spot","opacity":0.35,"color":"#204681"}]"##.into());
    for id in 2..=48 {
        let mut l = Layer::empty(id, "Synthetic");
        l.pixels.row_mut(id as u32, 17, 4096)[0] = [257, 514, 0, id as u16 * 257];
        if id % 4 == 0 { l.mask = Some(mask.clone()); }
        doc.layers.push(l);
    }
    let mut data = mousedraw_refine::Project::default();
    let mut bx = mousedraw_refine::Frame::new(BOX_AREA);
    bx.id = "f4k".into();
    data.boxes.push(bx);
    data.write_with_limit(&mut doc, CAP, ctx).unwrap();
    let old = mds::checkpoint(path, &doc, None, 1, ctx).unwrap().stamp;
    doc.active_mut().pixels.row_mut(0, 0, 4096)[0] = page(0, 8);
    mds::checkpoint(path, &doc, Some(&old), 2, ctx).unwrap().stamp
}

fn verify_channels(doc: &Document) -> bool {
    if doc.metadata.contains_key(OLD) {
        assert_eq!(doc.planes[RAW].pixel(88,79)[3], 201 * 257);
        return false;
    }
    let root: serde_json::Value = serde_json::from_str(&doc.metadata["mds1.root"]).unwrap();
    assert_eq!(root["channels"][0]["name"], "Spot");
    let id = root["channels"][0]["mask"].as_u64().unwrap();
    assert_eq!(doc.planes[&format!("mds1.plane.{id}")].pixel(88,79)[3], 201 * 257);
    true
}

#[test]
#[ignore = "complete 4K spot channel, editable frame and version at the 128 MiB editor setting"]
fn local_spot_4k() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = Context::standalone();
    let mut total = 0;
    for (bits, depth) in [(8, Depth::Eight), (16, Depth::Sixteen)] {
        let path = dir.path().join(format!("frame-{bits}.mds"));
        let latest = prepare(&path, depth, &ctx);
        let original = fs::read(&path).unwrap();
        assert!(mds::load_with_limit(&path, CAP, &ctx).is_err());
        assert!(read(path.clone(), ReadMode::Import, CAP, &ctx).is_err());
        for (tag, mode) in [("library", ReadMode::Library), ("resume", ReadMode::Resume), ("version", ReadMode::Version(1))] {
            let start = Instant::now();
            let opened = read(path.clone(), mode, CAP, &ctx).unwrap();
            let elapsed = start.elapsed().as_micros();
            assert_eq!(opened.base.as_ref(), (mode == ReadMode::Library).then_some(&latest));
            let doc = opened.doc;
            assert_eq!(doc.layers.len(), 48);
            assert_eq!(doc.layers.iter().filter(|l| l.mask.is_some()).count(), 12);
            let data = mousedraw_refine::Project::read_with_limit(&doc, CAP, &ctx).unwrap();
            assert_eq!(data.boxes[0].id, "f4k");
            let loaded = verify_channels(&doc);
            let charge = mds::editable_postload_charge(&doc, CAP, &ctx).unwrap();
            assert!(charge < CAP);
            for i in 0..1024 {
                let x = (i % 32) * 128;
                let y = (i / 32) * 128;
                let latest = i == 0 && mode != ReadMode::Version(1);
                assert_eq!(doc.current_plane().pixel(x,y), page(i, if latest { 8 } else { 7 }));
                assert_eq!(doc.current_plane().pixel(x,y+1), [514, 23 * 257, 121 * 257, 37 * 257]);
            }
            println!("local_spot {bits} {tag} {} {elapsed} {charge}", u8::from(loaded));
            total += usize::from(loaded);
        }
        assert!(fs::read(&path).unwrap() == original);
    }
    assert_eq!(total, 6);
}
