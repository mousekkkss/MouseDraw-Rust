//! Exercise the real egui submission decision without an adapter. The
//! reference always builds the unbounded stack first, then asks pages().
use super::*;
use crate::{ChannelPages, ChannelSource, LayerMatte, Lut, Navigation, Presentation, cache, gpu};
use egui::Context;
use mousedraw_canvas::{Depth, PIXELS, effect};
use std::{cell::{Cell, RefCell}, time::Instant};

thread_local! {
    static ENTRIES: Cell<usize> = const { Cell::new(0) };
    static EXPECT: RefCell<Option<Scene>> = const { RefCell::new(None) };
    static RESIDENT: RefCell<Option<Resident>> = const { RefCell::new(None) };
}

// One observation per completed or rejected plan, no per-leaf timing hook.
// Benchmark layers never occlude, so total counts all captured leaves.
impl Drop for Planner<'_, '_> {
    fn drop(&mut self) { ENTRIES.set(self.total); }
}

#[derive(Default)]
struct Resident {
    images: cache::OutputCache,
    sources: cache::SourceCache,
    uploads: Vec<(usize, usize)>,
}

pub(crate) fn queued(scene: &Scene) {
    let Some(old) = EXPECT.with_borrow_mut(Option::take) else { return };
    assert_eq!((scene.size, scene.grid, scene.area, scene.level), (old.size, old.grid, old.area, old.level));
    assert_eq!((scene.paper, scene.grouped, scene.matte), (old.paper, old.grouped, old.matte));
    assert_eq!((scene.view.origin, scene.view.dx, scene.view.dy), (old.view.origin, old.view.dx, old.view.dy));
    assert_eq!((scene.budget, scene.focus), (old.budget, old.focus));
    assert!(match (&scene.lut, &old.lut) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    });
    assert_eq!(scene.tiles.len(), old.tiles.len());
    for (a, b) in scene.tiles.iter().zip(&old.tiles) {
        assert_eq!((a.coord, a.grouped, a.leaves.len()), (b.coord, b.grouped, b.leaves.len()));
        for (after, before) in a.leaves.iter().zip(&b.leaves) {
            assert_eq!(after.inline, before.inline);
            assert!(before.identity(b.coord).matches(after));
        }
    }
    RESIDENT.with_borrow_mut(|state| {
        let Some(r) = state else { return };
        let mut update = r.images.update(scene, RAW_PER_PAGE);
        let mut pixels = 0;
        r.sources.prepare(&mut update.dirty, RAW_PER_PAGE, |_, _, area| {
            pixels += area.columns.len() * area.rows.len();
        });
        r.uploads.push((update.dirty.len(), pixels));
    });
}

struct Tables(Option<Arc<ChannelPages>>);
impl ChannelSource for Tables {
    fn pages(&mut self, _: &Layer) -> Option<Arc<ChannelPages>> { self.0.clone() }
}

struct Request {
    corners: [Pos2; 4],
    clip: Rect,
    budget: u64,
    moving: bool,
    focus: Option<Pos2>,
    matte: Option<LayerMatte>,
    lut: Option<Lut>,
    tables: Tables,
}

impl Request {
    fn new(scale: f32, mib: u64) -> Self {
        let w = 8192. * scale;
        Self {
            corners: [Pos2::ZERO, pos2(w, 0.), pos2(w, w), pos2(0., w)],
            clip: Rect::from_min_max(Pos2::ZERO, pos2(2048., 1536.)),
            budget: mib << 20, moving: false, focus: None, matte: None, lut: None, tables: Tables(None),
        }
    }

