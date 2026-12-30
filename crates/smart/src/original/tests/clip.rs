//! Tiny preview-only compatibility document plus a large unreferenced data
//! chunk. Generated in memory, including a three-page SQLite image.
use super::*;
const PAGE:usize=4096;
fn varint(value:usize)->Vec<u8>{
    assert!(value<16384);
    if value<128{vec![value as u8]}else{vec![128|(value>>7) as u8,(value&127)as u8]}
}
fn table(name:&str,fields:&str,page:u8)->Vec<u8>{
    let sql=format!("CREATE TABLE {name} ({fields})");
    let mut types=vec![23,(13+2*name.len())as u8,(13+2*name.len())as u8,1];
    types.extend(varint(13+2*sql.len()));
    let mut out=vec![(1+types.len())as u8];
    out.extend(types);
    out.extend(b"table");
    out.extend(name.as_bytes());
    out.extend(name.as_bytes());
    out.push(page);
    out.extend(sql.as_bytes());
    out
}
fn page(bytes:&mut [u8],base:usize,records:&[Vec<u8>]){
    let mut end=bytes.len();
    bytes[base]=13;
    bytes[base+4]=records.len()as u8;
    for (n,row) in records.iter().enumerate(){
        let mut cell=varint(row.len());
        cell.push(n as u8+1);
        cell.extend(row);
        end-=cell.len();
        assert!(end>=base+8+2*records.len());
        let at=base+8+2*n;
        bytes[at..at+2].copy_from_slice(&(end as u16).to_be_bytes());
        bytes[end..end+cell.len()].copy_from_slice(&cell);
    }
    bytes[base+5..base+7].copy_from_slice(&(end as u16).to_be_bytes());
}

fn archive()->Arc<[u8]>{
    let mut database=vec![0;3*PAGE];
    database[..16].copy_from_slice(b"SQLite format 3\0");
    database[16..24].copy_from_slice(&[16,0,1,1,0,64,32,32]);
    for (at,value) in [(24,1u32),(28,3),(40,1),(44,4),(56,1),(92,1),(96,3045000)]{
        database[at..at+4].copy_from_slice(&value.to_be_bytes());
    }
    page(&mut database[..PAGE],100,&[
        table("Canvas","MainId, CanvasWidth, CanvasHeight",2),
        table("CanvasPreview","ImageData",3),
    ]);
    page(&mut database[PAGE..2*PAGE],0,&[vec![4,9,1,1,5,3]]);
    let png=image(output::Format::Png);
    let types=varint(12+2*png.len());
    let mut row=vec![1+types.len()as u8];
    row.extend(types);
    row.extend_from_slice(&png);
    page(&mut database[2*PAGE..],0,&[row]);

    // Multiple incompressible-looking blocks occupy the original. No work
    // after first save should depend on re-hashing any of these bytes.
    let mut bytes=vec![0;80];
    bytes[..8].copy_from_slice(io::clip::SIGNATURE);
    bytes[24..32].copy_from_slice(b"CHNKHead");
    let payload=2*MIB+123;
    bytes.extend(b"CHNKExta");
    bytes.extend(((payload+56)as u64).to_be_bytes());
    bytes.extend(40u64.to_be_bytes());
    bytes.extend(b"extrnlid00000000000000000000000000000000");
    bytes.extend((payload as u64).to_be_bytes());
    let mut state=719u32;
    for _ in 0..payload{
        state=state.wrapping_mul(1664525).wrapping_add(1013904223);
        bytes.push((state>>24)as u8);
    }
    let offset=bytes.len();
    bytes.extend(b"CHNKSQLi");
    bytes.extend((database.len()as u64).to_be_bytes());
    bytes.extend(database);
    bytes.extend(b"CHNKFoot");
    bytes.extend([0;8]);
    for (at,value) in [(8,bytes.len()),(16,24),(32,40),(40,256),(48,offset),(56,16)]{
        bytes[at..at+8].copy_from_slice(&(value as u64).to_be_bytes());
    }
    bytes.into()
}
#[test]
fn reopen_checkpoints_share_the_attachment_across_edits_and_preserve_exact_non_pixel_data(){
    let ctx=Context::standalone();
    let data=archive();
    let s=Source::from_bytes(data.clone(),"folder/sample.clip",CAP,&ctx).unwrap();
    assert_eq!(s.format,Format::Clip);
    assert_eq!(s.size(),[5,3]);
    assert!(Arc::ptr_eq(&s.doc.assets[io::ORIGINAL_KEY],&data));
    let direct=extract_original(&s.doc,Attachment::Document,"sample",CAP,&ctx).unwrap();
    assert_eq!(direct.name,"sample - 原件.clip");
    assert!(Arc::ptr_eq(&direct.data,&data));
    let mut host=scene();
    let id=place(&mut host,s,Fit::Actual,false,CAP,&ctx).unwrap();
    assert!(!has_original(&host));
    let key=info(&host,id).unwrap().key();
    assert!(Arc::ptr_eq(&host.assets[&key],&data));
    let dir=tempfile::tempdir().unwrap();
    let file=dir.path().join("working.mds");
    let base=mds::save(&file,&host,None,1,&ctx).unwrap();
    transform(&mut host,id,[1.,0.,17.,0.,1.,0.,0.,0.,1.],CAP,&ctx).unwrap();
    assert!(host.active_layer().pixels.is_empty());
    let next=mds::checkpoint(&file,&host,Some(&base.stamp),2,&ctx).unwrap();
    assert_eq!(next.stats.shared_assets,1);
    assert!(next.stats.written_bytes<MIB as u64);
    let (mut reopened,stamp)=mds::load_with_limit(&file,CAP,&ctx).unwrap();
    assert_eq!(reopened.assets[&key],data);
    assert_eq!(info(&reopened,id).unwrap().format,Format::Clip);
    let child=source(&reopened,id,CAP,&ctx).unwrap();
    assert!(Arc::ptr_eq(&reopened.assets[&key],&child.doc.assets[io::ORIGINAL_KEY]));
    reset(&mut reopened,id,CAP,&ctx).unwrap();
    let after=mds::save(&file,&reopened,Some(&stamp),3,&ctx).unwrap();
    assert_eq!(after.stats.shared_assets,1);
    assert!(after.stats.written_bytes<MIB as u64);
    let (saved,_)=mds::load_with_limit(&file,CAP,&ctx).unwrap();
    let full=extract_content(&saved,id,CAP,&ctx).unwrap();
    assert_eq!(full.kind,PayloadKind::Object);
    assert_eq!(full.name,"sample.clip");
    assert_eq!(full.data,data);
    let mut tampered=saved;
    let corrupt=Arc::make_mut(tampered.assets.get_mut(&key).unwrap());
    corrupt[512]^=0x10;
    // This byte lies in an unused chunk. The preview still decodes, so
    // refusing the changed attachment depends on the full digest check.
    assert!(io::from_bytes(corrupt,CAP,&ctx).is_ok());
    assert!(extract_content(&tampered,id,CAP,&ctx).is_err());
}

