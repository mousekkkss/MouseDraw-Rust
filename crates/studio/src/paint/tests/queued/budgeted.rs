//! Observe the exact init packet without running a raster worker or probing RAM.
use super::*;
use crate::Event;
use mousedraw_ink::Texture;

fn writer(single: bool, compact: bool) -> (Paint, Receiver<Batch>) {
    let (tx, inbox) = sync_channel(2);
    let (_reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.set_workload(false, single, compact);
    (paint, inbox)
}

fn rgb() -> StrokeSpec {
    StrokeSpec {
        brush: Brush {
            size: 4096., opacity: 0.76, stabilization: 0.,
            tip: Texture::colored(2, 2, vec![
                [13, 21, 55, 0], [0, 733, 4777, 32767], [65535, 0, 8, 1], [302, 8, 210, 65535],
            ]),
            ..Brush::studio_default(Tool::Brush)
        },
        tool: Tool::Brush, color: [109, 745, 912, 65535], seed: 37,
    }
}

#[test]
fn budgeted_opening_observes_memory_events_between_frames_without_changing_workers() {
    for mobile in [false, true] {
        let mut desk = crate::desk::Desk::new(Default::default(), mobile, None);
        desk.editor = Editor::new(Document::new(64, 32, Depth::Sixteen).unwrap());
        let (paint, inbox) = writer(true, true);
        desk.paint = paint;
        // No resource poll or thermal callback between a report and a new down.
        let frame = desk.frame_count;
        for (total_mib, available_mib, low, expected) in [
            (8192, 191, false, Opening::Budgeted),
            (8192, 192, false, Opening::Off),
            (8192, 0, false, Opening::Budgeted),
            (0, 0, true, Opening::Off),
            (8192, 256, true, Opening::Budgeted),
            (8192, 257, true, Opening::Off),
            (8192, 0, true, Opening::Budgeted),
            (32768, 2048, true, Opening::Off),
            (512, 225, false, Opening::Off),
        ] {
            desk.event(Event::MemoryBudget { available_mib, total_mib, low });
            assert!(desk.paint.start(&mut desk.editor, rgb(), InkPoint::new(7., 6., 0.8, 100)));
            let batch = inbox.try_recv().unwrap();
            assert_eq!(batch.opening, expected, "{mobile} {total_mib} {available_mib} {low}");
            assert!(batch.compact && !batch.parallel && !batch.retry && batch.init.is_some());
            assert!(!desk.paint.shared_opening && !desk.paint.trails[0].initial_constrained);
            desk.paint.cancel(&mut desk.editor);
            assert_eq!(inbox.try_recv().unwrap().opening, Opening::Off);
        }
        assert_eq!(desk.frame_count, frame);
    }
}

#[test]
fn budgeted_opening_keeps_ordinary_and_shared_paths_for_other_materials_and_targets() {
    let doc = Document::new(64, 32, Depth::Sixteen).unwrap();
    let first = |doc: Document, spec: StrokeSpec, single, compact, shared, history| {
        let (mut paint, inbox) = writer(single, compact);
        let budget = (160, if shared { 512 } else { 8192 }, false);
        paint.opening_budget(Some(budget));
        paint.observe_opening_pressure(budget.0, budget.1, budget.2);
        let mut ui = Editor::new(doc);
        let down = InkPoint::new(6., 7., 0.6, 99);
        if history {
            let source = HistoryInk::plain(Tiles::default(), ui.doc().dimensions());
            assert!(paint.start_history(&mut ui, spec, down, source));
        } else {
            assert!(paint.start(&mut ui, spec, down));
        }
        let batch = inbox.try_recv().unwrap();
        assert_eq!((batch.parallel, batch.compact), (!single, compact));
        batch.opening
    };
    for shared in [false, true] {
        let unchanged = if shared { Opening::Shared } else { Opening::Off };
        let serial = |d, s| first(d, s, true, true, shared, false);
        assert_eq!(serial(doc.clone(), rgb()), Opening::Budgeted);
        assert_eq!(first(doc.clone(), rgb(), false, true, shared, false), Opening::Off);
        assert_eq!(first(doc.clone(), rgb(), true, false, shared, false), Opening::Off);
        assert_eq!(first(doc.clone(), rgb(), true, true, shared, true), unchanged);
        assert_eq!(serial(Document::new(64, 32, Depth::Eight).unwrap(), rgb()), unchanged);
        for size in [1024., 2048., 4095.] {
            let mut smaller = rgb();
            smaller.brush.size = size;
            assert_eq!(serial(doc.clone(), smaller), unchanged);
        }
        let mut mono = rgb();
        mono.brush.tip = Texture::new(2, 2, vec![65535, 0, 3, 14]);
        assert_eq!(serial(doc.clone(), mono), unchanged);
        let mut clear = rgb();
        clear.brush.paint_mode = mousedraw_ink::PaintMode::Clear;
        assert_eq!(serial(doc.clone(), clear), unchanged);
        let mut masked = doc.clone();
        masked.active_mut().mask = Some(Tiles::default());
        assert_eq!(serial(masked.clone(), rgb()), unchanged);
        masked.edit_mask = true;
        assert_eq!(serial(masked, rgb()), unchanged);
        let mut locked = doc.clone();
        locked.active_mut().alpha_lock = true;
        assert_eq!(serial(locked, rgb()), unchanged);
        let mut selected = doc.clone();
        selected.selection = Some(mousedraw_canvas::Selection::rectangle([64, 32], [3, 5], [15, 9]));
        assert_eq!(serial(selected, rgb()), unchanged);
    }
}

#[test]
fn budgeted_opening_never_reconfigures_a_motion_or_a_retry() {
    for initial in [160, 512] {
        let (mut paint, inbox) = writer(true, true);
        let mut ui = Editor::new(Document::new(64, 32, Depth::Sixteen).unwrap());
        let down = InkPoint::new(17., 10., 0.63, 100);
        let motion = InkPoint::new(29., 9., 0.81, 4300);
        let up = InkPoint::new(31., 8., 0., 8600);
        paint.observe_opening_pressure(initial, 8192, false);
        assert!(paint.start(&mut ui, rgb(), down));
        paint.observe_opening_pressure(if initial == 160 { 512 } else { 160 }, 8192, false);
        let start = inbox.try_recv().unwrap();
        assert_eq!(start.opening, if initial == 160 { Opening::Budgeted } else { Opening::Off });
        paint.point(&mut ui, motion);
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        assert!(next.init.is_none() && next.opening == Opening::Off && !next.end);
        paint.observe_opening_pressure(0, 8192, true);
        paint.allocation_refused(&mut ui);
        assert_eq!(inbox.try_recv().unwrap().opening, Opening::Off);
        paint.release_at(&mut ui, up, Instant::now());
        let retry = inbox.try_recv().unwrap();
        assert!(retry.retry && retry.end && retry.init.is_some());
        assert_eq!(retry.opening, Opening::Off);
        assert_eq!(retry.points, [down, motion]);
        assert_eq!(retry.up, Some(up));
    }
}

#[test]
fn only_a_second_wide_colour_material_changes_ownership_and_only_at_down() {
    use mousedraw_canvas::{PIXELS, Tile};
    let tile = Arc::new(Tile::from_pixels(vec![[1, 2, 0, 19]; PIXELS]).unwrap());
    for (pages, total, size, paper, expected) in [
        (511, 512, 4096., true, false), (512, 512, 4096., true, true),
        (512, 1024, 4096., true, false), (512, 512, 2048., true, false),
        (512, 512, 4096., false, false),
    ] {
        let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
        for i in 0..pages {
            doc.active_mut().pixels.set([i % 32, i / 32], Some(tile.clone()));
        }
        let mut ui = Editor::new(doc);
        let mut spec = rgb();
        spec.brush.size = size;
        spec.brush.texture = Texture::new(2, 2, vec![42, 91, 716, 150]);
        spec.brush.texture_strength = 0.7;
        spec.brush.paper = paper.then_some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
        let (mut paint, inbox) = writer(false, true);
        paint.opening_budget(Some((352, total, false)));
        assert!(paint.start(&mut ui, spec, InkPoint::new(91., 21., 0.75, 1)));
        let first = inbox.try_recv().unwrap();
        assert_eq!(!first.parallel, expected, "{pages} {total} {size} {paper}");
        assert_eq!(first.opening == Opening::Shared, expected);
        assert!(paint.parallel);
        paint.opening_budget(Some((800, 4096, false)));
        paint.point(&mut ui, InkPoint::new(130., 42., 0.31, 4167));
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        assert!(next.init.is_none());
        assert_eq!(!next.parallel, expected);
        assert_eq!(next.opening, Opening::Off);
    }
}

#[test]
fn single_writer_on_one_gib_requires_a_large_existing_colour_plane_and_low_headroom() {
    use mousedraw_canvas::{PIXELS, Tile};
    let tile = Arc::new(Tile::from_pixels(vec![[928, 416, 39, 75]; PIXELS]).unwrap());
    for (pages, total, free, expected) in [
        (767, 1024, 460, false), (768, 1024, 460, true),
        (768, 1024, 512, true), (768, 1024, 513, false), (768, 1024, 682, false),
        (768, 513, 257, false), (768, 513, 256, true),
        (768, 1025, 460, false), (768, 4096, 460, false),
        (768, 0, 0, false),
    ] {
        let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
        for i in 0..pages {
            doc.active_mut().pixels.set([i % 32, i / 32], Some(tile.clone()));
        }
        let mut ui = Editor::new(doc);
        let mut spec = rgb();
        spec.brush.texture = Texture::new(2, 2, vec![42, 91, 716, 150]);
        spec.brush.texture_strength = 0.7;
        spec.brush.paper = Some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
        let (mut paint, inbox) = writer(false, true);
        paint.opening_budget(Some((free, total, false)));
        assert!(paint.start(&mut ui, spec, InkPoint::new(91., 21., 0.75, 1)));
        let down = inbox.try_recv().unwrap();
        assert_eq!(!down.parallel, expected, "{pages} {total} {free}");
        assert_eq!(down.opening == Opening::Shared, expected);
        assert_eq!(paint.trails[0].initial_constrained, expected);
        // A wide plane may start a previous undo write without changing
        // the split used for this pen. Include high free-memory reports.
        assert_eq!(paint.wide_compact_writer(&ui, total),
            (513..=1024).contains(&total) && pages >= 768);
        assert!(paint.parallel && !paint.shared_opening);
        paint.opening_budget(Some((3000, 4096, false)));
        paint.point(&mut ui, InkPoint::new(130., 42., 0.31, 4167));
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        assert!(next.init.is_none());
        assert_eq!(!next.parallel, expected);
        assert_eq!(next.opening, Opening::Off);
    }
}

#[test]
fn only_the_fixed_single_color_multiply_can_share_a_large_plane() {
    use mousedraw_canvas::{PIXELS, Tile};
    use mousedraw_ink::{PaintMode, blend::Blend};
    let tile = Arc::new(Tile::from_pixels(vec![[1301, 3102, 19, 117]; PIXELS]).unwrap());
    let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
    for i in 0..511 {
        doc.active_mut().pixels.set([i % 32, i / 32], Some(tile.clone()));
    }
    let mut spec = rgb();
    spec.brush.tip = Texture::new(3, 1, vec![1, 21995, 60321]);
    spec.brush.texture = Texture::new(2, 2, vec![0, 617, 61412, 389]);
    spec.brush.texture_strength = 0.78;
    spec.brush.paint_mode = PaintMode::Color(Blend::Multiply);
    assert!(!compact_coat(&doc, &spec));
    doc.active_mut().pixels.set([31, 15], Some(tile));
    assert!(compact_coat(&doc, &spec));
    let mut variant = spec.clone();
    variant.brush.paint_mode = PaintMode::Color(Blend::Screen);
    assert!(!compact_coat(&doc, &variant));
    variant = spec.clone();
    variant.brush.tip = rgb().brush.tip;
    assert!(!compact_coat(&doc, &variant));
    variant = spec.clone();
    variant.brush.paper = Some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
    assert!(!compact_coat(&doc, &variant));
    doc.active_mut().alpha_lock = true;
    assert!(!compact_coat(&doc, &spec));
    doc.active_mut().alpha_lock = false;
    repeated_multiply_hint(&doc, &spec);
    assert!(!partition_weights(&doc, &spec));
    let mut large = doc.clone();
    let raw = doc.current_plane().tile([0, 0]).unwrap().clone();
    for i in 512..768 {
        large.active_mut().pixels.set([i % 32, i / 32], Some(raw.clone()));
    }
    assert!(partition_weights(&large, &spec));
    let mut other = spec.clone();
    other.brush.paint_mode = PaintMode::Color(Blend::Screen);
    assert!(!partition_weights(&large, &other));
    let ink: Vec<_> = (0..PIXELS).map(|i| [111, 3, 31, i as u16]).collect();
    let alpha = Arc::new(Tile::compact_mapped_samples(&ink).unwrap());
    for i in 0..257 {
        large.active_mut().pixels.set([i % 32, i / 32], Some(alpha.clone()));
        if i >= 255 { assert_eq!(partition_weights(&large, &spec), i == 255); }
    }
    assert!(alpha.contiguous_pixels().is_none());
    for (budget, single) in [(512, true), (1024, false), (8192, false)] {
        let mut ui = Editor::new(doc.clone());
        let (mut paint, inbox) = writer(false, true);
        paint.opening_budget(Some((352, budget, false)));
        assert!(paint.start(&mut ui, spec.clone(), InkPoint::new(91., 21., 0.75, 1)));
        let first = inbox.try_recv().unwrap();
        assert_eq!(!first.parallel, single);
        assert_eq!(first.opening == Opening::Shared, single);
        assert!(paint.parallel);
        paint.opening_budget(Some((4500, 8192, false)));
        paint.point(&mut ui, InkPoint::new(130., 42., 0.31, 4167));
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        assert_eq!(!next.parallel, single);
        assert!(next.init.is_none() && next.opening == Opening::Off);
    }
}

// Inject just the receipt so no raster, time or memory probes influence
// the scheduling assertions. Only a matching committed directory qualifies.
fn repeated_multiply_hint(doc: &Document, spec: &StrokeSpec) {
    for case in ["same", "edited", "other", "retry", "low", "empty", "rgb"] {
        let mut ui = Editor::new(Document::new(4096, 4096, Depth::Sixteen).unwrap());
        let (mut p, rx) = writer(false, true);
        p.opening_budget(Some((352, 512, false)));
        let down = InkPoint::new(13., 37., 0.87, 1);
        assert!(p.start(&mut ui, spec.clone(), down));
        assert!(rx.try_recv().unwrap().parallel);
        assert!(!p.trails[0].initial_compact_serial);
        if case == "retry" { p.trails[0].retry = true; }
        let previous = Editor::new(doc.clone());
        p.complete(&previous, case != "empty");
        drop(previous);
        let mut target = doc.clone();
        if case == "edited" { target.active_mut().pixels.row_mut(1, 7, 4096)[0][0] ^= 1; }
        if case == "other" {
            let mut copy = Tiles::default();
            for (key, entry) in target.current_plane().iter() { copy.set(key, Some(entry.clone())); }
            target.active_mut().pixels = copy;
        }
        if case == "low" { p.observe_opening_pressure(120, 512, false); }
        let mut next = spec.clone();
        if case == "rgb" {
            next.brush.tip = rgb().brush.tip;
            next.brush.paint_mode = Default::default();
            next.brush.paper = Some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
        }
        let mut edit = Editor::new(target);
        assert!(p.start(&mut edit, next, down));
        assert_eq!(rx.try_recv().unwrap().parallel, case == "same", "{case}");
    }
}

#[test]
fn restrict_the_opening_of_a_large_retained_plane_at_the_lowest_tiers() {
    use mousedraw_canvas::{PIXELS, Tile};
    let tile = Arc::new(Tile::from_pixels(vec![[314, 1, 19, 0]; PIXELS]).unwrap());
    for (pages, memory, free, expected) in [
        (767, 512, 341, Opening::Shared), (768, 512, 341, Opening::Budgeted),
        (900, 512, 341, Opening::Budgeted), (900, 1024, 341, Opening::Shared),
        (900, 2048, 341, Opening::Off), (900, 4096, 341, Opening::Off),
        (768, 1024, 192, Opening::Budgeted), (768, 1024, 193, Opening::Shared),
        (900, 1024, 225, Opening::Budgeted), (900, 1024, 226, Opening::Shared),
        (1024, 1024, 256, Opening::Budgeted), (1024, 1024, 257, Opening::Shared),
    ] {
        let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
        for i in 0..pages { doc.active_mut().pixels.set([i % 32, i / 32], Some(tile.clone())); }
        let mut spec = rgb();
        spec.brush.texture = Texture::new(2, 2, vec![42, 91, 716, 150]);
        spec.brush.texture_strength = 0.7;
        spec.brush.paper = Some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
        let (mut paint, inbox) = writer(false, true);
        paint.opening_budget(Some((free, memory, false)));
        let mut ui = Editor::new(doc);
        assert!(paint.start(&mut ui, spec, InkPoint::new(2001., 2072., 0.8, 101)));
        let down = inbox.try_recv().unwrap();
        assert_eq!(down.opening, expected);
        assert_eq!(down.parallel, memory >= 2048);
        assert!(down.compact && !down.retry);
    }
}

#[test]
fn byte_target_shares_standard_color_only_without_reassigning_the_writer() {
    use mousedraw_canvas::Tile;
    let tile = Arc::new(Tile::default());
    for (single, pages, total, free, paper, expected) in [
        (true, 767, 1024, 384, true, Opening::Off),
        (true, 768, 1024, 384, true, Opening::Shared),
        (false, 768, 1024, 384, true, Opening::Off),
        (true, 768, 1024, 512, true, Opening::Shared),
        (true, 768, 1024, 513, true, Opening::Off),
        (true, 768, 1024, 384, false, Opening::Off),
        (true, 768, 2048, 384, true, Opening::Off),
    ] {
        let mut doc = Document::new(4096, 4096, Depth::Eight).unwrap();
        for i in 0..pages { doc.active_mut().pixels.set([i % 32, i / 32], Some(tile.clone())); }
        let mut spec = rgb();
        if paper {
            spec.brush.texture = Texture::new(2, 2, vec![42, 91, 716, 150]);
            spec.brush.texture_strength = 0.7;
            spec.brush.paper = Some(mousedraw_ink::Paper { depth: 0.61, stretch: 1.25 });
        }
        let (mut paint, inbox) = writer(single, true);
        paint.opening_budget(Some((free, total, false)));
        let mut ui = Editor::new(doc);
        assert!(paint.start(&mut ui, spec, InkPoint::new(2001., 2072., 0.8, 101)));
        let down = inbox.try_recv().unwrap();
        assert_eq!(down.opening, expected, "{single}/{pages}/{total}/{free}/{paper}");
        assert_eq!(down.parallel, !single);
        assert!(!down.return_partitions && !down.retry && !paint.trails[0].initial_constrained);
        paint.point(&mut ui, InkPoint::new(2018., 2059., 0.9, 4125));
        paint.dispatch(&ui);
        let next = inbox.try_recv().unwrap();
        assert!(next.init.is_none() && next.opening == Opening::Off);
    }
}
