//! A pair of independent raster workers, never two user-visible edits.
//! Both own the same immutable baseline. Interleaving whole pages keeps
//! the copy-on-write cost proportional to the actual painted area.
use super::*;

impl Editor {
    /// Opt a raster worker into lossless prefix storage and a bounded
    /// conversion of the remaining raw tiles at pen-up.
    /// This hint expires with the current contact, including cancellation.
    pub fn pack_on_release(&mut self) {
        if let Some(live) = &mut self.live {
            live.pack_stroke = true;
            if live.mask_row.is_none() && live.before.base.selection.is_none()
                && live.restore.is_none() && live.lower.is_none()
                && !live.before.base.active_layer().alpha_lock
            {
                live.pigment = live.stroke.packet_pigment();
            }
        }
    }

    /// Only a wide low-memory writer can opt into sharing RGB pigment
    /// with its preview or using exact constant-color multiply weights.
    /// The raster checks the actual tip, blend and projection before use.
    pub fn pack_large_on_release(&mut self) {
        self.pack_on_release();
        if let Some(live) = &mut self.live { live.compact_wide = live.wide; }
    }

    /// Let the final reader release the plane built by either compact
    /// worker. A hot thread's freed heap may not be usable by its peer,
    /// the history reader or a later single writer. This hint alone
    /// enables neither RGB previews nor Multiply weight tables.
    pub fn return_partition_pages(&mut self) {
        if self.doc.depth == crate::Depth::Sixteen
            && let Some(live) = &mut self.live
            && live.wide && live.pack_stroke && !live.retry
        {
            live.constrained_return = true;
        }
    }

    /// A constrained, single raster worker can share the first dry
    /// bitmap footprint with a delayed reader. Never change a retry or a
    /// contact already in flight. The raster verifies material and geometry.
    pub fn enable_opening_replay(&mut self) {
        if self.doc.depth == crate::Depth::Sixteen
            && let Some(live) = &mut self.live
            && live.compact_wide && !live.retry
        {
            // From 128 existing pages the next history read may have
            // to reconstruct at least a 16 MiB raw plane. Make final
            // pages independently releasable by the last reader, even
            // if the allocator of the raster thread has gone idle.
            live.constrained_return = live.before.pixels.len() >= 128;
            live.stroke.enable_opening_replay();
        }
    }

    /// A low system-memory report may precede address-space exhaustion.
    /// Respect the same eligibility checks as an ordinary opening.
    pub fn enable_budgeted_opening(&mut self) {
        self.enable_opening_replay();
        if let Some(live) = &mut self.live {
            live.stroke.budget_opening_pages();
        }
    }

    /// A compact device with adequate free memory can trade the same
    /// fixed register budget for faster reads of a delayed display.
    pub fn enable_opening_window(&mut self) {
        self.enable_budgeted_opening();
        if let Some(live) = &mut self.live {
            live.stroke.allow_opening_window();
        }
    }

    /// A complete replay after a failed allocation. This hint cannot turn
    /// an incomplete preview into a final stroke or suppress any samples.
    pub fn recover_on_release(&mut self) {
        self.pack_on_release();
        if let Some(live) = &mut self.live { live.retry = true; }
    }

    /// Initial input for the ordered stroke writer, never a file snapshot.
    /// begin() already validated the real layer tree. A local stroke reads
    /// the pre-stroke plane and selection, and returns only the edited plane.
    /// Keep the complete stack when lower layers or a history source are used.
    pub fn raster_source(&self) -> Document {
        let Some(live) = &self.live else { return self.doc.clone(); };
        let d = &live.before.base;
        if live.lower.is_some() || live.restore.is_some() {
            return live.before.document();
        }
        let mut layer = d.active_layer().clone();
        *layer.plane_mut(d.edit_mask) = live.before.pixels.clone();
        layer.parent = None;
        layer.link = None;
        layer.clip = false;
        Document {
            metadata: Default::default(),
            assets: Default::default(),
            planes: Default::default(),
            width: d.width,
            height: d.height,
            dpi: d.dpi,
            depth: d.depth,
            layers: vec![layer],
            active: d.active,
            edit_mask: d.edit_mask,
            selection: d.selection.clone(),
            paper: d.paper,
        }
    }

