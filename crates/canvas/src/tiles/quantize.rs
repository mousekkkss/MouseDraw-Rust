//! Final 8-bit conversion, after the last stroke and before publishing history.
use super::*;

#[inline]
pub(super) fn quantize(pixels: &mut [Color]) {
    // For t=256*h+l, floor(t/257) is h when l>=h and h-1 otherwise.
    // Subtracting h before shifting gives exactly that borrow. Saturating
    // at 65535 retains the last bin. This includes RGB below zero alpha.
    for channel in pixels.as_flattened_mut() {
        let t = channel.saturating_add(128);
        let q = (t - (t >> 8)) >> 8;
        *channel = q | (q << 8);
    }
}

impl Tiles {
    /// Seal only completed full bands. Iteration may still visit the
    /// next band, so never include an incomplete edge or a live prefix.
    pub(crate) fn seal_byte_band(
        &mut self, cy: u32, size: Coord, dirty: &BTreeSet<Coord>,
    ) {
        if dirty.len() < 48 || (cy + 1) * EDGE > size[1] { return; }
        let Some(band) = Arc::make_mut(&mut self.0).get_mut(&cy) else { return; };
        for (&cx, page) in band.iter_mut() {
            if (cx + 1) * EDGE <= size[0] && dirty.contains(&[cx, cy])
                && let Some(converted) = page.quantized_prefix()
            {
                *page = Arc::new(converted);
            }
        }
    }

