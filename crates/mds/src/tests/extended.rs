//! Deliberately synthetic strings shared by Arc. Exercise the actual 16 MiB
//! root threshold without allocating hundreds of megabytes of fixture data.
use super::*;
use crate::{block::PART,fields};
use serde::de::IgnoredAny;

const CAP:usize=128<<20;
fn decorate(doc:&mut Document){
    // The three-byte scalar straddles a block boundary.
    let text:Arc<str>=format!("\"{}画布\"","x".repeat(PART-2)).into();
    for i in 0..9{doc.metadata.insert(format!("doc.{i}"),text.clone());}
    for i in 0..8{doc.active_mut().metadata.insert(format!("layer.{i}"),text.clone());}
    doc.metadata.insert("mousedraw.recovery.title".into(),"\"title\"".into());
    doc.assets.insert("unrelated".into(),Arc::from(text.as_bytes()));
}

// Strict top-level schema before the optional field table. Its ordinary
// opening path reads only the newest valid commit pointer, then parses that
// root once. It must never silently choose an older document on schema errors.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
struct OriginalRoot{
    version:Version,previous:IgnoredAny,preview:IgnoredAny,size:IgnoredAny,dpi:IgnoredAny,
    depth:IgnoredAny,paper:IgnoredAny,active:IgnoredAny,edit_mask:IgnoredAny,
    layers:IgnoredAny,selection:IgnoredAny,metadata:IgnoredAny,planes:IgnoredAny,assets:IgnoredAny,
}
fn old_decode(path:&Path)->(u64,serde_json::Result<OriginalRoot>){
    let mut f=fs::File::open(path).unwrap();
    let head=Head::read(&mut f).unwrap();
    let raw=head.root.read(&mut f).unwrap();
    (head.version.generation,serde_json::from_slice(&raw))
}

#[test]
fn ordinary_roots_stay_compatible_and_two_valid_slots_select_the_expanded_revision(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("schema.mds");
    let ctx=Context::standalone();
    let ordinary=scene();
    let base=checkpoint(&path,&ordinary,None,9,&ctx).unwrap();
    assert_eq!(old_decode(&path).1.unwrap().version.revision,9);
    let mut big=ordinary.clone();
    decorate(&mut big);
    let saved=checkpoint(&path,&big,Some(&base.stamp),10,&ctx).unwrap();
    let mut f=fs::File::open(&path).unwrap();
    let heads=Head::candidates(&mut f).unwrap();
    assert_eq!(heads.iter().map(|h|h.version.generation).collect::<Vec<_>>(),[2,1]);
    drop(f);
    let (generation,prior)=old_decode(&path);
    assert_eq!(generation,2);
    let message=prior.err().unwrap().to_string();
    assert!(message.contains("unknown field")&&message.contains("fields"),"{message}");
    assert_same(&big,&load(&path,&ctx).unwrap().0);
    assert_same(&ordinary,&load_version(&path,1,&ctx).unwrap());
    // Removing big fields restores the ordinary old-reader schema.
    let latest=checkpoint(&path,&ordinary,Some(&saved.stamp),11,&ctx).unwrap();
    assert_eq!(old_decode(&path).1.unwrap().version.revision,11);
    assert_same(&big,&load_version(&path,2,&ctx).unwrap());
    assert_eq!(latest.stamp.generation,3);
}