#[test]
fn child_edit_reuses_the_placed_file_when_clip_cannot_afford_an_import_copy(){
    let ctx=Context::standalone();
    let data=archive();
    let mut host=scene();
    let input=Source::from_bytes(data.clone(),"test",CAP,&ctx).unwrap();
    let id=place(&mut host,input,Fit::Actual,false,CAP,&ctx).unwrap();
    // The spare budget fits the SQLite image and preview, but not the
    // additional CLIP source Vec and Arc that a normal file import uses.
    let tight=9*MIB;
    let (_,mut child)=edit_source(&host,id,tight,&ctx).unwrap();
    assert!(!child.assets.contains_key(io::ORIGINAL_KEY));
    assert!(Arc::ptr_eq(&child.assets[PLACED],&data));
    assert_eq!(extract_original(&child,Attachment::Placed,"old",CAP,&ctx).unwrap().name,"old - 原件.clip");
    let changed=Arc::make_mut(child.assets.get_mut(PLACED).unwrap());
    changed[512]^=0x80;
    assert!(io::from_bytes(changed,CAP,&ctx).is_ok());
    assert!(extract_original(&child,Attachment::Placed,"old",CAP,&ctx).is_err());
    assert_eq!(extract_content(&host,id,CAP,&ctx).unwrap().data,data);
    assert!(edit_source(&host,id,data.len()-1,&ctx).is_err());
}

#[test]
fn selecting_an_embedded_comp_counts_the_same_large_source_only_once(){
    use canvas::history::comps::{Book,Flags};
    let ctx=Context::standalone();
    let mut s=Source::from_bytes(archive(),"sample",CAP,&ctx).unwrap();
    let mut book=Book::default();
    let version=book.add(&mut s.doc,"检查共享数据","",Flags::ALL).unwrap();
    book.save(&mut s.doc).unwrap();
    let cost=memory(&s.doc,CAP,&ctx).unwrap();
    assert_eq!(s.resident(CAP,&ctx).unwrap(),cost);
    let (plain,_)=s.composite(cost+MIB,&ctx).unwrap();
    let (variant,_)=comps::image(&s,Some(version),cost+MIB,1,&ctx).unwrap();
    assert_eq!(plain.pixel(1,2),variant.pixel(1,2));
    assert!(comps::image(&s,Some(version),cost-1,1,&ctx).is_err());
}
