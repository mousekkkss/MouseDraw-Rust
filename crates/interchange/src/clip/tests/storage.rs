use super::*;
use std::{fs,path::PathBuf,time::{SystemTime,UNIX_EPOCH}};

struct Files(PathBuf);
impl Drop for Files{
    fn drop(&mut self){
        for target in ["stream","drawing.mds"]{let _=fs::remove_file(self.0.join(target));}
        let _=fs::remove_dir(&self.0);
    }
}

#[test]
fn both_public_imports_use_magic_and_only_the_new_native_document_is_edited(){
    let ctx=Context::standalone();
    let bytes=sample(true,false,1);
    let memory=crate::from_bytes(&bytes,CAP,&ctx).unwrap();
    let nonce=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let directory=std::env::temp_dir().join(format!("md-clip-{}-{nonce}",std::process::id()));
    fs::create_dir(&directory).unwrap();
    let files=Files(directory);
    let source=files.0.join("stream");
    let target=files.0.join("drawing.mds");
    let mut file=fs::File::create_new(&source).unwrap();
    file.write_all(&bytes).unwrap();
    file.sync_all().unwrap();
    drop(file);
    let mut imported=crate::open(&source,CAP,&ctx).unwrap();
    assert_eq!(imported.warnings,memory.warnings);
    assert_eq!(imported.doc.metadata,memory.doc.metadata);
    assert_eq!(imported.doc.assets,memory.doc.assets);
    assert_eq!(crate::open_merged(&source,CAP,&ctx).unwrap().doc.dimensions(),[1,1]);
    let mut wrong=bytes.clone();
    wrong[6]=b'Z';
    assert!(crate::from_bytes(&wrong,CAP,&ctx).is_err());
    assert!(mousedraw_mds::save(&source,&imported.doc,None,0,&ctx).is_err());
    let base=mousedraw_mds::save(&target,&imported.doc,None,1,&ctx).unwrap();
    let revised=[21*257,22*257,23*257,65535];
    imported.doc.active_mut().pixels.row_mut(0,0,130)[0]=revised;
    mousedraw_mds::save(&target,&imported.doc,Some(&base.stamp),2,&ctx).unwrap();
    let reopened=crate::open(&target,CAP,&ctx).unwrap();
    assert_eq!(reopened.doc.active_layer().pixels.pixel(0,0),revised);
    assert_eq!(reopened.doc.active_layer().mask_weight(0,0),42*257);
    assert_eq!(reopened.doc.assets[ORIGINAL_KEY].as_ref(),bytes.as_slice());
    assert_eq!(fs::read(&source).unwrap(),bytes);
    assert_eq!(crate::open(&source,CAP,&ctx).unwrap().doc.active_layer().pixels.pixel(0,0),
        memory.doc.active_layer().pixels.pixel(0,0));
}

// Build a two-level table with its first record split over three pages.
// Row identifiers and payload lengths use different varint lengths.
fn overflow()->Vec<u8>{
    let mut raw=database(&[("Canvas","MainId INTEGER PRIMARY KEY, X, ImageData",vec![])]);
    raw.resize(6*PAGE,0);
    put32(&mut raw,28,6);
    let root=&mut raw[PAGE..2*PAGE];
    root.fill(0);
    root[0]=5;
    root[4]=1;
    root[5..7].copy_from_slice(&((PAGE-5)as u16).to_be_bytes());
    put32(root,8,4);
    root[12..14].copy_from_slice(&((PAGE-5)as u16).to_be_bytes());
    put32(root,PAGE-5,3);
    root[PAGE-1]=7;
    let body=row(&[Null,I(37),B(&[42;10_000])]);
    let len=body.len();
    let prefix=len-2*(PAGE-4);
    let mut cell=var(len);
    cell.push(7);
    cell.extend(&body[..prefix]);
    cell.extend(5u32.to_be_bytes());
    let offset=PAGE-cell.len();
    let left=&mut raw[2*PAGE..3*PAGE];
    left[0]=13;left[4]=1;
    left[5..7].copy_from_slice(&(offset as u16).to_be_bytes());
    left[8..10].copy_from_slice(&(offset as u16).to_be_bytes());
    left[offset..].copy_from_slice(&cell);
    let right=&mut raw[3*PAGE..4*PAGE];
    let last=row(&[Null,I(41),Null]);
    leaf(right,0,std::slice::from_ref(&last));
    right[PAGE-last.len()-1]=15;
    for j in 0..2{
        let p=(4+j)*PAGE;
        let data=prefix+j*(PAGE-4);
        put32(&mut raw,p,if j==0{6}else{0});
        raw[p+4..p+PAGE].copy_from_slice(&body[data..data+PAGE-4]);
    }
    raw
}
fn rows(data:&[u8],max_bytes:usize)->Result<Vec<(u64,u64,usize)>>{
    let ctx=Context::standalone();
    let mut db=sqlite::Database::open(data,&ctx)?;
    let mut rows=vec![];
    db.each("Canvas",8,max_bytes,|r|{
        let bytes=r.bytes("ImageData").unwrap_or_default();
        if bytes.iter().any(|&v|v!=42){return Err("wrong bytes".into());}
        rows.push((r.index("MainId")?,r.index("X")?,bytes.len()));
        Ok(())
    })?;
    Ok(rows)
}
#[test]
fn interior_pages_follow_rowids_and_cyclic_overflow_or_overlapping_pages_are_refused(){
    let data=overflow();
    assert_eq!(rows(&data,20000).unwrap(),[(7,37,10_000),(15,41,0)]);
    assert!(rows(&data,1000).is_err());
    for (at,target) in [(PAGE+8,2),(2*PAGE-5,1),(3*PAGE-4,0),(4*PAGE,5),(4*PAGE,4),(5*PAGE,6),(5*PAGE,99)]{
        let mut broken=data.clone();
        put32(&mut broken,at,target);
        assert!(rows(&broken,20000).is_err(),"{at} {target}");
    }
}

