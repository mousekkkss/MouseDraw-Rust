//! Every fixture is synthetic. No project, brush or machine-specific data.
use super::*;
use crate::block::{self,RGBA,START,STRIDE};
use mousedraw_canvas::{Blend,Depth,Layer,Selection,Tiles};
use std::{fs::{self,OpenOptions},io::{Cursor,Read,Seek,SeekFrom,Write},path::Path};
use tempfile::tempdir;

fn scene()->Document {
    let mut d=Document::new(257,129,Depth::Sixteen).unwrap();
    d.dpi=321.125;
    d.paper=Some([17,33,511,45901]);
    d.metadata.insert("test".into(),Arc::from(r#" { "raw" : 0.00010 } "#));
    d.assets.insert("odd/name".into(),Arc::from([0u8,2,0,3,4]));
    d.assets.insert("empty".into(),Arc::from([]));
    let mut g=Layer::empty(2,"组");
    g.group=true;
    g.passthrough=true;
    g.expanded=false;
    g.opacity=57033;
    g.mask=Some(Tiles::default());
    g.mask_default=47555;
    g.mask_density=53551;
    g.mask_linked=false;
    let child=d.active_mut();
    child.pixels.row_mut(0,0,257)[0]=[123,411,1,0];
    child.pixels.row_mut(128,0,257)[0]=[123,411,1,0];
    child.pixels.row_mut(256,128,257)[0]=[123,411,65281,65535];
    child.parent=Some(2);
    child.alpha_lock=true;
    child.lock_position=true;
    child.lock_pixels=true;
    child.tag=4;
    child.link=Some(2);
    child.visible=false;
    child.blend=Blend::SoftLight;
    child.fill_opacity=49991;
    child.mask=Some(Tiles::default());
    child.mask_enabled=false;
    child.mask_default=65535;
    child.mask.as_mut().unwrap().row_mut(1,0,257)[0]=[1,12,31,255];
    child.metadata.insert("test.unknown".into(),Arc::from(r#"{"shape":"△"}"#));
    let extra=child.pixels.clone();
    d.planes.insert("channel".into(),extra);
    d.layers.push(g);
    d.edit_mask=true;
    let mut selection=Selection::new(d.dimensions(),32769);
    for [x,y] in [[0,0],[128,0],[0,128],[256,128]] {
        selection.row_mut(x,y)[0]=(x+y+1) as u16;
    }
    d.selection=Some(selection);
    d
}

fn assert_same(d:&Document,r:&Document) {
    assert_eq!(d.dimensions(),r.dimensions());
    assert_eq!(d.dpi,r.dpi);
    assert_eq!(d.depth,r.depth);
    assert_eq!(d.paper,r.paper);
    assert_eq!(d.metadata,r.metadata);
    assert_eq!(d.assets,r.assets);
    assert_eq!(d.active,r.active);
    assert_eq!(d.edit_mask,r.edit_mask);
    assert_eq!(d.layers.len(),r.layers.len());
    let same=|a:&Tiles,b:&Tiles|{
        assert_eq!(a.len(),b.len());
        for (coord,tile) in a.iter() {
            assert_eq!(tile.pixels(),b.tile(coord).unwrap().pixels());
        }
    };
    for (a,b) in d.layers.iter().zip(&r.layers) {
        assert_eq!(a.id,b.id);
        assert_eq!(a.name,b.name);
        assert_eq!(a.group,b.group);
        assert_eq!(a.parent,b.parent);
        assert_eq!(a.passthrough,b.passthrough);
        assert_eq!(a.expanded,b.expanded);
        assert_eq!(a.visible,b.visible);
        assert_eq!(a.locked,b.locked);
        assert_eq!(a.lock_pixels,b.lock_pixels);
        assert_eq!(a.link,b.link);
        assert_eq!(a.tag,b.tag);
        assert_eq!(a.lock_position,b.lock_position);
        assert_eq!(a.alpha_lock,b.alpha_lock);
        assert_eq!(a.opacity,b.opacity);
        assert_eq!(a.fill_opacity,b.fill_opacity);
        assert_eq!(a.clip,b.clip);
        assert_eq!(a.blend,b.blend);
        assert_eq!(a.mask_enabled,b.mask_enabled);
        assert_eq!(a.mask_default,b.mask_default);
        assert_eq!(a.mask_density,b.mask_density);
        assert_eq!(a.mask_linked,b.mask_linked);
        assert_eq!(a.metadata,b.metadata);
        same(&a.pixels,&b.pixels);
        assert_eq!(a.mask.is_some(),b.mask.is_some());
        if let Some(m)=&a.mask {same(m,b.mask.as_ref().unwrap());}
    }
    assert_eq!(d.planes.len(),r.planes.len());
    for (key,plane) in &d.planes {same(plane,&r.planes[key]);}
    assert_eq!(d.selection.is_some(),r.selection.is_some());
    if let Some(s)=&d.selection {
        let other=r.selection.as_ref().unwrap();
        assert_eq!(s.base(),other.base());
        assert!(s.iter().eq(other.iter()));
    }
}

fn flip(path:&Path,position:u64) {
    let mut file=OpenOptions::new().read(true).write(true).open(path).unwrap();
    file.seek(SeekFrom::Start(position)).unwrap();
    let mut one=[0];
    file.read_exact(&mut one).unwrap();
    one[0]^=0x40;
    file.seek(SeekFrom::Start(position)).unwrap();
    file.write_all(&one).unwrap();
    file.sync_all().unwrap();
}

#[test]
fn snapshot_is_portable_preserves_extensions_and_shares_identical_pages() {
    let ctx=Context::standalone();
    let d=scene();
    let bytes=encode(&d,17,&ctx).unwrap();
    assert_eq!(&bytes[..8],MAGIC);
    assert_eq!(&bytes[4096..4104],MAGIC);
    let mut reader=Reader::new(Cursor::new(&bytes)).unwrap();
    let summary=reader.summary();
    assert_eq!(summary.version.revision,17);
    assert!(summary.has_preview);
    let image=image::load_from_memory(&reader.preview().unwrap()).unwrap();
    assert_eq!(image.width(),257);
    assert_eq!(image.height(),129);
    let r=decode(&bytes,&ctx).unwrap();
    assert_same(&d,&r);
    let t=r.active_layer().pixels.tile([0,0]).unwrap();
    assert!(Arc::ptr_eq(t,r.active_layer().pixels.tile([1,0]).unwrap()));
    assert!(Arc::ptr_eq(t,r.planes["channel"].tile([1,0]).unwrap()));
    assert!(decode_with_limit(&bytes,summary.required_bytes-1,&ctx).is_err());
    assert_same(&d,&decode_with_limit(&bytes,summary.required_bytes,&ctx).unwrap());
}

#[test]
fn no_clobber_incremental_save_cow_and_undo_versions() {
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("copy.mds");
    let mut d=scene();
    let first=save(&path,&d,None,55,&ctx).unwrap();
    assert!(first.stats.deduplicated_blocks>0);
    assert_eq!(first.stamp,stamp(&path).unwrap());
    assert_eq!(first.stats.written_bytes,first.stamp.len());
    assert!(save(&path,&d,None,56,&ctx).is_err());
    let before=d.clone();
    d.active_mut().pixels.row_mut(0,0,257)[0][2]=2;
    let second=save(&path,&d,Some(&first.stamp),56,&ctx).unwrap();
    assert_eq!(second.stats.encoded_tiles,1);
    assert_eq!(second.stats.written_bytes,second.stamp.len()-first.stamp.len()+block::SLOT as u64);
    assert!(second.stats.shared_tiles>=8);
    assert!(second.stats.shared_planes>=3);
    assert_eq!(second.stats.shared_assets,2);
    let raw=fs::read(&path).unwrap();
    assert!(save(&path,&before,Some(&first.stamp),57,&ctx).is_err());
    assert_eq!(raw,fs::read(&path).unwrap());
    let third=save(&path,&before,Some(&second.stamp),55,&ctx).unwrap();
    assert_eq!(third.stats.encoded_tiles,0);
    let versions=history(&path,&ctx).unwrap();
    assert_eq!(versions.iter().map(|x|x.revision).collect::<Vec<_>>(),[55,56,55]);
    assert_same(&before,&load_version(&path,1,&ctx).unwrap());
    assert_same(&d,&load_version(&path,2,&ctx).unwrap());
    let (mut reopened,token)=load(&path,&ctx).unwrap();
    assert_eq!(token,third.stamp);
    reopened.active_mut().name="rename".into();
    let meta=save(&path,&reopened,Some(&token),58,&ctx).unwrap();
    assert_eq!(meta.stats.encoded_tiles,0);
    assert_eq!(meta.stats.encoded_blocks,1);
    assert_same(&reopened,&load(&path,&ctx).unwrap().0);
}

#[test]
fn compact_preserves_recent_history_and_current_cow_tokens() {
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("log.mds");
    let mut d=scene();
    let mut token=None;
    for i in 0..5 {
        d.active_mut().pixels.row_mut(0,0,257)[0][2]=i;
        token=Some(checkpoint(&path,&d,token.as_ref(),u64::from(i),&ctx).unwrap().stamp);
    }
    assert!(preview(&path).is_err());
    let before=token.unwrap();
    let packed=compact(&path,&before,2,&ctx).unwrap();
    assert_eq!(packed.stamp.generation,5);
    assert!(packed.stamp.len()<before.len());
    assert_eq!(history(&path,&ctx).unwrap().len(),2);
    assert!(load_version(&path,3,&ctx).is_err());
    assert_eq!(load_version(&path,4,&ctx).unwrap().active_layer().pixels.pixel(0,0)[2],3);
    assert_same(&d,&load(&path,&ctx).unwrap().0);
    let saved=checkpoint(&path,&d,Some(&packed.stamp),9,&ctx).unwrap();
    assert_eq!(saved.stats.encoded_tiles,0);
    assert!(saved.stats.shared_planes>=4);
    assert!(compact(&path,&before,1,&ctx).is_err());
    let final_stamp=compact(&path,&saved.stamp,1,&ctx).unwrap().stamp;
    assert_eq!(final_stamp,stamp(&path).unwrap());
    assert_eq!(history(&path,&ctx).unwrap().len(),1);
    assert_same(&d,&load(&path,&ctx).unwrap().0);
}

#[test]
fn damaged_shared_block_is_reported_at_each_reference_without_harming_source() {
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("source.mds");
    let d=scene();
    save(&path,&d,None,1,&ctx).unwrap();
    let mut original=Reader::open(&path).unwrap();
    let grid=original.body.grid();
    let pages=original.body.layers[0].pixels.entries(&mut original.input,grid,RGBA).unwrap();
    let pos=pages[0].1.at;
    drop(original);
    flip(&path,pos);
    let damaged=fs::read(&path).unwrap();
    assert!(load(&path,&ctx).is_err());
    // A healthy page, attachment, different layer and cover remain readable.
    let mut reader=Reader::open(&path).unwrap();
    assert!(reader.read_tile(1,false,[0,0],&ctx).is_err());
    assert!(reader.read_tile(1,false,[2,1],&ctx).unwrap().is_some());
    assert!(reader.read_tile(1,false,[2,0],&ctx).unwrap().is_none());
    assert!(reader.read_layer(2,1000,&ctx).is_ok());
    assert_eq!(reader.read_asset("odd/name",1000,&ctx).unwrap(),d.assets["odd/name"]);
    assert!(preview(&path).is_ok());
    let recovered=recover(&path,&ctx).unwrap();
    assert_eq!(recovered.warnings.len(),4);
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0,0),[0;4]);
    assert_eq!(recovered.doc.active_layer().pixels.pixel(256,128),[123,411,65281,65535]);
    assert_eq!(damaged,fs::read(&path).unwrap());
    let copy=tmp.path().join("recovered.mds");
    save(&copy,&recovered.doc,None,2,&ctx).unwrap();
    assert_same(&recovered.doc,&load(copy,&ctx).unwrap().0);
    assert_eq!(damaged,fs::read(&path).unwrap());
}

#[test]
fn incomplete_appends_and_torn_commit_records_leave_an_openable_prior_revision() {
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("torn.mds");
    let mut d=Document::new(1,1,Depth::Eight).unwrap();
    let first=checkpoint(&path,&d,None,10,&ctx).unwrap();
    d.active_mut().pixels.row_mut(0,0,1)[0]=[65535;4];
    let second=checkpoint(&path,&d,Some(&first.stamp),11,&ctx).unwrap();
    assert_eq!(second.stamp.head.slot,1);
    let bytes=fs::read(&path).unwrap();
    for cut in [first.stamp.len() as usize,bytes.len()-1] {
        let restored=decode(&bytes[..cut],&ctx).unwrap();
        assert_eq!(restored.active_layer().pixels.pixel(0,0),[0;4]);
    }
    flip(&path,STRIDE+40);
    let (copy,s)=load(&path,&ctx).unwrap();
    assert_eq!(s.generation,1);
    assert_eq!(copy.active_layer().pixels.pixel(0,0),[0;4]);
    assert!(!recover(&path,&ctx).unwrap().warnings.is_empty());
    let third=checkpoint(&path,&d,Some(&s),12,&ctx).unwrap();
    assert_eq!(third.stamp.generation,2);
    assert_same(&d,&load(&path,&ctx).unwrap().0);
    flip(&path,third.stamp.head.root.at);
    assert!(load(&path,&ctx).is_err());
    let recovered=recover(&path,&ctx).unwrap();
    assert!(!recovered.warnings.is_empty());
    assert_eq!(recovered.doc.active_layer().pixels.pixel(0,0),[0;4]);
}

#[test]
fn protect_foreign_files_external_changes_and_locks() {
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("foreign.mds");
    let d=Document::new(1,1,Depth::Eight).unwrap();
    fs::write(&path,b"MDS\x1a0001older").unwrap();
    assert!(save(&path,&d,None,0,&ctx).is_err());
    assert_eq!(fs::read(&path).unwrap(),b"MDS\x1a0001older");
    let path=dir.path().join("two-writers.mds");
    let base=checkpoint(&path,&d,None,1,&ctx).unwrap().stamp;
    let lock=OpenOptions::new().read(true).write(true).open(&path).unwrap();
    lock.try_lock().unwrap();
    assert!(checkpoint(&path,&d,Some(&base),2,&ctx).is_err());
    drop(lock);
    let mut append=OpenOptions::new().append(true).open(&path).unwrap();
    append.write_all(b"another writer").unwrap();
    drop(append);
    let modified=fs::read(&path).unwrap();
    assert!(save(&path,&d,Some(&base),4,&ctx).is_err());
    assert!(compact(&path,&base,1,&ctx).is_err());
    assert_eq!(modified,fs::read(&path).unwrap());
}

#[test]
fn malformed_lengths_and_unknown_codecs_fail_before_allocations() {
    let ctx=Context::standalone();
    let d=Document::new(65536,65536,Depth::Sixteen).unwrap();
    let original=encode(&d,2,&ctx).unwrap();
    assert!(original.len()<64<<10);
    let head=Head::read(&mut Cursor::new(&original)).unwrap();
    for i in 0..5 {
        let mut h=head;
        match i {
            0=>h.root.at=u64::MAX-1,
            1=>h.root.at=START-1,
            2=>h.root.raw=u32::MAX,
            3=>h.root.codec=255,
            _=>h.root.stored=0,
        }
        let mut bytes=original.clone();
        for at in [0,4096] {bytes[at..at+block::SLOT].copy_from_slice(&h.wire());}
        assert!(decode(&bytes,&ctx).is_err());
    }
    assert!(decode_with_limit(&original,1,&ctx).is_err());
    assert_eq!(decode(&original,&ctx).unwrap().dimensions(),[65536,65536]);
}