    pub fn bitmap_workers(doc: &Document, spec: &StrokeSpec) -> Option<(Editor, Editor)> {
        let l = doc.active_layer();
        if doc.edit_mask || l.alpha_lock || l.locked || doc.selection.is_some()
            || spec.tool != Tool::Brush
            || !spec.brush.supports_tile_workers(spec.color)
            || doc.width <= tiles::EDGE && doc.height <= tiles::EDGE {
            return None;
        }
        let make = |odd| {
            let mut worker = Editor::new(doc.clone());
            worker.set_history_limit(0, 1);
            worker.take_change();
            if !worker.begin(spec.clone()) ||
                !worker.live.as_mut()?.stroke.partition_image(tiles::EDGE, odd) {
                return None;
            }
            Some(worker)
        };
        Some((make(false)?, make(true)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_ink::Texture;

    mod source;
    mod materials;
    mod color;
    mod prefixes;
    #[cfg(target_os = "linux")]
    mod pressure;

    #[test]
    fn partition_release_is_only_an_allocation_hint_and_expires_at_cancel() {
        for (depth, size, pack, expected) in [
            (Depth::Sixteen, 4096., true, true), (Depth::Eight, 4096., true, false),
            (Depth::Sixteen, 512., true, false), (Depth::Sixteen, 2048., false, false),
        ] {
            let mut editor = Editor::new(Document::new(258, 149, depth).unwrap());
            let mut spec = wide();
            spec.brush.size = size;
            assert!(editor.begin(spec.clone()));
            if pack { editor.pack_on_release(); }
            editor.return_partition_pages();
            let live = editor.live.as_ref().unwrap();
            assert_eq!(live.constrained_return, expected);
            assert!(!live.compact_wide && !live.retry);
            editor.cancel();
            assert!(editor.begin(spec));
            assert!(!editor.live.as_ref().unwrap().constrained_return);
            editor.cancel();
        }
    }

    #[test]
    fn independent_release_requires_a_large_prior_plane_and_a_tight_sixteen_bit_writer() {
        for (depth, count, size, compact, constrained, expected) in [
            (Depth::Sixteen, 128, 1024., true, true, true),
            (Depth::Sixteen, 127, 1024., true, true, false),
            (Depth::Sixteen, 128, 512., true, true, false),
            (Depth::Eight, 128, 1024., true, true, false),
            (Depth::Sixteen, 128, 1024., false, true, false),
            (Depth::Sixteen, 128, 1024., true, false, false),
        ] {
            let mut doc = Document::new(2048, 1024, depth).unwrap();
            let page = std::sync::Arc::new(crate::Tile::default());
            for n in 0..count {
                doc.active_mut().pixels.set([n % 16, n / 16], Some(page.clone()));
            }
            let mut editor = Editor::new(doc);
            let mut spec = wide();
            spec.brush.size = size;
            assert!(editor.begin(spec));
            if compact { editor.pack_large_on_release(); }
            if constrained { editor.enable_opening_replay(); }
            assert_eq!(editor.live.as_ref().unwrap().constrained_return, expected);
            editor.cancel();
            assert!(!editor.can_undo());
            assert_eq!(editor.doc().current_plane().len(), count as usize);
        }
    }

    #[test]
    fn pigment_prefix_survives_cancel_recolor_and_complete_undo() {
        for depth in [Depth::Eight, Depth::Sixteen] {
            let mut ed = Editor::new(Document::new(273, 183, depth).unwrap());
            let mut spec = wide();
            spec.brush.tip = None;
            spec.brush.stabilization = 0.;
            let down = InkPoint::new(92., 96., 0.83, 0);
            let up = InkPoint::new(194., 73., 0., 9750);
            assert!(ed.begin(spec.clone()));
            ed.pack_on_release();
            assert!(ed.live.as_ref().unwrap().pigment.is_some());
            ed.push(down);
            ed.push(InkPoint::new(122., 93., 0.78, 6000));
            let held = ed.doc().current_plane().clone();
            assert!(held.tile([0,0]).is_some_and(|p| p.buffer_bytes() < tiles::BYTES / 3));
            let first = held.pixel(92,96);
            assert_ne!(first[3], 0);
            ed.cancel();
            assert!(!ed.can_undo() && ed.doc().current_plane().is_empty());
            let mut appearances = Vec::new();
            for color in [spec.color, [5373, 61238, 1212, 65535]] {
                spec.color = color;
                assert!(ed.begin(spec.clone()));
                ed.pack_on_release();
                ed.push(down);
                assert!(ed.end_at(up));
                appearances.push(ed.doc().current_plane().pixel(92,96));
            }
            assert_ne!(appearances[0], appearances[1]);
            assert!(ed.undo());
            assert_eq!(ed.doc().current_plane().pixel(92,96), appearances[0]);
            assert!(ed.undo() && ed.doc().current_plane().is_empty());
            assert!(ed.redo() && ed.redo());
            assert_eq!(ed.doc().current_plane().pixel(92,96), appearances[1]);
            assert_eq!(held.pixel(92,96), first);
        }
    }

    fn wide() -> StrokeSpec {
        let mut brush = Brush::studio_default(Tool::Brush);
        brush.size = 316.;
        brush.opacity = 0.79;
        brush.flow = 0.58;
        brush.spacing = 0.12;
        brush.tip = Texture::colored(65, 39, (0..65*39).map(|i| {
            let v = (i as u16).wrapping_mul(5021);
            [!v, v.rotate_left(3), v, v.rotate_left(11)]
        }).collect());
        assert!(brush.tip.is_some());
        StrokeSpec { brush, tool: Tool::Brush, color: [65535, 2, 23123, 65283], seed: 9123 }
    }

    #[test]
    fn pressure_multiply_preserves_single_packets_revisits_and_real_lift() {
        use mousedraw_ink::{PaintMode, blend::Blend};
        let mut doc = Document::new(295, 199, Depth::Sixteen).unwrap();
        for y in 0..199 {
            for x in (0..295).step_by(128) {
                for (i, p) in doc.active_mut().pixels.row_mut(x, y, 295).iter_mut().enumerate() {
                    let n = (x + i as u32 + 817 * y) as u16;
                    *p = [n, n.rotate_right(5), !n, if i % 9 == 0 { 0 } else { n.wrapping_mul(913) }];
                }
            }
        }
        let compare = |a: &Tiles, b: &Tiles| {
            assert_eq!(a.len(), b.len());
            for (k, p) in a.iter() { assert!(p.same_pixels(b.tile(k).unwrap())); }
        };
        for peak in [false, true] {
            let mut spec = wide();
            spec.brush.paint_mode = PaintMode::Color(Blend::Multiply);
            spec.brush.size = 1024.;
            spec.brush.tip = Texture::new(27, 29, (0..27*29)
                .map(|i| if i % 7 < 3 { 0 } else { (i as u16).wrapping_mul(4897) }).collect());
            spec.brush.stabilization = 0.;
            spec.brush.pressure_opacity = peak;
            spec.brush.angle = 0.43;
            spec.brush.ratio = 0.82;
            let point = |i: u64| InkPoint::new(if i % 3 == 2 { 18. } else { 243. },
                40. + (i % 5) as f32 * 31., 0.51 + (i % 6) as f32 * 0.09, i * 4167);
            let mut ed = Editor::new(doc.clone());
            let mut first = Editor::new(doc.clone());
            assert!(ed.begin(spec.clone()) && first.begin(spec));
            ed.pack_large_on_release();
            let mut start = 0;
            let mut frames = Vec::new();
            for n in [1, 2, 4, 1, 3] {
                let packet: Vec<_> = (start..start+n).map(point).collect();
                for &p in &packet { first.push(p); }
                assert!(ed.try_push_batch_into(&packet, &mut Vec::new()));
                compare(ed.doc().current_plane(), first.doc().current_plane());
                frames.push((ed.doc().current_plane().clone(), first.doc().current_plane().clone()));
                start += n;
            }
            let tail = [point(start), point(start + 1)];
            for &p in &tail { first.push(p); }
            let up = point(start + 2);
            assert!(first.end_at(up));
            assert_eq!(ed.try_end_batch_at(&tail, up, &mut Vec::new()), Some(true));
            compare(ed.doc().current_plane(), first.doc().current_plane());
            assert!(ed.undo());
            compare(ed.doc().current_plane(), doc.current_plane());
            assert!(ed.redo());
            compare(ed.doc().current_plane(), first.doc().current_plane());
            for (held, reference) in &frames { compare(held, reference); }
        }
    }

    #[test]
    fn pressure_lift_uses_the_original_multiply_without_replaying_the_contact() {
        use mousedraw_ink::{PaintMode, blend::Blend};
        let mut doc = Document::new(384, 256, Depth::Sixteen).unwrap();
        for y in 0..256 {
            for x in (0..384).step_by(128) {
                for (j, p) in doc.active_mut().pixels.row_mut(x, y, 384).iter_mut().enumerate() {
                    let n = (x + j as u32 + 389 * y) as u16;
                    *p = [!n, n.rotate_left(5), 47, if n % 11 == 0 { 0 } else { n.wrapping_mul(931) }];
                }
            }
        }
        let mut spec = wide();
        spec.brush.paint_mode = PaintMode::Color(Blend::Multiply);
        spec.brush.size = 1024.;
        spec.brush.tip = Texture::new(33, 39, (0..33*39)
            .map(|v| (v as u16).wrapping_mul(18713)).collect());
        spec.brush.stabilization = 0.;
        let point = |i: u64| InkPoint::new(52. + 54. * i as f32, 95., 0.76, i*4167);
        let mut expected = Editor::new(doc.clone());
        assert!(expected.begin(spec.clone()));
        for i in 0..5 { expected.push(point(i)); }
        assert!(expected.end_at(point(5)));
        let compare = |a: &Tiles, b: &Tiles| {
            assert_eq!(a.len(), b.len());
            for (key, page) in a.iter() { assert!(page.same_pixels(b.tile(key).unwrap())); }
        };
        for prefix in [false, true] {
            let mut ed = Editor::new(doc.clone());
            assert!(ed.begin(spec.clone()));
            ed.pack_large_on_release();
            assert!(ed.live.as_ref().is_some_and(|live| !live.retry && live.compact_wide));
            if prefix { ed.push(point(0)); }
            let visible = ed.doc().current_plane().clone();
            let first = visible.pixel(51, 101);
            let rest: Vec<_> = (u64::from(prefix)..5).map(point).collect();
            assert_eq!(ed.try_end_batch_at(&rest, point(5), &mut Vec::new()), Some(true));
            compare(ed.doc().current_plane(), expected.doc().current_plane());
            assert!(ed.undo());
            compare(ed.doc().current_plane(), doc.current_plane());
            assert!(ed.redo());
            compare(ed.doc().current_plane(), expected.doc().current_plane());
            assert_eq!(visible.pixel(51, 101), first);
        }
    }

    #[test]
    fn checkerboard_image_workers_keep_every_pixel_up_sample_and_independent_undo() {
        for depth in [Depth::Eight, Depth::Sixteen] {
            let mut doc = Document::new(391, 273, depth).unwrap();
            for y in 35..250 {
                let px = [4567, 62621, 143, (y * 119) as u16];
                doc.active_mut().pixels.row_mut(128, y, 391).fill(px);
            }
            let mut spec = wide();
            if depth == Depth::Eight {
                spec.brush.follow_initial = true;
                spec.brush.angle = 0.73;
            }
            let (a,b) = Editor::bitmap_workers(&doc, &spec).unwrap();
            let mut whole = Editor::new(doc.clone());
            whole.take_change();
            assert!(whole.begin(spec));
            let mut workers = [a,b,whole];
            for (i, [x,y,p]) in [[22.,3.,0.6],[103.,135.,0.8],[177.,165.,1.],
                [190.5,103.2,0.42],[313.,73.,0.95],[388.,245.,0.12]].into_iter().enumerate() {
                let pt = InkPoint::new(x,y,p,4185 * i as u64);
                if i == 3 { for e in &mut workers { e.start_segment(); } }
                for e in &mut workers {
                    if i == 5 { assert!(e.end_at(pt)); } else { e.push(pt); }
                }
                for cy in 0..3 {
                    for cx in 0..4 {
                        let key = [cx,cy];
                        let part = ((cx ^ cy) & 1) as usize;
                        let tile = |e: usize| workers[e].doc().current_plane().tile(key).map(|t| t.pixels());
                        let base = doc.current_plane().tile(key).map(|t| t.pixels());
                        assert!(tile(1-part) == base, "write crossed a worker boundary {key:?}");
                        assert!(tile(part) == tile(2), "pixel mismatch on input {i} at {key:?}");
                    }
                }
            }
            assert!(workers[2].undo());
            assert_eq!(workers[2].doc().current_plane().pixel(142,190), doc.current_plane().pixel(142,190));
        }
    }

    #[test]
    fn wet_pickup_smudge_and_mask_edits_cannot_enter_the_split_path() {
        let mut doc = Document::new(388, 255, Depth::Sixteen).unwrap();
        let mut spec = wide();
        assert!(Editor::bitmap_workers(&doc,&spec).is_some());
        spec.brush.wetness = 0.5;
        assert!(Editor::bitmap_workers(&doc,&spec).is_none());
        spec.brush.wetness = 0.;
        spec.tool = Tool::Smudge;
        assert!(Editor::bitmap_workers(&doc,&spec).is_none());
        spec.tool = Tool::Brush;
        doc.active_mut().mask = Some(Tiles::default());
        doc.edit_mask = true;
        assert!(Editor::bitmap_workers(&doc,&spec).is_none());
    }
}
