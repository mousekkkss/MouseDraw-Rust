use super::*;
use std::sync::atomic::{AtomicBool,Ordering};

mod uniform;

const CAP:usize=8<<20;
const HIDDEN:[u16;4]=[37,65_101,15_953,0];

#[test]
fn small_plane_stamp_matches_wire_order_and_weak_pages_across_rebinding() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("stamp.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(768, 768, Depth::Sixteen).unwrap();
    // Scrambled insertion and a partially occupied last row. Lexicographic
    // [x, y] and canonical [y, x] differ for both lookups and rebinding.
    for i in (0..32u32).rev() {
        let x = (5 * i + 1) % 6;
        let y = i / 6;
        doc.active_mut().pixels.row_mut(x * 128, y * 128, 768)[0] =
            [i as u16 + 11, 61009, 357, 0];
    }
    let pixels = doc.current_plane().clone();
    doc.active_mut().mask = Some(pixels.clone());
    doc.planes.insert("extra".into(), pixels);
    let first = checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    let check = |stamp: &Stamp, doc: &Document| {
        let state = &stamp.cache.as_ref().unwrap().planes[&Axis::Pixels(doc.active)];
        let pixels = doc.current_plane();
        assert!(state.token.matches(pixels));
        assert_eq!(state.pages.len(), pixels.len());
        assert_eq!(matches!(&state.pages, PageIndex::Flat(_)), pixels.len() <= 32);
        let mut reader = Reader::open(&path).unwrap();
        let plane = reader.body.layers[0].pixels;
        let records = plane.entries(&mut reader.input, [6, 6], RGBA).unwrap();
        assert_eq!(records.len(), pixels.len());
        for ((coord, page), (position, raw)) in pixels.iter().zip(records) {
            assert_eq!(coord, position);
            let (token, cached) = state.pages.get(&coord).unwrap();
            assert_eq!(token.as_ptr(), Arc::as_ptr(page));
            assert_eq!(*cached, raw);
        }
        assert!(state.pages.get(&[5, 5]).is_none());
    };
    check(&first.stamp, &doc);
    let (mut reopened, base) = load(&path, &ctx).unwrap();
    check(&base, &reopened);
    assert!(reopened.current_plane().same(&reopened.planes["extra"]));
    let before = reopened.clone();
    let untouched = Arc::downgrade(before.current_plane().tile([0, 0]).unwrap());
    reopened.active_mut().pixels.row_mut(256, 384, 768)[0] = HIDDEN;
    assert_ne!(before.current_plane().pixel(256, 384), HIDDEN);
    assert!(reopened.active_layer().mask.as_ref().unwrap().same(before.current_plane()));
    let saved = checkpoint(&path, &reopened, Some(&base), 2, &ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles, 1);
    assert_eq!(saved.stats.shared_tiles, 95);
    check(&saved.stamp, &reopened);
    let packed = compact(&path, &saved.stamp, 2, &ctx).unwrap();
    check(&packed.stamp, &reopened);
    assert_same(&before, &load_version(&path, 1, &ctx).unwrap());
    reopened.active_mut().pixels.row_mut(512, 640, 768)[0] = [9, 6, 31, 174];
    let wide = checkpoint(&path, &reopened, Some(&packed.stamp), 3, &ctx).unwrap();
    assert_eq!(wide.stats.encoded_tiles, 1);
    check(&wide.stamp, &reopened);
    let wide = compact(&path, &wide.stamp, 1, &ctx).unwrap();
    check(&wide.stamp, &reopened);
    reopened.active_mut().pixels.set([1, 5], None);
    let small = checkpoint(&path, &reopened, Some(&wide.stamp), 4, &ctx).unwrap();
    assert_eq!(small.stats.encoded_tiles, 0);
    check(&small.stamp, &reopened);
    assert_same(&reopened, &load(&path, &ctx).unwrap().0);
    drop((before, reopened));
    assert!(untouched.upgrade().is_none());
    assert_eq!(small.stamp.generation, 4);
}

fn repeated()->Document{
    let mut doc=Document::new(16_384,8192,Depth::Sixteen).unwrap();
    let mut row=Tiles::default();
    row.row_mut(0,0,16_384)[0]=HIDDEN;
    row.row_mut(0,1,16_384)[0]=[1,133,50_091,47_901];
    let page=row.tile([0,0]).unwrap().clone();
    for x in 1..128 {row.set([x,0],Some(page.clone()));}
    doc.active_mut().pixels=row;
    doc
}

