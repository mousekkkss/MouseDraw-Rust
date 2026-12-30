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

fn split_attachment(payload:&[u8],split:usize)->Vec<u8>{
    let mut v=base();
    v["assets"]=json!([{"size":payload.len(),"parts":[1,2]}]);
    fixture(v,&[&[0]],&[vec![0,1,2,3,255],payload[..split].to_vec(),payload[split..].to_vec()],&[])
}

#[test]
fn nested_mds_one_checks_a_text_attachment_even_when_its_bom_or_key_spans_parts(){
    let ctx=Context::standalone();
    let mut text=vec![239,187,191];
    text.resize(5500,b' ');
    text.extend_from_slice(br#"{"setting":{"auth\u0054oken":"example"},"seed":177}"#);
    for cut in [2,5501,5519]{
        let file=split_attachment(&text,cut);
        assert_eq!(gate::embedded(&file,LIMIT,&ctx).unwrap_err(),PRIVATE);
        let mut d=Document::new(12,7,Depth::Eight).unwrap();
        d.assets.insert("original".into(),file.into());
        let outer=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
        assert_eq!(gate::embedded(&outer,LIMIT,&ctx).unwrap_err(),PRIVATE);
    }
    let clean=br#"{"tokenCount":24,"seed":177,"style":"example"}"#;
    let mut file=split_attachment(clean,14);
    gate::embedded(&file,LIMIT,&ctx).unwrap();
    *file.last_mut().unwrap()^=1;
    assert!(gate::embedded(&file,LIMIT,&ctx).is_err());
}

#[test]
fn nested_mds_one_recognizes_the_second_native_pointer_without_expanding_regular_images(){
    let ctx=Context::standalone();
    let d=Document::new(4,2,Depth::Sixteen).unwrap();
    let mut native=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    assert_eq!(&native[4096..4104],mousedraw_mds::MAGIC);
    native[0]^=1;
    let damaged=split_attachment(&native,4099);
    assert!(gate::embedded(&damaged,LIMIT,&ctx).is_err());
    let mut other=vec![0x83;8600];
    other[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    let binary=split_attachment(&other,4099);
    gate::embedded(&binary,LIMIT,&ctx).unwrap();
}

#[test]
fn native_attachment_text_is_checked_past_the_first_block_for_both_names_and_spaces(){
    let ctx=Context::standalone();
    for (name,fill) in [("note.JsOn",b'x'),("record.TXT",b'y'),("opaque",b' ')]{
        let mut d=Document::new(12,7,Depth::Sixteen).unwrap();
        let mut text=vec![fill;(1<<20)+300];
        text.extend_from_slice(br#"{"authToken":"example","seed":112}"#);
        d.assets.insert(name.into(),text.into());
        assert_eq!(gate::check(None,&d,LIMIT,&ctx).unwrap_err(),PRIVATE);
        let bytes=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
        assert_eq!(gate::embedded(&bytes,LIMIT,&ctx).unwrap_err(),PRIVATE);
    }
}

/// A legitimate ancillary PNG chunk or JPEG comment can contain a byte
/// marker at 4096. Both images here are generated from blank RGB pixels.
fn artwork(format:image::ImageFormat,large:bool)->Vec<u8>{
    let mut initial=Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(12,7).write_to(&mut initial,format).unwrap();
    let mut bytes=initial.into_inner();
    let mut metadata=Vec::new();
    if format==image::ImageFormat::Png{
        let mut data=vec![0x42u8;if large{(1<<20)+8000}else{8000}];
        // Signature, IHDR, then our four-byte length and type.
        let start=4096-33-8;
        data[start..start+8].copy_from_slice(mousedraw_mds::MAGIC);
        metadata.extend_from_slice(&(data.len()as u32).to_be_bytes());
        metadata.extend_from_slice(b"mdRs");
        metadata.extend(data);
        let crc=crc32fast::hash(&metadata[4..]);
        metadata.extend_from_slice(&crc.to_be_bytes());
        bytes.splice(33..33,metadata);
    }else{
        let count=if large{17}else{1};
        for index in 0..count{
            let mut data=vec![0x43u8;64000];
            if index==0{data[4090..4098].copy_from_slice(mousedraw_mds::MAGIC);}
            metadata.extend_from_slice(&[0xff,0xfe]);
            metadata.extend_from_slice(&((data.len()+2)as u16).to_be_bytes());
            metadata.extend(data);
        }
        bytes.splice(2..2,metadata);
    }
    assert_eq!(&bytes[4096..4104],mousedraw_mds::MAGIC);
    let decoded=image::load_from_memory_with_format(&bytes,format).unwrap();
    assert_eq!([decoded.width(),decoded.height()],[12,7]);
    bytes
}

#[test]
fn binary_marker_in_png_or_jpeg_is_not_a_project_and_needs_one_verified_part_only(){
    let ctx=Context::standalone();
    for format in [image::ImageFormat::Png,image::ImageFormat::Jpeg]{
        let small=artwork(format,false);
        gate::embedded(&split_attachment(&small,4099),LIMIT,&ctx).unwrap();
        let body=artwork(format,true);
        assert!(body.len()>(1<<20));
        let mut doc=Document::new(4,2,Depth::Sixteen).unwrap();
        doc.assets.insert("original".into(),Arc::from(body.as_slice()));
        gate::check(None,&doc,LIMIT,&ctx).unwrap();
        let raw=mousedraw_mds::encode_embedded(&doc,LIMIT,&ctx).unwrap();
        gate::embedded(&raw,LIMIT,&ctx).unwrap();
        let mut reader=mousedraw_mds::Reader::new(Cursor::new(&raw)).unwrap();
        let mut calls=0;
        reader.visit_embedded(LIMIT,&ctx,|name,bytes,binary,_|{
            if binary{
                assert_eq!(name,"original");
                assert_eq!(bytes,&body[..(1<<20)]);
                calls+=1;
            }
            Ok(())
        }).unwrap();
        assert_eq!(calls,1);
        let copy=reader.document(LIMIT,&ctx).unwrap();
        assert_eq!(copy.assets["original"].as_ref(),body.as_slice());
    }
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