    fn submit(&mut self, ctx: &Context, doc: &Document, nav: &mut Navigation) -> (bool, usize, u128) {
        let mut accepted = false;
        let mut elapsed = 0;
        ENTRIES.set(0);
        let out = ctx.run(egui::RawInput { screen_rect: Some(self.clip), ..Default::default() }, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(self.clip);
            let start = Instant::now();
            accepted = crate::paint_frame(&painter, doc, self.corners, self.budget, self.focus,
                self.lut.clone(), Presentation {
                    navigation: self.moving.then_some(&mut *nav),
                    matte: self.matte, channels: Some(&mut self.tables),
                });
            elapsed = start.elapsed().as_nanos();
        });
        let submitted = out.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Callback(_))).count();
        (accepted, submitted, elapsed)
    }

    // Compare the exact scheduled scene, not only the boolean decision.
    fn check(&mut self, ctx: &Context, doc: &Document, nav: &mut Navigation) -> (bool, usize) {
        let mut original = Navigation { last: nav.last };
        let mut expected = None;
        let accepted = match Scene::plan_with_channels(doc, self.corners, self.clip, 1.,
            self.moving, Some(&mut self.tables)) {
            Ok(Some(mut scene)) => {
                scene.budget = self.budget;
                scene.lut = self.lut.clone();
                scene.focus = self.focus.map(|p| scene.view.document(p));
                if self.matte.is_some() {
                    scene.area = self.clip.intersect(Rect::from_points(&self.corners).expand(1.));
                    scene.matte = self.matte;
                }
                let fits = if self.moving { original.fit(&mut scene, 1.) } else { gpu::pages(&scene).is_some() };
                if fits { expected = Some(scene); }
                fits
            }
            Ok(None) => self.matte.is_none(),
            Err(()) => false,
        };
        let count = usize::from(expected.is_some());
        EXPECT.with_borrow_mut(|s| *s = expected);
        let (actual, submissions, _) = self.submit(ctx, doc, nav);
        assert_eq!((actual, submissions, nav.last), (accepted, count, original.last));
        assert!(EXPECT.with_borrow(Option::is_none));
        (accepted, count)
    }
}

fn sheet(cols: u32, rows: u32, layers: u64) -> Document {
    let mut doc = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    let mut words = vec![[127, 20119, 48761, 39155]; PIXELS];
    words[0] = [72, 36, 941, 0];
    let page = Arc::new(Tile::from_pixels(words).unwrap());
    for y in 0..rows {
        for x in 0..cols { doc.active_mut().pixels.set([x, y], Some(page.clone())); }
    }
    for id in 2..=layers {
        let mut layer = doc.active_layer().clone();
        layer.id = id;
        layer.opacity = 41122;
        layer.clip = id % 5 == 3;
        doc.layers.push(layer);
    }
    doc
}

#[test]
fn sparse_dense_and_navigation_use_the_same_leaf_words_and_lod_at_the_budget_boundary() {
    let ctx = Context::default();
    let lut: Lut = vec![[133, 513, 19, 0]; crate::proof::CELLS].into();
    for (w, h, scale) in [(1, 1, 1.), (16, 1, 1.), (17, 1, 1.), (16, 12, 1.), (33, 1, 0.125)] {
        let doc = sheet(w, h, 5);
        let mut r = Request::new(scale, 64);
        r.clip.max = pos2(2560., 1600.);
        r.focus = Some(pos2(12., 20.));
        for proof in [None, Some(lut.clone())] {
            r.lut = proof;
            let mut scene = Scene::plan(&doc, r.corners, r.clip, 1., false).unwrap().unwrap();
            assert_eq!(scene.tiles.len(), (w * h) as usize);
            scene.lut = r.lut.clone();
            let (mut lo, mut hi) = (0, 64 << 20);
            while hi - lo > 1 {
                scene.budget = (lo + hi) / 2;
                if gpu::pages(&scene).is_some() { hi = scene.budget; } else { lo = scene.budget; }
            }
            let mut nav = Navigation::default();
            for moving in [false, true, false] {
                r.moving = moving;
                for budget in [lo, hi, hi + 1] {
                    r.budget = budget;
                    let ok = r.check(&ctx, &doc, &mut nav).0;
                    if !moving { assert_eq!(ok, budget >= hi); }
                }
            }
        }
    }
}