#[test]
fn visible_output_cannot_hide_trailing_data_or_extra_decoded_samples(){
    let ctx=Context::standalone();
    let check=|encoded:Vec<u8>|->Result<()>{
        let packet=Blob{at:0,len:encoded.len()};
        let archive=Archive{length:packet.len,database:packet,blocks:BTreeMap::from([(PAINT.as_bytes().try_into().unwrap(),packet)])};
        let mut work=Budget::new(CAP,&ctx)?;
        let screen=blocks::Screen::parse(&descriptor(packet.len,[1,0,1],false),PAINT.as_bytes(),&mut work)?;
        blocks::decode(&mut Cursor::new(encoded),&archive,&screen,true,[1,1],[0,0],&mut work)?;
        Ok(())
    };
    let good=tile(&vec![190;65536]);
    check(good.clone()).unwrap();
    let n=good.len();
    let mut checksum=good.clone();
    checksum[n-39]^=1;
    assert!(check(checksum).is_err());
    let mut extended=good;
    extended.insert(n-38,0);
    put32(&mut extended,0,n+1);
    put32(&mut extended,66,n-107);
    extended[70..74].copy_from_slice(&((n-111)as u32).to_le_bytes());
    assert!(check(extended).is_err());
    for count in [65535,65537]{
        let mut bad=tile(&vec![190;count]);
        put32(&mut bad,50,65536);
        assert!(check(bad).is_err());
    }
}

#[test]
fn source_retention_requires_space_and_merged_falls_back_to_actual_composition(){
    let ctx=Context::standalone();
    let mut bytes=sample(false,false,1);
    let merged=crate::clip::open(&mut Cursor::new(&bytes),Mode::Merged,CAP,&ctx).unwrap();
    assert_eq!(merged.doc.dimensions(),[130,2]);
    assert_eq!(merged.doc.layers.len(),1);
    assert_eq!(merged.doc.layers[0].pixels.pixel(1,1),[65535;4]);
    let at=number(&bytes,48).unwrap()as usize;
    let spare=vec![0;2*MIB];
    let mut extra=b"CHNKExta".to_vec();
    extra.extend(((spare.len()+56)as u64).to_be_bytes());
    extra.extend(40u64.to_be_bytes());
    extra.extend(b"extrnlidffffffffffffffffffffffffffffffff");
    extra.extend((spare.len()as u64).to_be_bytes());
    extra.extend(spare);
    put64(&mut bytes,48,at+extra.len());
    bytes.splice(at..at,extra);
    let n=bytes.len();
    put64(&mut bytes,8,n);
    let imported=crate::from_bytes(&bytes,7*MIB,&ctx).unwrap();
    assert_eq!(imported.doc.active,22);
    assert!(!imported.doc.assets.contains_key(ORIGINAL_KEY));
    assert!(imported.warnings.iter().any(|v|v.contains("内嵌额度")));
}

#[test]
fn partial_import_keeps_editable_pixels_hidden_and_reference_fits_without_stretch(){
    let ctx=Context::standalone();
    let bytes=fixture(Some(png()),false,1,true);
    let imported=crate::from_bytes(&bytes,CAP,&ctx).unwrap();
    let doc=imported.doc;
    assert_eq!(doc.dimensions(),[130,2]);
    assert!(!doc.effective_visible(22));
    assert!(!doc.effective_visible(20));
    assert_eq!(doc.layer(22).unwrap().mask_weight(0,0),42*257);
    assert_eq!(doc.layer(22).unwrap().pixels.pixel(129,0),[237*257,0,0,65535]);
    assert!(doc.editable(doc.active));
    let rendered=crate::flatten(&doc,false,CAP,&ctx).unwrap();
    for y in [0,1]{
        for x in [0,63,66,129]{assert_eq!(rendered.pixel(x,y),[0;4]);}
        for x in [64,65]{assert_eq!(rendered.pixel(x,y),[65535,0,0,65535]);}
    }
    assert!(imported.warnings.iter().any(|s|s.contains("等比居中")));
    let report:serde_json::Value=serde_json::from_str(&doc.metadata[REPORT]).unwrap();
    assert_eq!(report["mode"],"partial");
    assert!(crate::from_bytes(&fixture(None,false,1,true),CAP,&ctx).is_err());
}

#[test]
fn failed_png_decode_can_still_recover_a_valid_merged_image(){
    let ctx=Context::standalone();
    let mut raw=png();
    let i=raw.windows(4).position(|v|v==b"IDAT").unwrap();
    raw[i+4]^=0xff;
    let bytes=fixture(Some(raw),false,1,false);
    assert!(super::super::preview(&mut Cursor::new(&bytes),CAP,&ctx).is_err());
    let result=crate::clip::open(&mut Cursor::new(bytes),Mode::Merged,CAP,&ctx).unwrap();
    assert_eq!(result.doc.dimensions(),[130,2]);
    assert_eq!(result.doc.active_layer().pixels.pixel(1,1),[65535;4]);
    assert!(result.warnings.iter().any(|m|m.contains("完整图层合成")));
}