    /// Return whether an invalidated page was withdrawn before final conversion.
    /// Unlike checking for empty pages after pruning, this distinguishes a
    /// rewind from a newly painted value equal to the mask's default.
    #[cfg(test)]
    pub(crate) fn quantize_eight(&mut self, size: Coord, dirty: &BTreeSet<Coord>) -> bool {
        self.quantize_visible::<false>(size, dirty).unwrap()
    }
    #[cfg(test)]
    pub(crate) fn quantize_compact(&mut self, size: Coord, dirty: &BTreeSet<Coord>) -> bool {
        self.quantize_visible::<true>(size, dirty).unwrap()
    }
    pub(crate) fn quantize_visible<const COMPACT: bool>(&mut self, [width, height]: Coord, dirty: &BTreeSet<Coord>) -> Option<bool> {
        if dirty.is_empty() {return Some(false);}
        // A large final pass can hand the old allocation back per page.
        // On compact devices use the same lossless byte conversion even
        // when no outstanding display reader forces a copy. Small changes
        // can continue to round in place.
        let wide = COMPACT && dirty.len() >= 48;
        let mut withdrawn=false;
        let bands=Arc::make_mut(&mut self.0);
        for &[cx,cy] in dirty {
            let w = width.saturating_sub(cx * EDGE).min(EDGE) as usize;
            let h = height.saturating_sub(cy * EDGE).min(EDGE) as usize;
            if w==0 || h==0 {continue;}
            // Acquire the writable page once, including any copy necessary
            // to protect the visible prefix or a compact history snapshot.
            // A provisional print may have been rewound when its direction
            // became known. Keep its invalidation, never allocate a missing
            // page. A missing mask reads the layer default, not transparent.
            let Some(band)=bands.get_mut(&cy) else {withdrawn=true;continue;};
            let Some(tile)=band.get_mut(&cx) else {withdrawn=true;continue;};
            if wide && tile.stored_rgba8() { continue; }
            if COMPACT && w == SIDE && h == SIDE && (wide || Arc::strong_count(tile) > 1)
                && let Some(converted) = tile.quantized_prefix()
            {
                *tile = Arc::new(converted);
                continue;
            }
            if let Some(converted) = tile.quantized_ink(w, h) {
                *tile = Arc::new(converted);
                continue;
            }
            if !Tile::prepare_raw(tile, false) {
                Tile::finish_strips(tile, w, h)?;
                continue;
            }
            let page=Arc::get_mut(tile)?.writable();
            let visible=&mut page[..h*SIDE];
            if w==SIDE {
                quantize(visible);
            } else {
                for row in visible.chunks_exact_mut(SIDE) {quantize(&mut row[..w]);}
            }
        }
        Some(withdrawn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{rgba16, rgba8};
    use std::time::Instant;

    fn reference(pixels:&mut Tiles, size:Coord, dirty:&BTreeSet<Coord>) {
        for &[cx, cy] in dirty {
            let width=(size[0]-cx*EDGE).min(EDGE);
            for y in cy*EDGE..((cy+1)*EDGE).min(size[1]) {
                for c in pixels.row_mut(cx*EDGE,y,size[0]).iter_mut().take(width as usize) {
                    *c=rgba16(rgba8(*c));
                }
            }
        }
    }

    fn identical(a:&Tiles,b:&Tiles) {
        assert_eq!(a.len(),b.len());
        for (key,tile) in a.iter() {
            assert!(b.tile(key).is_some_and(|t| t.read_pixels()==tile.read_pixels()), "different tile {key:?}");
        }
    }

    #[test]
    fn completed_bands_keep_the_visible_snapshot_and_leave_edges_unrounded() {
        let mut plane = Tiles::default();
        let mut touched = BTreeSet::new();
        let size = [30 * EDGE - 1, 3 * EDGE - 17];
        for y in 0..3 {
            for x in 0..30 {
                let k = [x, y];
                let input = (0..SIDE*SIDE).map(|i| {
                    let v = (i as u16).wrapping_mul(7103);
                    [v, !v, v.rotate_left(7), if i % 3 == 0 { 0 } else { v }]
                }).collect();
                plane.set(k, Some(Arc::new(Tile::from_pixels(input).unwrap())));
                if k != [4, 1] { touched.insert(k); }
            }
        }
        let held = plane.clone();
        let mut oracle = plane.clone();
        reference(&mut oracle, size, &touched);
        plane.seal_byte_band(1, size, &touched);
        plane.seal_byte_band(2, size, &touched);
        for (key, page) in plane.iter() {
            let source = held.tile(key).unwrap();
            if key[1] == 1 && key[0] < 29 && touched.contains(&key) {
                assert!(page.buffer_bytes() < 65*1024);
                assert!(page.same_pixels(oracle.tile(key).unwrap()));
                assert!(!page.same_pixels(source));
            } else {
                assert!(Arc::ptr_eq(page, source));
            }
        }
        let sealed = plane.tile([5,1]).unwrap().clone();
        assert!(!plane.quantize_compact(size,&touched));
        assert!(Arc::ptr_eq(plane.tile([5,1]).unwrap(), &sealed));
        identical(&plane,&oracle);
    }

    #[test]
    fn every_word_rounds_exactly_once_even_under_zero_alpha() {
        let mut data:Vec<Color>=(0..PIXELS).map(|i|std::array::from_fn(|k|(4*i+k) as u16)).collect();
        let source=data.clone();
        quantize(&mut data);
        assert_eq!(data.len()*4,65536);
        for (&original,&pixel) in source.iter().zip(&data) {
            assert_eq!(pixel,rgba16(rgba8(original)), "input {original:?}");
        }
        let mut hidden=[[9111,65533,128,0],[129,384,385,0],[9732,133,2179,127]];
        let expected=hidden.map(|x|rgba16(rgba8(x)));
        quantize(&mut hidden);
        quantize(&mut hidden);
        assert_eq!(hidden,expected);
    }

    fn page(index:u16,flat:bool)->Tile {
        let data=(0..PIXELS).map(|i|{
            let n=if flat {i % (SIDE*5)} else {i};
            let n=(n as u16).wrapping_mul(39989).wrapping_add(index);
            [n, !n, n.rotate_left(5), if n % 7==0 {0} else {n.rotate_right(7)}]
        }).collect();
        let raw=Tile::from_pixels(data).unwrap();
        if flat {raw.compact_rows().unwrap()} else {raw}
    }

    #[test]
    fn sparse_partial_pages_preserve_invisible_strips_and_published_snapshots() {
        let mut original=Tiles::default();
        for (i,key) in [[0,0],[1,0],[0,1],[1,1],[2,1]].into_iter().enumerate() {
            original.set(key,Some(Arc::new(page(i as u16,i%2==1))));
        }
        let mut after=original.clone();
        let size=[EDGE*3-7,EDGE+13];
        let keys=BTreeSet::from([[0,0],[1,0],[0,1],[2,1]]);
        assert!(!after.quantize_eight(size,&BTreeSet::new()));
        assert!(after.same(&original));
        let original_id=original.token();
        let packed=original.tile([1,0]).unwrap().buffer_bytes();
        assert!(packed<BYTES);
        assert!(!after.quantize_eight(size,&keys));
        assert!(!original_id.matches(&after));
        assert!(Arc::ptr_eq(original.tile([1,1]).unwrap(),after.tile([1,1]).unwrap()));
        assert_eq!(original.tile([1,0]).unwrap().buffer_bytes(),packed);
        assert!(after.tile([2,0]).is_none());
        let mut expected=original.clone();
        reference(&mut expected,size,&keys);
        identical(&after,&expected);
        for (i,key) in [[0,0],[1,0],[0,1],[1,1],[2,1]].into_iter().enumerate() {
            assert!(original.tile(key).unwrap().read_pixels()==page(i as u16,i%2==1).read_pixels());
        }
    }

    #[test]
    fn opening_direction_replay_keeps_withdrawn_mask_pages_implicit() {
        use crate::{Brush,Change,Depth,Document,Editor,InkPoint,StrokeSpec,Tool};

        for depth in [Depth::Eight,Depth::Sixteen] {
            for blank in [u16::MAX,0,88*257] {
                let mut doc=Document::new(2*EDGE,EDGE,depth).unwrap();
                let layer=doc.active_mut();
                layer.mask=Some(Tiles::default());
                layer.mask_default=blank;
                let ink=if blank==0 {u16::MAX} else {0};
                layer.pixels.row_mut(192,35,2*EDGE)[0]=[8139,63227,219,56123];
                let original=layer.pixels.clone();
                doc.edit_mask=true;
                let mut editor=Editor::new(doc);
                let spec=StrokeSpec{
                    tool:Tool::Brush, seed:19, color:[ink,ink,ink,65535],
                    brush:Brush {size:48., ratio:0.25, pressure_size:false, follow_initial:true,
                        hardness:1., spacing:0.08, opacity:0.79, ..Default::default()}
                };
                assert!(editor.begin(spec));
                editor.take_change();
                editor.push(InkPoint::new(116.5,35.5,1.,1100));
                assert_ne!(editor.doc().active_layer().mask_weight(130,35),blank);
                let published=editor.doc().current_plane().clone();
                editor.take_change();
                editor.push(InkPoint::new(116.5,71.5,1.,6100));
                assert!(matches!(editor.take_change(),Change::Tiles(keys) if keys.contains(&[1,0])));
                assert!(editor.doc().current_plane().tile([1,0]).is_none());
                assert_eq!(editor.doc().active_layer().mask_weight(130,35),blank);
                assert!(editor.end_at(InkPoint::new(116.5,86.5,1.,9300)));
                let check=|editor:&Editor|{
                    let layer=editor.doc().active_layer();
                    assert!(layer.pixels.same(&original));
                    assert_eq!(layer.mask_default,blank);
                    assert_eq!(layer.mask_weight(130,35),blank);
                    assert_eq!(layer.mask_weight(192,35),blank);
                    assert_ne!(layer.mask_weight(116,56),blank);
                    assert!(layer.mask.as_ref().unwrap().tile([1,0]).is_none());
                };
                check(&editor);
                assert!(published.tile([1,0]).is_some());
                assert!(editor.undo());
                assert!(!editor.can_undo());
                assert!(editor.doc().current_plane().is_empty());
                assert_eq!(editor.doc().active_layer().mask_weight(116,56),blank);
                assert!(editor.redo());
                check(&editor);
            }
        }
    }

    #[test]
    fn replay_end_matches_standard_release_empty_cancel_and_batched_finish() {
        use crate::{Brush,Depth,Document,Editor,InkPoint,StrokeSpec,Tool};
        for depth in [Depth::Eight,Depth::Sixteen] {
            let doc=Document::new(201,81,depth).unwrap();
            let spec=StrokeSpec{
                tool:Tool::Brush,seed:97,color:[137,3665,60113,65535],
                brush:Brush{size:159.,opacity:0.79,flow:0.23,hardness:0.53,
                    spacing:0.18, pressure_size:true, ..Default::default()}
            };
            let points:Vec<_>=(0..7).map(|i|InkPoint::new(39.5+16.*i as f32,40.5,
                0.3+i as f32*0.07,300+i*1500)).collect();
            let up=InkPoint::new(163.5,45.5,0.07,12900);
            for release in [None,Some(up)] {
                let mut replay=Editor::new(doc.clone());
                let mut ordinary=Editor::new(doc.clone());
                assert_eq!(replay.end_replay(release),(false,true));
                assert!(replay.begin(spec.clone()));
                assert!(ordinary.begin(spec.clone()));
                for &p in &points {replay.push(p);ordinary.push(p);}
                assert_eq!(replay.end_replay(release),(true,true));
                assert!(match release {Some(p)=>ordinary.end_at(p),None=>ordinary.end()});
                identical(replay.doc().current_plane(),ordinary.doc().current_plane());
                assert!(replay.undo());
                assert!(!replay.can_undo() && replay.doc().current_plane().is_empty());
                assert!(replay.redo());
                identical(replay.doc().current_plane(),ordinary.doc().current_plane());
                if let Some(up)=release {
                    let mut batch=Editor::new(doc.clone());
                    let mut dabs=Vec::new();
                    assert!(batch.begin(spec.clone()));
                    batch.push(points[0]);
                    assert_eq!(batch.try_end_batch_at(&points[1..3],up,&mut dabs),None);
                    assert!(batch.drawing());
                    assert_eq!(batch.try_end_batch_at(&points[1..],up,&mut dabs),Some(true));
                    identical(replay.doc().current_plane(),batch.doc().current_plane());
                    assert!(batch.undo() && !batch.can_undo());
                }
                let mut cancelled=Editor::new(doc.clone());
                assert!(cancelled.begin(spec.clone()));
                cancelled.push(points[0]);
                cancelled.cancel();
                assert_eq!(cancelled.end_replay(release),(false,true));
                assert!(!cancelled.can_undo() && cancelled.doc().current_plane().is_empty());
            }
        }
    }

    #[test]
    fn conversion_reports_missing_page_and_missing_band_before_pruning() {
        let mut tiles=Tiles::default();
        tiles.row_mut(0,0,EDGE*2)[0]=[0,0,0,65534];
        let size=[EDGE*2,EDGE*2];
        assert!(!tiles.quantize_eight(size,&BTreeSet::from([[0,0]])));
        assert_eq!(tiles.pixel(0,0),[0,0,0,65535]);
        assert!(tiles.quantize_eight(size,&BTreeSet::from([[1,0]])));
        assert!(tiles.quantize_eight(size,&BTreeSet::from([[0,1]])));
        assert_eq!(tiles.len(),1);
    }

    #[test]
    #[ignore="paired release conversion of dirty pages; no raster or screen timing"]
    fn paired_quantize_delivery() {
        for size in [[EDGE,EDGE],[9*EDGE-27,6*EDGE-11]] {
            let mut source=Tiles::default();
            for y in 0..size[1].div_ceil(EDGE) {
                for x in 0..size[0].div_ceil(EDGE) {
                    let id=(x+13*y) as u16;
                    source.set([x,y],Some(Arc::new(page(id,false))));
                }
            }
            let keys=source.iter().map(|(k,_)|k).collect::<BTreeSet<_>>();
            let mut expected=source.clone();
            reference(&mut expected,size,&keys);
            for shared in [false,true] {
                let mut times=[Vec::new(),Vec::new()];
                for cycle in 0..24 {
                    for step in 0..2 {
                        let i=(step+cycle)%2;
                        let mut pixels=if shared {
                            source.clone()
                        } else {
                            let mut result=Tiles::default();
                            for (key,tile) in source.iter() {
                                result.set(key,Some(Arc::new(tile.as_ref().clone())));
                            }
                            result
                        };
                        let start=Instant::now();
                        if i==0 {reference(&mut pixels,size,&keys);}
                        else {pixels.quantize_eight(size,&keys);}
                        let ns=start.elapsed().as_nanos();
                        identical(&pixels,&expected);
                        if cycle>=3 {times[i].push(ns);}
                    }
                }
                let [mut old,mut new]=times;
                old.sort_unstable();
                new.sort_unstable();
                println!("measurement quantize depth=Eight pages={} shared={shared} width={} height={} repetitions=21 reference_p50_ns={} optimized_p50_ns={} reference_p95_ns={} optimized_p95_ns={}",
                    keys.len(),size[0],size[1],old[10],new[10],old[19],new[19]);
            }
        }
    }
}
