use super::*;
use crate::Selection;
use std::time::Instant;

fn local(tool: Tool) -> StrokeSpec {
    let mut brush = Brush::studio_default(tool);
    brush.size = 21.;
    brush.sample_lower = false;
    brush.stabilization = 0.;
    StrokeSpec { brush, tool, color: [57701, 3342, 5124, 65535], seed: 217 }
}

fn layers(depth: Depth) -> Document {
    let mut doc = Document::new(201, 43, depth).unwrap();
    doc.layers.push(Layer::empty(2, "paper"));
    doc.layers.push(Layer::empty(3, "folder"));
    doc.layers[2].group = true;
    doc.active = 2;
    doc.dpi = 417.;
    let layer = doc.active_mut();
    layer.link = Some(1);
    layer.parent = Some(3);
    layer.clip = true;
    layer.mask = Some(Tiles::default());
    layer.mask_default = 15934;
    layer.mask_density = 52391;
    layer.metadata.insert("note".into(), "{}".into());
    for y in 0..43 {
        for x in [0, 128] {
            for (i, c) in layer.pixels.row_mut(x, y, 201).iter_mut().enumerate() {
                *c = [1440, (y * 1209) as u16, (i * 500) as u16, 35511];
            }
        }
    }
    doc.layers[0].pixels.row_mut(8, 19, 201).fill([2567, 324, 12345, 65535]);
    doc.metadata.insert("title".into(), "test".into());
    doc.assets.insert("ink".into(), vec![7, 2].into());
    doc.planes.insert("backup".into(), doc.active_layer().pixels.clone());
    let mut selection = Selection::new(doc.dimensions(), 41770);
    selection.row_mut(122, 17).fill(0);
    doc.selection = Some(selection);
    doc.validate().unwrap();
    doc
}

fn check_plane(a: &Document, b: &Document) {
    assert_eq!(a.edit_mask, b.edit_mask);
    for key in [[0,0], [1,0]] {
        assert!(a.current_plane().tile(key).map(|p| p.pixels())
            == b.current_plane().tile(key).map(|p| p.pixels()), "page {key:?}");
    }
}

#[test]
fn worker_changes_only_the_target_and_keeps_the_full_undo_and_save_source() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for (tool, mask, lock) in [
            (Tool::Brush, false, true),
            (Tool::Brush, true, false),
            (Tool::Eraser, false, false),
            (Tool::Smudge, false, false),
        ] {
            let mut d = layers(depth);
            d.edit_mask = mask;
            d.active_mut().alpha_lock = lock;
            let mut spec = local(tool);
            if tool == Tool::Brush && !mask { spec.brush.wetness = 0.57; }
            let mut host = Editor::new(d.clone());
            assert!(host.begin(spec.clone()));
            let small = host.raster_source();
            small.validate().unwrap();
            assert_eq!(small.layers.len(), 1);
            assert!(small.planes.is_empty() && small.assets.is_empty() && small.metadata.is_empty());
            assert!(small.selection.as_ref().unwrap().same(d.selection.as_ref().unwrap()));
            assert_eq!(small.dpi, d.dpi);
            let mut worker = Editor::new(small);
            let mut full = Editor::new(d.clone());
            assert!(full.begin(spec.clone()) && worker.begin(spec));
            worker.take_change();
            for (i, x) in [8., 92., 129., 172.].into_iter().enumerate() {
                let sample = InkPoint::new(x, 17.5, 0.81, i as u64 * 17005);
                let sealed = if i == 3 {
                    let changed = worker.end_at(sample);
                    assert_eq!(full.end_at(sample), changed);
                    assert!(changed);
                    Some(changed)
                } else {
                    worker.push(sample);
                    full.push(sample);
                    None
                };
                check_plane(worker.doc(), full.doc());
                host.raster_update(worker.doc().current_plane().clone(), worker.take_change(), sealed);
                check_plane(host.doc(), full.doc());
                if sealed.is_none() {
                    let save = host.snapshot().1;
                    assert_eq!(save.layers.len(), 3);
                    assert!(save.current_plane().same(d.current_plane()));
                    assert!(host.raster_source().current_plane().same(d.current_plane()));
                }
            }
            let active = host.doc().active_layer();
            assert_eq!(active.parent, Some(3));
            assert_eq!(active.link, Some(1));
            assert!(active.clip);
            assert_eq!(host.doc().metadata, d.metadata);
            assert_eq!(host.doc().assets, d.assets);
            assert!(host.doc().planes["backup"].same(&d.planes["backup"]));
            assert!(host.undo());
            assert!(host.doc().current_plane().same(d.current_plane()));
            assert!(host.redo());
            check_plane(host.doc(), full.doc());
        }
    }
}

#[test]
fn lower_layers_and_history_keep_full_input_and_a_locked_parent_still_blocks_paint() {
    let mut d = layers(Depth::Sixteen);
    let mut editor = Editor::new(d.clone());
    let mut spec = local(Tool::Smudge);
    spec.brush.sample_lower = true;
    assert!(editor.begin(spec.clone()));
    assert_eq!(editor.raster_source().layers.len(), 3);
    editor.cancel();
    assert!(editor.begin_history(local(Tool::Brush),
        HistoryInk::plain(d.current_plane().clone(), d.dimensions())));
    assert!(editor.raster_source().planes.contains_key("backup"));
    editor.cancel();
    d.layers[2].locked = true;
    let mut editor = Editor::new(d);
    assert!(!editor.begin(spec));
    assert_eq!(editor.raster_source().layers.len(), 3);
}

#[test]
#[ignore = "release-only hosted worker input comparison"]
fn synthetic_descriptors_worker_snapshot() {
    for n in [1, 120, crate::MAX_LAYERS] {
        let mut d = Document::new(16384, 16384, Depth::Sixteen).unwrap();
        d.layers.clear();
        for id in 1..=n as u64 {
            let mut layer = Layer::empty(id, format!("Test layer {id}"));
            layer.metadata.insert("legacy".into(), format!("{{\"id\":{id}}}").into());
            if id % 23 == 0 {
                layer.pixels.row_mut(0, 0, d.width).fill([1025; 4]);
                d.planes.insert(format!("channel-{id}"), layer.pixels.clone());
                d.assets.insert(format!("asset-{id}"), vec![15; 64].into());
            }
            d.layers.push(layer);
        }
        d.active = n as u64;
        d.validate().unwrap();
        let mut e = Editor::new(d);
        assert!(e.begin(local(Tool::Brush)));
        let mut samples = [Vec::with_capacity(200), Vec::with_capacity(200)];
        for i in 0..200 {
            for full in [i % 2 == 0, i % 2 != 0] {
                let start = Instant::now();
                let input = std::hint::black_box(if full { e.snapshot().1 } else { e.raster_source() });
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(input.active, n as u64);
                assert_eq!(input.layers.len(), if full { n } else { 1 });
                samples[usize::from(!full)].push(elapsed);
            }
        }
        for s in &mut samples { s.sort_unstable(); }
        let [before, after] = samples;
        println!(
            "measurement worker_snapshot layers={n} pairs=200 old_p50_ns={} old_p95_ns={} new_p50_ns={} new_p95_ns={}",
            before[99], before[189], after[99], after[189]
        );
    }
}
