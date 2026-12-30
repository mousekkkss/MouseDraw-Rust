use super::*;
use std::sync::atomic::{AtomicBool,Ordering};

const CAP:usize=8<<20;
const HIDDEN:[u16;4]=[37,65_101,15_953,0];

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