#[test]
fn shared_fields_survive_demand_loading_incremental_saves_and_repacking(){
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("large.mds");
    let ctx=Context::standalone();
    let mut doc=scene();
    decorate(&mut doc);
    let first=save(&path,&doc,None,9,&ctx).unwrap();
    let mut r=Reader::open(&path).unwrap();
    assert_eq!(r.body.fields.len(),17);
    assert!(r.body.fields.iter().all(|f|f.data.parts==r.body.assets["unrelated"].parts));
    assert!(first.stats.deduplicated_blocks>=34);
    assert_eq!(r.metadata("mousedraw.recovery.title"),Some("\"title\""));
    assert!(r.metadata("doc.0").is_none());
    assert!(r.read_metadata(None,"doc.0",128,&ctx).is_err());
    assert_eq!(r.read_metadata(None,"doc.0",CAP,&ctx).unwrap().unwrap(),doc.metadata["doc.0"]);
    assert_eq!(r.read_metadata(Some(1),"layer.0",CAP,&ctx).unwrap().unwrap(),doc.active_layer().metadata["layer.0"]);
    assert!(r.read_metadata(Some(1),"doc.0",CAP,&ctx).unwrap().is_none());
    assert!(r.read_metadata(Some(7),"doc.0",CAP,&ctx).is_err());
    assert!(r.read_layer(1,4<<20,&ctx).is_err());
    assert_eq!(r.read_layer(1,CAP,&ctx).unwrap().metadata,doc.active_layer().metadata);
    let required=r.summary().required_bytes;
    assert!(r.document(required-1,&ctx).is_err());
    let decoded=r.document(required,&ctx).unwrap();
    assert_same(&doc,&decoded);
    assert!(Arc::ptr_eq(&decoded.metadata["doc.0"],&decoded.layers[0].metadata["layer.0"]));
    drop(r);
    let next=checkpoint(&path,&doc,Some(&first.stamp),10,&ctx).unwrap();
    assert_eq!(next.stats.encoded_blocks,1);
    assert_eq!(next.stats.shared_fields,17);
    assert!(next.stats.written_bytes<32768);
    let (mut loaded,base)=load(&path,&ctx).unwrap();
    loaded.active_mut().metadata.insert("layer.0".into(),format!("\"{}\"","a".repeat(2048)).into());
    let changed=checkpoint(&path,&loaded,Some(&base),11,&ctx).unwrap();
    assert_eq!(changed.stats.shared_fields,16);
    assert_eq!(changed.stats.encoded_blocks,2);
    let packed=compact(&path,&changed.stamp,3,&ctx).unwrap();
    assert_same(&loaded,&load(&path,&ctx).unwrap().0);
    assert_same(&doc,&load_version(&path,1,&ctx).unwrap());
    let last=checkpoint(&path,&loaded,Some(&packed.stamp),12,&ctx).unwrap();
    assert_eq!(last.stats.shared_fields,17);
    assert_eq!(last.stats.encoded_blocks,1);
}

#[test]
fn damage_to_a_field_is_local_and_never_hidden_on_normal_open(){
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("damaged.mds");
    let mut doc=scene();
    decorate(&mut doc);
    doc.active_mut().metadata.insert("damaged".into(),format!("\"{}\"","y".repeat(4000)).into());
    let saved=checkpoint(&path,&doc,None,1,&ctx).unwrap();
    let reader=Reader::open(&path).unwrap();
    let at=reader.body.fields.iter().find(|r|r.key=="damaged").unwrap().data.parts[0].at;
    drop(reader);
    flip(&path,at);
    let before=fs::read(&path).unwrap();
    assert!(load(&path,&ctx).is_err());
    assert!(compact(&path,&saved.stamp,1,&ctx).is_err());
    let mut r=Reader::open(&path).unwrap();
    assert!(r.read_metadata(Some(1),"damaged",CAP,&ctx).is_err());
    assert!(r.read_metadata(None,"doc.0",CAP,&ctx).unwrap().is_some());
    assert!(r.read_tile(1,false,[0,0],&ctx).unwrap().is_some());
    let recovered=recover_with_limit(&path,CAP,&ctx).unwrap();
    assert_eq!(recovered.warnings.len(),1);
    assert!(recovered.warnings[0].contains("damaged"));
    doc.active_mut().metadata.remove("damaged");
    assert_same(&doc,&recovered.doc);
    assert_eq!(before,fs::read(path).unwrap());
}