fn with_originals()->Document{
    let mut d=Document::new(16_384,8192,Depth::Sixteen).unwrap();
    let mut bytes=vec![73u8;block::PART];
    bytes.extend_from_slice(&[7,3,9]);
    let common:Arc<[u8]>=bytes.clone().into();
    for i in 0..12{
        d.assets.insert(format!("photo.{i:02}"),common.clone());
    }
    bytes[block::PART]=27;
    d.assets.insert("variant".into(),bytes.into());
    d
}

#[test]
fn attachment_aliases_share_only_a_complete_sequence_and_detach_on_edit(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("originals.mds");
    let ctx=Context::standalone();
    let d=with_originals();
    let first=checkpoint(&path,&d,None,1,&ctx).unwrap();
    assert_eq!(first.stats.shared_assets,11);
    let mut r=Reader::open(&path).unwrap();
    assert!(r.summary().required_bytes>CAP*3);
    let a=&r.body.assets["photo.00"];
    let b=&r.body.assets["variant"];
    assert_eq!(a.parts[0],b.parts[0]);
    assert_ne!(a.parts[1],b.parts[1]);
    let n=a.len();
    assert_eq!(r.read_asset("photo.01",n*2-1,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(r.read_asset("photo.01",n*2,&ctx).unwrap(),d.assets["photo.01"]);
    assert_eq!(r.document(4<<20,&ctx).err().as_deref(),Some(BUDGET));
    drop(r);
    let (mut loaded,base)=load_with_limit(&path,CAP,&ctx).unwrap();
    assert_same(&d,&loaded);
    assert_eq!(loaded.assets.len(),13);
    assert!(Arc::ptr_eq(&loaded.assets["photo.00"],&loaded.assets["photo.11"]));
    assert!(!Arc::ptr_eq(&loaded.assets["photo.00"],&loaded.assets["variant"]));
    assert!(document_charge(&loaded,CAP,&ctx).unwrap()<3<<20);
    Arc::make_mut(loaded.assets.get_mut("photo.04").unwrap())[block::PART]=66;
    assert_eq!(loaded.assets["photo.00"][block::PART],7);
    let written=checkpoint(&path,&loaded,Some(&base),2,&ctx).unwrap();
    assert_eq!(written.stats.shared_assets,12);
    let restored=load_with_limit(&path,CAP,&ctx).unwrap().0;
    assert_eq!(restored.assets["photo.04"][block::PART],66);
    assert_eq!(restored.assets["variant"][block::PART],27);
    assert_eq!(restored.assets["photo.00"][block::PART],7);
    assert_same(&d,&load_version_with_limit(&path,1,CAP,&ctx).unwrap());
}

#[test]
fn a_bad_tail_does_not_erase_other_sources_or_turn_an_insufficient_budget_into_loss(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("lost-tail.mds");
    let ctx=Context::standalone();
    let d=with_originals();
    checkpoint(&path,&d,None,1,&ctx).unwrap();
    let mut bytes=fs::read(&path).unwrap();
    let offset=Reader::new(Cursor::new(&bytes)).unwrap().body.assets["photo.00"].parts[1].at;
    bytes[offset as usize]^=1;
    fs::write(&path,&bytes).unwrap();
    assert!(load_with_limit(&path,CAP,&ctx).is_err());
    assert_eq!(recover_with_limit(&path,4<<20,&ctx).err().as_deref(),Some(BUDGET));
    let recovery=recover_with_limit(&path,CAP,&ctx).unwrap();
    assert_eq!(recovery.doc.assets.len(),1);
    assert_eq!(recovery.doc.assets["variant"],d.assets["variant"]);
    assert!(recovery.warnings.iter().any(|s|s.contains("photo.00")));
    assert!(recovery.warnings.iter().any(|s|s.contains("photo.11")));
    assert_eq!(fs::read(&path).unwrap(),bytes);
}

#[test]
fn cancelling_during_the_first_attachment_part_aborts_recovery_before_assembly(){
    let ctx=Context::standalone();
    let data=encode_embedded(&with_originals(),CAP,&ctx).unwrap();
    let stop=Arc::new(AtomicBool::new(false));
    let job=Context::from_stop(stop.clone());
    let mut r=Reader::new(Source{bytes:Cursor::new(data),fault:None,stop:Some(stop)}).unwrap();
    r.input.fault=Some(r.body.assets["photo.00"].parts[0].at);
    assert!(r.materialize(CAP,true,&job).is_err());
    assert!(job.cancelled());
}

#[test]
fn shared_16_bit_pages_open_edit_and_recover_under_the_physical_budget(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("shared.mds");
    let ctx=Context::standalone();
    let mut doc=repeated();
    let pixels=doc.active_layer().pixels.clone();
    doc.active_mut().mask=Some(pixels.clone());
    let mut other=Layer::empty(2,"Hidden");
    other.visible=false;
    other.pixels=pixels.clone();
    doc.layers.push(other);
    doc.planes.insert("extra".into(),pixels);
    let initial=checkpoint(&path,&doc,None,1,&ctx).unwrap();
    assert_eq!(initial.stats.encoded_tiles,1);
    assert_eq!(initial.stats.shared_tiles,511);
    assert_eq!(initial.stats.shared_planes,3);
    let mut reader=Reader::open(&path).unwrap();
    assert!(reader.summary().required_bytes>CAP*8);
    let layer=reader.read_layer(doc.active,CAP,&ctx).unwrap();
    assert!(layer.pixels.same(layer.mask.as_ref().unwrap()));
    assert_eq!(layer.pixels.pixel(127*128,0),HIDDEN);
    drop(reader);
    let (mut loaded,stamp)=load_with_limit(&path,CAP,&ctx).unwrap();
    assert!(loaded.layers[0].pixels.same(&loaded.layers[1].pixels));
    assert!(loaded.layers[0].pixels.same(&loaded.planes["extra"]));
    assert!(Arc::ptr_eq(loaded.planes["extra"].tile([0,0]).unwrap(),
        loaded.planes["extra"].tile([127,0]).unwrap()));
    let resident=tile_charge(&loaded,CAP,&ctx).unwrap();
    assert!((512*512..1<<20).contains(&resident));
    assert_same(&doc,&loaded);
    let changed=[47,5,21,659];
    loaded.active_mut().pixels.row_mut(0,0,16_384)[0]=changed;
    assert_eq!(loaded.layers[1].pixels.pixel(0,0),HIDDEN);
    assert_eq!(loaded.active_layer().pixels.pixel(128,0),HIDDEN);
    assert_eq!(loaded.active_layer().mask.as_ref().unwrap().pixel(0,0),HIDDEN);
    assert_eq!(loaded.planes["extra"].pixel(0,0),HIDDEN);
    let saved=checkpoint(&path,&loaded,Some(&stamp),2,&ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles,1);
    assert_same(&doc,&load_version_with_limit(&path,1,CAP,&ctx).unwrap());
    let recovery=recover_with_limit(&path,CAP,&ctx).unwrap();
    assert!(recovery.warnings.is_empty());
    assert_same(&loaded,&recovery.doc);
    assert_same(&loaded,&load_with_limit(&path,CAP,&ctx).unwrap().0);
}

#[test]
fn identical_first_page_is_never_enough_to_reuse_a_changed_plane(){
    let ctx=Context::standalone();
    let mut doc=repeated();
    let mut mask=doc.active_layer().pixels.clone();
    let end=[8,11,29,65_001];
    mask.row_mut(127*128,0,16_384)[0]=end;
    doc.active_mut().mask=Some(mask);
    let embedded=encode_embedded(&doc,CAP,&ctx).unwrap();
    let decoded=decode_with_limit(&embedded,CAP,&ctx).unwrap();
    let layer=decoded.active_layer();
    let mask=layer.mask.as_ref().unwrap();
    assert!(Arc::ptr_eq(layer.pixels.tile([0,0]).unwrap(),mask.tile([0,0]).unwrap()));
    assert!(!layer.pixels.same(mask));
    assert_eq!(layer.pixels.pixel(127*128,0),HIDDEN);
    assert_eq!(mask.pixel(127*128,0),end);
}

#[test]
fn unshared_or_non_pixel_payload_cannot_bypass_limits_even_during_repair(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("growth.mds");
    let ctx=Context::standalone();
    let mut doc=repeated();
    let stamp=checkpoint(&path,&doc,None,1,&ctx).unwrap().stamp;
    for x in 0..72u32 {
        doc.active_mut().pixels.row_mut(128*x,0,16_384)[0][0]=x as u16+800;
    }
    checkpoint(&path,&doc,Some(&stamp),2,&ctx).unwrap();
    let original=fs::read(&path).unwrap();
    assert_eq!(load_with_limit(&path,CAP,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(recover_with_limit(&path,CAP,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(Reader::open(&path).unwrap().read_layer(doc.active,CAP,&ctx).err().as_deref(),Some(BUDGET));
    assert!(tile_charge(&doc,CAP,&ctx).unwrap()>=CAP);
    assert_eq!(fs::read(&path).unwrap(),original);
    assert_eq!(load_version_with_limit(&path,1,CAP,&ctx).unwrap().active_layer().pixels.pixel(0,0),HIDDEN);
    let mut doc=repeated();
    let mut selection=Selection::new(doc.dimensions(),199);
    for y in 0..3 {
        for x in 0..128 {selection.row_mut(x*128,y*128)[0]=31;}
    }
    doc.selection=Some(selection);
    let data=encode_embedded(&doc,CAP,&ctx).unwrap();
    assert_eq!(decode_with_limit(&data,CAP,&ctx).err().as_deref(),Some(BUDGET));
    assert!(tile_charge(&doc,CAP,&ctx).unwrap()>=CAP);
    doc.selection=None;
    doc.assets.insert("attachment".into(),Arc::from(vec![41;5<<20]));
    let data=encode_embedded(&doc,CAP,&ctx).unwrap();
    assert_eq!(decode_with_limit(&data,CAP,&ctx).err().as_deref(),Some(BUDGET));
}

// The source's first index read can be corrupted or cancelled. All later
// reads return valid bytes. No operating system or filesystem races needed.
struct Source {
    bytes:Cursor<Vec<u8>>,
    fault:Option<u64>,
    stop:Option<Arc<AtomicBool>>,
}
impl Seek for Source {
    fn seek(&mut self,from:SeekFrom)->std::io::Result<u64>{self.bytes.seek(from)}
}
impl Read for Source {
    fn read(&mut self,buf:&mut [u8])->std::io::Result<usize>{
        let hit=self.fault==Some(self.bytes.position());
        let n=self.bytes.read(buf)?;
        if hit&&n>0 {
            self.fault=None;
            if let Some(stop)=&self.stop {stop.store(true,Ordering::Release);}else{buf[0]^=1;}
        }
        Ok(n)
    }
}

#[test]
fn late_budget_error_and_cancellation_are_never_downgraded_to_recovery_warnings(){
    let ctx=Context::standalone();
    let mut doc=repeated();
    for i in 0..64 {
        doc.active_mut().pixels.row_mut(i*128,0,16_384)[0][0]=i as u16+300;
    }
    let data=encode_embedded(&doc,CAP,&ctx).unwrap();
    let mut reader=Reader::new(Source{bytes:Cursor::new(data),fault:None,stop:None}).unwrap();
    let offset=reader.body.layers[0].pixels.index.unwrap().at;
    reader.input.fault=Some(offset);
    assert_eq!(reader.materialize(CAP,true,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(reader.input.fault,None);
    let stop=Arc::new(AtomicBool::new(false));
    let job=Context::from_stop(stop.clone());
    reader.input.fault=Some(offset);
    reader.input.stop=Some(stop);
    assert!(reader.materialize(CAP,true,&job).is_err());
    assert!(job.cancelled());
    assert!(tile_charge(&doc,CAP,&job).is_err());
}

#[test]
fn repeated_plane_indexes_still_pay_for_every_logical_reference(){
    let ctx=Context::standalone();
    let doc=repeated();
    let bytes=encode_embedded(&doc,CAP,&ctx).unwrap();
    let mut reader=Reader::new(Cursor::new(bytes)).unwrap();
    let plane=reader.body.layers[0].pixels;
    // Model a fully checked index reused by many different extension
    // entries. The repeated addresses alone may not buy free directories.
    for i in 0..128{reader.body.planes.insert(i.to_string(),plane);}
    assert_eq!(reader.document(CAP,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(reader.materialize(CAP,true,&ctx).err().as_deref(),Some(BUDGET));
    let wider=reader.document(32<<20,&ctx).unwrap();
    assert!(wider.planes["126"].same(&wider.active_layer().pixels));
    assert!(tile_charge(&wider,CAP,&ctx).unwrap()>=CAP);
}
#[test]
fn local_edit_admission_charges_verified_samples_and_keeps_other_readers_strict() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("cold.mds");
    let ctx = Context::standalone();
    let mut doc = repeated();
    let cap = 12 << 20;
    for x in 0..128u32 {
        doc.active_mut().pixels.row_mut(128*x, 0, 16_384)[0][1] = 1001 + x as u16;
    }
    checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    assert_eq!(load_with_limit(&path, cap, &ctx).err().as_deref(), Some(BUDGET));
    let (mut reloaded, base) = load_for_editing(&path, cap, &ctx).unwrap();
    assert_same(&doc, &reloaded);
    let ink = [17, 109, 14_203, 0];
    reloaded.active_mut().pixels.row_mut(48, 0, 16_384)[0] = ink;
    checkpoint(&path, &reloaded, Some(&base), 2, &ctx).unwrap();
    let (again, _) = load_for_editing(&path, cap, &ctx).unwrap();
    assert_same(&reloaded, &again);
    assert_eq!(again.current_plane().pixel(48, 0), ink);
    for (generation, expected) in [(1, &doc), (2, &reloaded)] {
        assert_eq!(load_version_with_limit(&path,generation,cap,&ctx).err().as_deref(), Some(BUDGET));
        assert_same(expected, &load_version_for_editing(&path, generation, cap, &ctx).unwrap());
    }
    let stop = Context::from_stop(Arc::new(AtomicBool::new(true)));
    assert!(load_version_for_editing(&path, 1, cap, &stop).is_err());
    // Single-column variation, including hidden RGB, fits in sparse rows.
    let other = tmp.path().join("raw.mds");
    for x in 0..128u32 {
        for y in 0..128u32 {
            reloaded.active_mut().pixels.row_mut(128*x, y, 16_384)[0] =
                [x as u16, y as u16, 413, 0];
        }
    }
    checkpoint(&other, &reloaded, None, 1, &ctx).unwrap();
    let len = fs::metadata(&other).unwrap().len();
    assert_eq!(load_with_limit(&other,cap,&ctx).err().as_deref(),Some(BUDGET));
    assert_same(&reloaded, &load_for_editing(&other,cap,&ctx).unwrap().0);
    // Keep a negative control with every group populated, every row unique
    // and both color and alpha requiring all sixteen bits.
    let dense = tmp.path().join("dense.mds");
    for y in 0..128u32 {
        for x in 0..128u32 {
            let pixels = reloaded.active_mut().pixels.row_mut(128*x,y,16_384);
            pixels.fill([101+x as u16, 42, 512+y as u16, 57+y as u16]);
        }
    }
    checkpoint(&dense,&reloaded,None,1,&ctx).unwrap();
    assert_eq!(load_for_editing(&dense,cap,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(load_version_for_editing(&dense,1,cap,&ctx).err().as_deref(),Some(BUDGET));
    assert_eq!(fs::metadata(&other).unwrap().len(), len);
    assert_same(&reloaded, &load_for_editing(&dense, 32 << 20, &ctx).unwrap().0);
}

#[test]
fn small_cold_records_survive_local_open_then_shared_mask_copy_and_checkpoint() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("small-pages.mds");
    let ctx = Context::standalone();
    let mut doc = Document::new(16_384, 128, Depth::Sixteen).unwrap();
    let cap = 12 << 20;
    for col in 0..128 {
        let n = 17 + 127 * col as u16;
        for y in 0..128 {
            let line = doc.active_mut().pixels.row_mut(col * 128, y, 16_384);
            if col % 3 != 0 {
                line.fill([n, !n, 3210, n.wrapping_mul(93)]);
            } else {
                for (x, v) in line.iter_mut().enumerate() {
                    let word = n + x as u16 * 3 + (y / 8) as u16;
                    *v = [n, !n, word, if x < 5 { 0 } else { word.wrapping_mul(7) }];
                }
            }
        }
    }
    let original = doc.current_plane().clone();
    doc.active_mut().mask = Some(original.clone());
    checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    assert_eq!(load_with_limit(&path, cap, &ctx).err().as_deref(), Some(BUDGET));
    let (mut live, stamp) = load_for_editing(&path, cap, &ctx).unwrap();
    let frozen = live.current_plane().clone();
    assert!(frozen.same(live.active_layer().mask.as_ref().unwrap()));
    let mut expanded = 0;
    for (key, page) in frozen.iter() {
        assert!(page.same_pixels(original.tile(key).unwrap()));
        if page.buffer_bytes() >= mousedraw_canvas::tiles::BYTES { expanded += 1; }
    }
    assert_eq!(expanded, 0);
    for col in [39, 40, 71, 126, 127] {
        live.active_mut().pixels.row_mut(col * 128 + 1, 67, 16_384)[0] = HIDDEN;
        assert_eq!(live.current_plane().pixel(col * 128 + 1, 67), HIDDEN);
        assert_ne!(frozen.pixel(col * 128 + 1, 67), HIDDEN);
    }
    let next = checkpoint(&path, &live, Some(&stamp), 2, &ctx).unwrap();
    assert_eq!(next.stats.encoded_tiles, 5);
    let (again, _) = load_for_editing(&path, cap, &ctx).unwrap();
    assert_same(&live, &again);
    assert!(frozen.same(live.active_layer().mask.as_ref().unwrap()));
    assert_same(&doc, &load_version(&path, 1, &ctx).unwrap());
}

#[test]
fn partial_stamp_reservations_never_publish_or_classify_as_damage() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("refuse-directory.mds");
    let ctx = Context::standalone();
    let mut doc = repeated();
    let first = checkpoint(&path, &doc, None, 1, &ctx).unwrap();
    let unchanged = fs::read(&path).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 16384)[0] = [77, 83, 109, 7];
    for at in [0, 1, 2] {
        let reject = || crate::page_index::DENY.with(|n| n.set(Some(at)));
        reject();
        assert_eq!(load_for_editing(&path, CAP, &ctx).err().as_deref(), Some(BUDGET));
        reject();
        assert_eq!(recover_with_limit(&path, CAP, &ctx).err().as_deref(), Some(BUDGET));
        reject();
        let msg = checkpoint(&path, &doc, Some(&first.stamp), 2, &ctx).err().unwrap();
        assert!(save_allocation_refused(&msg));
        assert!(!save_allocation_refused(BUDGET));
        assert_eq!(fs::read(&path).unwrap(), unchanged);
        assert!(crate::page_index::DENY.with(|n| n.get().is_none()));
        let (again, stamp) = load_for_editing(&path, CAP, &ctx).unwrap();
        assert_eq!(stamp.generation, 1);
        assert_eq!(again.current_plane().pixel(0, 0), HIDDEN);
    }
    let saved = checkpoint(&path, &doc, Some(&first.stamp), 2, &ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles, 1);
    let (again, stamp) = load_for_editing(&path, CAP, &ctx).unwrap();
    assert_eq!(stamp.generation, 2);
    assert_eq!(again.current_plane().pixel(0, 0), [77, 83, 109, 7]);
    assert_eq!(again.current_plane().pixel(128, 0), HIDDEN);
    assert_eq!(load_version(&path, 1, &ctx).unwrap().current_plane().pixel(0, 0), HIDDEN);
}

#[test]
fn sparse_repairs_search_only_written_stamp_chunks_and_rebind_their_actual_length() {
    let source = repeated();
    let owner = Arc::downgrade(source.current_plane().tile([0,0]).unwrap());
    for count in [0, 1, 32, 33, 55, 56, 57, 112, 127, 175, 319] {
        let mut pages = PageIndex::new(320, BUDGET).unwrap();
        for i in 0..count {
            let record = Block { at: u64::from(i), stored: 8, raw: 131072, codec: 0,
                                 kind: RGBA, digest: [i as u8; 32] };
            pages.append([2 * (i % 32), i / 32], (owner.clone(), record));
        }
        let moved = pages.rebind(|b| Ok(Block { at: b.at + 1, ..*b })).unwrap();
        assert_eq!(moved.len(), count as usize);
        // Add missing neighbours, skip several whole bands and remove
        // all but the last page. Both readers must match exact lookup.
        for stride in [1, 3, 32, 85, 317] {
            let mut next = pages.ordered(640 / stride);
            for i in (0u32..640).step_by(stride) {
                let coord = [i % 64, i / 64];
                assert_eq!(next(&coord).map(|s| s.1), pages.get(&coord).map(|s| s.1));
            }
        }
        for i in 0..320 {
            let pos = [2 * (i % 32), i / 32];
            let expected = (i < count).then_some(u64::from(i));
            assert_eq!(pages.get(&pos).map(|v| v.1.at), expected);
            assert_eq!(moved.get(&pos).map(|v| v.1.at - 1), expected);
            assert!(moved.get(&[pos[0]+1, pos[1]]).is_none());
        }
    }
}
