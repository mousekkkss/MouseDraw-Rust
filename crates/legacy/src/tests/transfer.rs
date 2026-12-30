use super::*;
use crate::transfer::{self as gate,PRIVATE};
use std::sync::Arc;

#[test]
fn raw_directory_check_catches_discarded_duplicate_records_and_observes_cancellation(){
    use std::sync::atomic::{AtomicBool,Ordering};
    let stop=Arc::new(AtomicBool::new(false));
    let ctx=Context::from_stop(stop.clone());
    let mut meta=base();
    meta["state"]=json!({"setting":"normal"});
    let bytes=fixture(meta,&[&[0]],&[vec![0,3,5,7,9]],&[]);
    let insert=br#""state":{"sessionToken":"example"},"#;
    let mut injected=bytes.clone();
    injected.splice(49..49,insert.iter().copied());
    for offset in [8,16]{
        let value=(u32_at(&bytes,offset)+insert.len())as u32;
        injected[offset..offset+4].copy_from_slice(&value.to_le_bytes());
    }
    crc(&mut injected);
    let clean=from_bytes(&injected,LIMIT,&ctx).unwrap();
    assert!(!clean.doc.metadata[manifest::ROOT].contains("example"));
    let root=tempdir().unwrap();
    let file=root.path().join("duplicates.mds");
    fs::write(&file,&injected).unwrap();
    let mut handle=fs::File::open(&file).unwrap();
    assert_eq!(read_for_transfer(&mut handle,LIMIT,&ctx).err().unwrap(),PRIVATE);
    assert_eq!(gate::embedded(&injected,LIMIT,&ctx).unwrap_err(),PRIVATE);
    gate::embedded(&bytes,LIMIT,&ctx).unwrap();
    stop.store(true,Ordering::Release);
    assert!(gate::embedded(&bytes,LIMIT,&ctx).is_err());
    assert!(gate::check(None,&clean.doc,LIMIT,&ctx).is_err());
    assert_eq!(fs::read(file).unwrap(),injected);
}

fn nested(data:Vec<u8>)->Vec<u8>{
    let mut v=base();
    v["assets"]=json!([{"size":data.len(),"parts":[1,2]}]);
    v["cropSource"]=json!({"data":0,"width":1,"height":1});
    fixture(v,&[&[0]],&[vec![0,1,2,3,255],data[..3].to_vec(),data[3..].to_vec()],&[])
}

#[test]
fn cleaning_an_import_never_approves_transmission_of_its_unclean_bytes(){
    let ctx=Context::standalone();
    let mut meta=base();
    meta["extra"]=json!({"boxes":[{"id":"a","x":0,"y":0,"w":1,"h":1,
        "unfamiliar":{"authToken":"example","seed":91}}]});
    let bytes=fixture(meta,&[&[0]],&[vec![0,1,2,3,4]],&[]);
    let dir=tempdir().unwrap();
    let path=dir.path().join("first.mds");
    fs::write(&path,&bytes).unwrap();
    let opened=read(&path,false,LIMIT,&ctx).unwrap();
    assert!(!opened.doc.metadata[manifest::ROOT].contains("example"));
    let mut file=fs::File::open(&path).unwrap();
    assert_eq!(read_for_transfer(&mut file,LIMIT,&ctx).err().unwrap(),PRIVATE);
    assert_eq!(fs::read(&path).unwrap(),bytes);
    let clean=dir.path().join("clean.mds");
    write(&clean,&opened.doc,&[],&ctx).unwrap();
    read_for_transfer(&mut fs::File::open(&clean).unwrap(),LIMIT,&ctx).unwrap();
    assert_eq!(gate::embedded(&nested(bytes),LIMIT,&ctx).unwrap_err(),PRIVATE);
}

#[test]
fn transport_checks_metadata_escapes_nested_text_duplicate_keys_and_mds_history(){
    let ctx=Context::standalone();
    let mut d=Document::new(3,2,Depth::Sixteen).unwrap();
    for value in [
        r#"{"a":{"api\u004bey":"example"}}"#,r#"{"pass_word":"example","pass_word":null}"#,
        r#"{"description":"{\"access_token\":\"example\"}"}"#,
        r#"{"items":["Bearer example"]}"#,
    ]{
        d.active_mut().metadata.insert("unknown".into(),value.into());
        assert_eq!(gate::check(None,&d,LIMIT,&ctx).unwrap_err(),PRIVATE);
        let bytes=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
        assert_eq!(gate::embedded(&bytes,LIMIT,&ctx).unwrap_err(),PRIVATE);
    }
    d.active_mut().metadata.insert("unknown".into(),r#"{"key":"brush","tokenCount":5,"seed":125}"#.into());
    gate::check(None,&d,LIMIT,&ctx).unwrap();
    let bytes=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    gate::embedded(&bytes,LIMIT,&ctx).unwrap();
    let mut trailing=bytes.clone();
    trailing.push(1);
    assert!(gate::embedded(&trailing,LIMIT,&ctx).is_err());
    let mut padded=bytes;
    padded[512]=1;
    assert!(gate::embedded(&padded,LIMIT,&ctx).is_err());
    let dir=tempdir().unwrap();
    let file=dir.path().join("multi.mds");
    let saved=mousedraw_mds::save(&file,&d,None,1,&ctx).unwrap();
    mousedraw_mds::checkpoint(&file,&d,Some(&saved.stamp),2,&ctx).unwrap();
    assert!(gate::embedded(&fs::read(file).unwrap(),LIMIT,&ctx).is_err());
}

#[test]
fn only_validated_cow_data_is_reused_and_nested_work_is_bounded(){
    let ctx=Context::standalone();
    let mut d=Document::new(3,2,Depth::Sixteen).unwrap();
    d.metadata.insert("info".into(),Arc::from("a".repeat(128<<10)));
    gate::check(None,&d,LIMIT,&ctx).unwrap();
    let mut next=d.clone();
    next.active_mut().pixels.row_mut(0,0,3)[0]=[44;4];
    gate::check(Some(&d),&next,512,&ctx).unwrap();
    assert!(gate::check(None,&next,512,&ctx).is_err());
    next.metadata.insert("info".into(),r#"{"a":{"authorization":"example"}}"#.into());
    assert_eq!(gate::check(Some(&d),&next,LIMIT,&ctx).unwrap_err(),PRIVATE);
    d.metadata.clear();
    let mut bytes=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    for _ in 1..6{
        d.assets.insert("other".into(),bytes.into());
        bytes=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    }
    gate::embedded(&bytes,LIMIT,&ctx).unwrap();
    d.assets.insert("other".into(),bytes.into());
    let too_deep=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    assert!(gate::embedded(&too_deep,LIMIT,&ctx).is_err());
}