#[test]
fn private_checkpoints_share_medium_fields_while_ordinary_copies_remain_inline(){
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    let mut d=Document::new(2,2,Depth::Sixteen).unwrap();
    d.metadata.insert("mousedraw.recovery.title".into(),"\"Test\"".into());
    let text:Arc<str>=format!("\"{}\"","x".repeat(128<<10)).into();
    for n in 0..6{d.metadata.insert(format!("payload.{n}"),text.clone());}
    let normal=tmp.path().join("copy.mds");
    let old=checkpoint(&normal,&d,None,9,&ctx).unwrap();
    assert_eq!(old_decode(&normal).1.unwrap().version.revision,9);
    assert!(old.stamp.directory_reservation()>3<<20);
    let path=tmp.path().join("private.mds");
    let first=checkpoint_log(&path,&d,None,9,&ctx).unwrap();
    let reader=Reader::open(&path).unwrap();
    assert!(reader.body.preview.is_none());
    assert_eq!(reader.metadata("mousedraw.recovery.title"),Some("\"Test\""));
    assert!(reader.metadata("payload.0").is_none());
    assert_eq!(reader.body.fields.len(),6);
    assert!(first.stamp.directory_reservation()<256<<10);
    assert_eq!(log_reservation(&d,Some(&first.stamp)),8<<20);
    drop(reader);
    d.active_mut().pixels.row_mut(1,1,2)[0]=[1,212,43121,57632];
    let next=checkpoint_log(&path,&d,Some(&first.stamp),10,&ctx).unwrap();
    assert_eq!(next.stats.shared_fields,6);
    assert!(next.stats.written_bytes<8192);
    assert_same(&d,&load(&path,&ctx).unwrap().0);
    assert!(checkpoint_log(&path,&d,Some(&first.stamp),11,&ctx).is_err());
    let mut extra=d.clone();
    for n in 0..3000{extra.metadata.insert(format!("small.{n}")," ".repeat(950).into());}
    assert!(log_reservation(&extra,None)>log_reservation(&d,None));
}

#[test]
fn malformed_owners_duplicate_fields_and_large_aggregates_are_rejected(){
    let ctx=Context::standalone();
    let mut doc=scene();
    decorate(&mut doc);
    let bytes=encode_embedded(&doc,8<<20,&ctx).unwrap();
    let r=Reader::new(Cursor::new(bytes)).unwrap();
    let mut body=r.body.clone();
    body.fields[0].layer=Some(u64::MAX);
    assert!(body.check(r.head.root.at).is_err());
    let mut body=r.body.clone();
    body.fields.push(body.fields[0].clone());
    assert!(body.check(r.head.root.at).is_err());
    let mut body=r.body.clone();
    body.metadata.insert(body.fields[0].key.clone(),"null".into());
    assert!(body.check(r.head.root.at).is_err());
    let mut body=r.body.clone();
    let first=body.fields[0].data.parts[0];
    body.fields[0].data.parts=vec![first;17];
    assert!(body.check(r.head.root.at).is_err());
    let mut body=r.body.clone();
    body.fields.clear();
    for n in 0..=256{
        let mut field=r.body.fields[0].clone();
        field.key=format!("key.{n}");
        body.fields.push(field);
    }
    assert!(body.check(r.head.root.at).is_err());
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("bound.mds");
    let mut d=scene();
    let base=checkpoint(&path,&d,None,1,&ctx).unwrap();
    let before=fs::read(&path).unwrap();
    let shared:Arc<str>=" ".repeat(1<<20).into();
    for n in 0..=256{d.metadata.insert(format!("n{n}"),shared.clone());}
    assert!(checkpoint(&path,&d,Some(&base.stamp),2,&ctx).is_err());
    d.metadata.clear();
    d.metadata.insert("too-large".into()," ".repeat(fields::MAX_FIELD+1).into());
    assert!(checkpoint(&path,&d,Some(&base.stamp),2,&ctx).is_err());
    assert_eq!(before,fs::read(&path).unwrap());
    assert_eq!(stamp(&path).unwrap(),base.stamp);
    assert_same(&scene(),&load(&path,&ctx).unwrap().0);
}

#[test]
fn a_root_that_overflows_only_after_json_escaping_uses_the_same_chunk_table(){
    let ctx=Context::standalone();
    let mut doc=Document::new(1,1,Depth::Eight).unwrap();
    // Nine values total less than the old root limit before JSON quoting.
    let text:Arc<str>=format!("{}null","\n".repeat(1<<20)).into();
    for n in 0..9{doc.metadata.insert(format!("r{n}"),text.clone());}
    let bytes=encode_embedded(&doc,2<<20,&ctx).unwrap();
    let mut r=Reader::new(Cursor::new(bytes)).unwrap();
    assert_eq!(r.body.fields.len(),9);
    assert_same(&doc,&r.document(CAP,&ctx).unwrap());
    assert_eq!(fields::quoted(&text),serde_json::to_vec(&*text).unwrap().len());
}