#[test]
fn one_opaque_cover_can_retire_a_stack_larger_than_the_input_budget() {
    let ctx = Context::default();
    let mut doc = sheet(3, 3, 128);
    let mut r = Request::new(1., 16);
    let mut nav = Navigation::default();
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
    let mut cover = Layer::empty(129, "cover");
    let page = Arc::new(Tile::from_pixels(vec![[45, 7231, 59, 65535]; PIXELS]).unwrap());
    for x in 0..3 {
        for y in 0..3 { cover.pixels.set([x, y], Some(page.clone())); }
    }
    cover.mask = Some(Tiles::default());
    cover.mask_default = 65535;
    cover.mask_density = 65535;
    cover.mask_enabled = true;
    doc.layers.push(cover);
    r.matte = Some(LayerMatte { fade: 35, touch: false });
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));
    doc.layers[128].mask.as_mut().unwrap().row_mut(0, 0, 8192)[0][3] = 357;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
}

#[test]
fn clipped_subgroups_can_be_far_larger_than_the_final_display_or_disappear() {
    let ctx = Context::default();
    let mut doc = sheet(1, 1, 1);
    let mut parent = None;
    for id in 2..=9 {
        let mut group = Layer::empty(id, "isolated");
        group.group = true;
        group.passthrough = false;
        group.clip = id == 2;
        group.parent = parent;
        parent = Some(id);
        doc.layers.push(group);
    }
    let mut child = sheet(16, 12, 1).active_layer().clone();
    child.id = 10;
    child.parent = parent;
    doc.layers.push(child);
    let mut r = Request::new(1., 16);
    let mut nav = Navigation::default();
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));
    doc.active_mut().pixels = Tiles::default();
    r.budget = 0;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 0));
    r.matte = Some(LayerMatte { fade: 50, touch: true });
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
}

#[test]
fn a_declined_frame_preserves_resident_words_and_later_channel_tables() {
    let mut doc = sheet(1, 1, 1);
    let mut r = Request::new(1., 16);
    let mut nav = Navigation::default();
    let ctx = Context::default();
    RESIDENT.with_borrow_mut(|s| *s = Some(Resident::default()));
    for _ in 0..2 { assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1)); }
    let held = doc.clone();
    doc.active_mut().pixels.row_mut(0, 0, 8192)[0] = [700, 1615, 302, 0];
    r.budget = 0;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
    r.budget = 16 << 20;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));
    assert_eq!(held.active_layer().pixels.pixel(0, 0), [72, 36, 941, 0]);
    let mut a = Layer::empty(2, "table");
    a.metadata.insert(effect::OLD_ROW.into(), r#"{"adjustment":{"id":"bc","values":[-13,16]}}"#.into());
    doc.layers.push(a);
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
    r.tables.0 = Some(Arc::new(std::array::from_fn(|n| {
        Arc::new(Tile::from_pixels(vec![[n as u16 + 71; 4]; PIXELS]).unwrap())
    })));
    for _ in 0..2 { assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1)); }
    let kept = RESIDENT.with_borrow_mut(Option::take).unwrap();
    assert_eq!(kept.uploads, [(1, PIXELS), (0, 0), (1, 1), (1, 4 * PIXELS), (0, 0)]);
}

