//! Independent tiny file builder. No database library, image sample or
//! external editor is needed, and nothing is written to disk.
use super::*;
use flate2::{Compression,write::ZlibEncoder};
use mousedraw_canvas::Blend;
use std::io::Write;
mod storage;

const CAP:usize=48*MIB;
const PAGE:usize=4096;
const PAINT:&str="extrnlid0123456789abcdef0123456789abcdef";
const MASK:&str="extrnlidabcdef0123456789abcdef0123456789";

fn put32(buf:&mut [u8],i:usize,n:usize){buf[i..i+4].copy_from_slice(&(n as u32).to_be_bytes());}
fn put64(buf:&mut [u8],i:usize,n:usize){buf[i..i+8].copy_from_slice(&(n as u64).to_be_bytes());}
fn var(n:usize)->Vec<u8>{
    if n<128{return vec![n as u8];}
    let mut result=var(n>>7);
    *result.last_mut().unwrap()|=128;
    result.push((n&127)as u8);
    result
}
enum V<'a>{Null,I(i64),F(f64),T(&'a str),B(&'a [u8])}
use V::*;
fn row(fields:&[V<'_>])->Vec<u8>{
    let mut header=vec![];
    let mut data=vec![];
    for field in fields{
        let serial=match field{
            Null=>0,
            I(0)=>8,I(1)=>9,
            I(n)=>{data.extend(n.to_be_bytes());6}
            F(n)=>{data.extend(n.to_be_bytes());7}
            T(s)=>{data.extend(s.as_bytes());13+2*s.len()}
            B(s)=>{data.extend_from_slice(s);12+2*s.len()}
        };
        header.extend(var(serial));
    }
    let mut length=header.len()+1;
    while header.len()+var(length).len()!=length{length=header.len()+var(length).len();}
    let mut bytes=var(length);
    bytes.extend(header);
    bytes.extend(data);
    bytes
}
fn leaf(page:&mut [u8],base:usize,records:&[Vec<u8>]){
    page[base]=13;
    page[base+3..base+5].copy_from_slice(&(records.len() as u16).to_be_bytes());
    let mut end=PAGE;
    for (i,record) in records.iter().enumerate(){
        let mut cell=var(record.len());
        cell.extend(var(i+1));
        cell.extend_from_slice(record);
        end-=cell.len();
        let p=base+8+2*i;
        page[p..p+2].copy_from_slice(&(end as u16).to_be_bytes());
        page[end..end+cell.len()].copy_from_slice(&cell);
    }
    assert!(end>=base+8+records.len()*2);
    page[base+5..base+7].copy_from_slice(&(end as u16).to_be_bytes());
}
fn database(tables:&[(&str,&str,Vec<Vec<u8>>)])->Vec<u8>{
    let pages=1+tables.len();
    let mut data=vec![0;pages*PAGE];
    data[..16].copy_from_slice(b"SQLite format 3\0");
    data[16..18].copy_from_slice(&(PAGE as u16).to_be_bytes());
    data[18..24].copy_from_slice(&[1,1,0,64,32,32]);
    for (at,n) in [(24,1),(28,pages),(40,1),(44,4),(56,1),(92,1),(96,3045000)]{put32(&mut data,at,n);}
    let mut names=vec![];
    for (i,(name,fields,records)) in tables.iter().enumerate(){
        let sql=format!("CREATE TABLE [{name}] ({fields})");
        names.push(row(&[T("table"),T(name),T(name),I((i+2)as i64),T(&sql)]));
        leaf(&mut data[(i+1)*PAGE..(i+2)*PAGE],0,records);
    }
    leaf(&mut data[..PAGE],100,&names);
    data
}

fn tag(out:&mut [u8],at:usize,name:&str){
    put32(out,at,name.len());
    for (i,c) in name.bytes().enumerate(){out[at+5+i*2]=c;}
}
fn descriptor(bytes:usize,kind:[usize;3],opaque:bool)->Vec<u8>{
    let mut out=vec![0;198];
    for (i,n) in [(0,16),(4,102),(8,42),(12,38),(38,131),(42,2),(46,1),(50,1),
        (54,kind[0]),(62,kind[1]),(66,kind[2]),(144,usize::from(opaque)),(186,1),(194,bytes)]{
        put32(&mut out,i,n);
    }
    tag(&mut out,16,"Parameter");
    tag(&mut out,118,"InitColor");
    tag(&mut out,160,"BlockSize");
    out
}
fn tile(raw:&[u8])->Vec<u8>{
    let mut deflater=ZlibEncoder::new(Vec::new(),Compression::fast());
    deflater.write_all(raw).unwrap();
    let compressed=deflater.finish().unwrap();
    let n=compressed.len();
    let mut bytes=vec![0;112+n];
    tag(&mut bytes,4,"BlockDataBeginChunk");
    tag(&mut bytes,74+n,"BlockDataEndChunk");
    for (at,v) in [(0,n+112),(46,0),(50,raw.len()),(54,256),(58,256),(62,1),(66,n+4)]{
        put32(&mut bytes,at,v);
    }
    bytes[70..74].copy_from_slice(&(n as u32).to_le_bytes());
    bytes[74..74+n].copy_from_slice(&compressed);
    bytes
}
fn wrap(db:&[u8],payloads:&[(&str,Vec<u8>)])->Vec<u8>{
    let mut out=vec![0;80];
    out[..8].copy_from_slice(b"CSFCHUNK");
    out[24..32].copy_from_slice(b"CHNKHead");
    for (i,n) in [(16,24),(32,40),(40,256),(56,16)]{put64(&mut out,i,n);}
    for (key,bytes) in payloads{
        out.extend(b"CHNKExta");
        out.extend(((56+bytes.len())as u64).to_be_bytes());
        out.extend(40u64.to_be_bytes());
        out.extend(key.as_bytes());
        out.extend((bytes.len()as u64).to_be_bytes());
        out.extend(bytes);
    }
    let offset=out.len();
    put64(&mut out,48,offset);
    out.extend(b"CHNKSQLi");
    out.extend((db.len()as u64).to_be_bytes());
    out.extend(db);
    out.extend(b"CHNKFoot");
    out.extend(0u64.to_be_bytes());
    let length=out.len();
    put64(&mut out,8,length);
    out
}
fn png()->Vec<u8>{
    let mut pixels=Tiles::default();
    pixels.row_mut(0,0,1)[0]=[65535,0,0,65535];
    crate::clipboard::encode(crate::clipboard::Format::Png,[1,1],Depth::Eight,&pixels,CAP,&Context::standalone()).unwrap()
}
fn sample(preview:bool,cycle:bool,depth:i64)->Vec<u8>{
    fixture(preview.then(png),cycle,depth,false)
}
fn fixture(preview:Option<Vec<u8>>,cycle:bool,depth:i64,unsupported:bool)->Vec<u8>{
    let mut raw=vec![0;5*65536];
    raw[1]=128;
    raw[65536+4..65536+8].copy_from_slice(&[29,57,123,7]);
    raw[65536+8..65536+12].copy_from_slice(&[7,1,8,9]);
    raw[130]=255;
    raw[65536+4*130+2]=237;
    let paint=tile(&raw);
    let mut cover=vec![255;65536];
    cover[0]=42;
    cover[129]=13;
    let mask=tile(&cover);
    let attrs=descriptor(paint.len(),[33,4,5],false);
    let mask_attr=descriptor(mask.len(),[1,0,1],true);
    let mut tables=vec![
        ("Canvas","MainId, CanvasWidth, CanvasHeight, CanvasResolution, CanvasRootFolder, CanvasCurrentLayer, CanvasChannelBytes",
            vec![row(&[I(4),I(130),I(2),F(300.),I(10),I(22),I(depth)])]),
        ("Layer","MainId, LayerName, LayerType, LayerFolder, LayerNextIndex, LayerFirstChildIndex, LayerRenderMipmap, LayerLayerMaskMipmap, LayerVisibility, LayerSelect, LayerOffsetX, LayerMaskOffsetX, LayerOpacity, LayerComposite, LayerLock, CanvasId",
            vec![
                row(&[I(10),T("root"),I(0),I(1),I(0),I(20)]),
                row(&[I(20),T("纸张"),I(1584),I(0),I(21),I(0)]),
                row(&[I(21),T("折叠组"),I(0),I(17),I(0),I(22),I(0),I(0),I(1),Null,Null,Null,I(256),I(30)]),
                row(&[I(22),T("彩色图层"),I(1),I(0),I(if cycle{22}else if unsupported{23}else{0}),I(0),I(8),I(9),I(3),I(256),I(-1),I(1),I(128),I(2),I(16),I(4)]),
            ]),
        ("Mipmap","MainId, BaseMipmapInfo",vec![row(&[I(8),I(11)]),row(&[I(9),I(12)])]),
        ("MipmapInfo","MainId, Offscreen",vec![row(&[I(11),I(70)]),row(&[I(12),I(71)])]),
        ("Offscreen","MainId, Attribute, BlockData",vec![row(&[I(70),B(&attrs),B(PAINT.as_bytes())]),row(&[I(71),B(&mask_attr),T(MASK)])]),
    ];
    if unsupported{tables[1].2.push(row(&[I(23),T("专用效果"),I(4096),I(0),I(0),I(0)]));}
    if let Some(data)=preview{tables.push(("CanvasPreview","ImageData, CanvasId",vec![row(&[B(&data),I(4)])]));}
    wrap(&database(&tables),&[(PAINT,paint),(MASK,mask)])
}

#[test]
fn separated_alpha_and_mask_move_independently_and_survive_native_save(){
    let ctx=Context::standalone();
    let source=sample(true,false,1);
    let imported=open(&mut Cursor::new(&source),Mode::Layers,CAP,&ctx).unwrap();
    let doc=imported.doc;
    assert_eq!(doc.dimensions(),[130,2]);
    assert_eq!(doc.dpi,300.);
    assert_eq!(doc.active,22);
    assert_eq!(doc.layers.len(),3);
    assert_eq!(doc.layers[0].id,20);
    assert!(doc.layers[0].locked);
    let group=doc.layer(21).unwrap();
    assert!(group.group&&group.passthrough&&!group.expanded);
    let paint=doc.active_layer();
    assert_eq!(paint.parent,Some(21));
    assert_eq!(paint.opacity,32768);
    assert!(paint.alpha_lock&&paint.mask_enabled&&paint.mask_linked);
    assert_eq!(paint.blend,Blend::Multiply);
    assert_eq!(paint.pixels.pixel(0,0),[123*257,57*257,29*257,128*257]);
    assert_eq!(paint.pixels.pixel(1,0),[8*257,257,7*257,0]);
    assert_eq!(paint.pixels.pixel(129,0),[237*257,0,0,65535]);
    assert_eq!(paint.mask_weight(0,0),42*257);
    assert_eq!(paint.mask_weight(129,0),13*257);
    assert_eq!(doc.assets[ORIGINAL_KEY].as_ref(),source.as_slice());
    assert_eq!(doc.assets[PREVIEW].as_ref(),png().as_slice());
    let native=mousedraw_mds::encode(&doc,1,&ctx).unwrap();
    let copy=mousedraw_mds::decode_with_limit(&native,CAP,&ctx).unwrap();
    assert_eq!(copy.assets,doc.assets);
    assert_eq!(copy.active_layer().mask_weight(129,0),13*257);
    assert_eq!(copy.active_layer().pixels.pixel(1,0),[8*257,257,7*257,0]);
}
#[test]
fn preview_is_a_real_static_image_and_fallback_is_explicit(){
    let ctx=Context::standalone();
    let source=sample(true,false,1);
    assert_eq!(preview(&mut Cursor::new(&source),CAP,&ctx).unwrap(),png());
    for (data,mode) in [(source,Mode::Merged),(sample(true,true,1),Mode::Layers),(sample(true,false,2),Mode::Layers)]{
        let out=open(&mut Cursor::new(&data),mode,CAP,&ctx).unwrap();
        assert_eq!(out.doc.dimensions(),[1,1]);
        assert_eq!(out.doc.layers.len(),1);
        assert_eq!(out.doc.active_layer().pixels.pixel(0,0),[65535,0,0,65535]);
        assert!(out.warnings.iter().any(|w|w.contains("合成预览")));
        assert_eq!(out.doc.assets[ORIGINAL_KEY].as_ref(),data.as_slice());
    }
}
#[test]
fn corrupt_mask_cannot_publish_unmasked_content(){
    let ctx=Context::standalone();
    for available in [true,false]{
        let mut data=sample(available,false,1);
        let at=data.windows(40).position(|s|s==MASK.as_bytes()).unwrap()+40+8+74;
        data[at]^=255;
        let result=open(&mut Cursor::new(&data),Mode::Layers,CAP,&ctx);
        if available{assert_eq!(result.unwrap().doc.dimensions(),[1,1]);}
        else{assert!(result.is_err());}
    }
}
#[test]
fn bounded_outer_offsets_and_database_pages_reject_partial_files(){
    let ctx=Context::standalone();
    let source=sample(false,false,1);
    assert!(open(&mut Cursor::new(&source),Mode::Layers,4096,&ctx).is_err());
    for at in [0,8,16,24,32,48,80,88,96,104,source.len()-1]{
        let mut invalid=source.clone();
        invalid[at]^=255;
        assert!(open(&mut Cursor::new(invalid),Mode::Layers,CAP,&ctx).is_err());
    }
    let db=number(&source,48).unwrap() as usize+16;
    for at in [db,db+16,db+18,db+21,db+100,db+PAGE,db+PAGE+8]{
        let mut invalid=source.clone();
        invalid[at]^=255;
        assert!(open(&mut Cursor::new(invalid),Mode::Layers,CAP,&ctx).is_err());
    }
    let mut footer=source.clone();
    footer.extend(b"SQLite format 3\0");
    let n=footer.len();put64(&mut footer,8,n);
    assert!(open(&mut Cursor::new(footer),Mode::Layers,CAP,&ctx).is_err());
}
#[test]
fn gray_bitonal_and_packed_mask_use_their_own_sample_layouts(){
    let ctx=Context::standalone();
    let mut gray=vec![0;131072];
    gray[0]=31;gray[65536]=232;
    let mut mono=vec![0;16384];mono[0]=192;mono[8192]=128;
    let mut mask=vec![0;8192];mask[0]=128;
    for (kind,data,expected,second) in [
        ([17,1,2],gray,[232*257,232*257,232*257,31*257],[0;4]),
        ([17,1,1],mono,[65535;4],[0,0,0,65535]),
        ([1,0,1],mask,[0,0,0,65535],[0;4])
    ]{
        let encoded=tile(&data);
        let packet=Blob{at:0,len:encoded.len()};
        let archive=Archive{length:packet.len,database:packet,blocks:BTreeMap::from([(PAINT.as_bytes().try_into().unwrap(),packet)])};
        let mut work=Budget::new(CAP,&ctx).unwrap();
        let screen=blocks::Screen::parse(&descriptor(packet.len,kind,false),PAINT.as_bytes(),&mut work).unwrap();
        let (pixels,_)=blocks::decode(&mut Cursor::new(encoded),&archive,&screen,kind[0]==1,[2,1],[0,0],&mut work).unwrap();
        assert_eq!(pixels.pixel(0,0),expected);
        assert_eq!(pixels.pixel(1,0),second);
    }
}