#[test]
fn navigation_rejects_only_proven_oversized_sources_and_respects_late_replacements() {
    let ctx = Context::default();
    let mut nav = Navigation::default();
    let mut r = Request::new(1., 16);
    r.moving = true;
    let mut doc = sheet(1, 1, 128);
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
    assert_eq!(ENTRIES.get(), 0);
    // No replacement at the top, but hidden clips cannot add source tiles.
    let saved = doc.layers.clone();
    for l in &mut doc.layers[1..] { l.clip = true; }
    doc.layers[1].clip = false;
    doc.layers[1].visible = false;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));
    doc.layers = saved;
    let mut roof = Layer::empty(200, "roof");
    roof.pixels.set([0,0], Some(Arc::new(Tile::from_pixels(vec![[113, 51, 7, 65535]; PIXELS]).unwrap())));
    doc.layers.push(roof);
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));
    // Obscure the replacement using a mask hole. The end-of-plan check
    // still has to see the complete stack and choose the ordinary fallback.
    let last = doc.layers.last_mut().unwrap();
    last.mask = Some(Tiles::default());
    last.mask_enabled = true;
    last.mask_default = 0;
    last.mask_density = u16::MAX;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (false, 0));
    r.budget = 64 << 20;
    assert_eq!(r.check(&ctx, &doc, &mut nav), (true, 1));

    // Packed backgrounds need no source slot. A sparse screen with this
    // many layers must remain on the GPU when every stack fits.
    let mut inline = sheet(1, 1, 128);
    let words = vec![[4, 5, 6, 1]; PIXELS];
    let tile = Arc::new(Tile::compact_samples(&words, true).unwrap());
    assert!(tile.packed_solid().is_some());
    for l in &mut inline.layers[1..] { l.pixels.set([0,0], Some(tile.clone())); }
    r.budget = 16 << 20;
    assert_eq!(r.check(&ctx, &inline, &mut nav), (true, 1));
}

fn process_kib() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let value = |key: &str| status.lines().find(|line| line.starts_with(key))
        .and_then(|line| line.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or_default();
    (value("VmRSS:"), value("VmHWM:"))
}

#[test]
#[ignore = "run each MD_VIEWPORT_CASE in a separate release process, no GPU"]
fn viewport_budget_cost() {
    let input = std::env::var("MD_VIEWPORT_CASE").unwrap_or_else(|_| "16 still".into());
    let (mib, mode) = input.split_once(' ').unwrap();
    let mib = mib.parse::<u64>().unwrap();
    assert!(matches!(mib, 16 | 24 | 64 | 192));
    let (cols, rows, layers, scale) = match mode {
        "still" | "ink" | "nav" => (16, 12, 128, 1.),
        "overview" => (64, 64, 24, 0.25),
        "sparse" => (3, 2, 24, 1.),
        _ => panic!("unknown viewport mode"),
    };
    let mut doc = sheet(cols, rows, layers);
    let ctx = Context::default();
    let mut r = Request::new(scale, mib);
    if mode == "overview" { r.clip.max.y = 2048.; }
    r.moving = mode == "nav";
    let mut nav = Navigation::default();
    let expected = mib >= 64 || mode == "sparse" || (mode == "nav" && mib == 24);
    let start_kib = process_kib().0;
    let mut samples = Vec::with_capacity(41);
    let mut count = None;
    for i in 0..45 {
        let held = if mode == "ink" {
            let old = doc.active_layer().pixels.clone();
            doc.active_mut().pixels.row_mut(128 + i, 210, 8192)[0] = [i as u16 + 300; 4];
            r.focus = Some(pos2(128. + i as f32, 210.));
            Some(old)
        } else { None };
        if r.moving {
            let offset = vec2((i % 11) as f32 - 5., (i % 7) as f32 - 3.);
            r.corners = Request::new(scale, mib).corners.map(|p| p + offset);
        }
        let (ok, jobs, ns) = r.submit(&ctx, &doc, &mut nav);
        assert_eq!((ok, jobs), (expected, usize::from(expected)));
        let entries = ENTRIES.get();
        assert_eq!(*count.get_or_insert(entries), entries);
        if expected { assert_eq!(entries, (cols * rows) as usize * layers as usize); }
        if i >= 4 { samples.push(ns); }
        drop(held);
    }
    let (rss, hwm) = process_kib();
    // Keep the full reference out of the peak and timed measurements.
    assert_eq!(r.check(&ctx, &doc, &mut nav).0, expected);
    samples.sort_unstable();
    println!("viewport_budget mib={mib} mode={mode} layers={layers} tiles={} accepted={} nav_lod={} entries={} samples={} p50_ns={} p95_ns={} start_kib={start_kib} rss_kib={rss} hwm_kib={hwm}",
        cols * rows, u8::from(expected), nav.last.map_or(-1, |n| n as i32), count.unwrap(),
        samples.len(), samples[20], samples[38]);
}
