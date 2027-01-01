use super::*;
use base64::{Engine,engine::general_purpose::{STANDARD,STANDARD_NO_PAD}};
use image::{ImageDecoder,ImageReader,metadata::Orientation};
use mousedraw_workset::buffered_input;
use std::io::{self,Cursor,Read,Seek,SeekFrom,Write};

const ENCODING:&str="精修工程中的图片 Base64 数据错误";
const MIME:&str="工程声明的图片类型与实际内容不一致";

struct Input<'a>{
    raw:Cursor<&'a [u8]>,
    ctx:&'a Context,
}
impl Read for Input<'_>{
    fn read(&mut self,out:&mut [u8])->io::Result<usize>{
        self.ctx.checkpoint().map_err(io::Error::other)?;
        let len=out.len().min(128<<10);
        self.raw.read(&mut out[..len])
    }
}
impl Seek for Input<'_>{
    fn seek(&mut self,at:SeekFrom)->io::Result<u64>{self.raw.seek(at)}
}

pub(super) fn check(data:&Bytes,info:ImageInfo,room:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    let format=match info.mime{
        "image/png"=>image::ImageFormat::Png,
        "image/jpeg"=>image::ImageFormat::Jpeg,
        "image/bmp"=>image::ImageFormat::Bmp,
        "image/webp"=>image::ImageFormat::WebP,
        "image/gif"=>image::ImageFormat::Gif,
        _=>return Err(MIME.into()),
    };
    let mut input=Input{raw:Cursor::new(data.as_ref()),ctx};
    let mut reader=ImageReader::with_format(buffered_input(&mut input),format);
    let mut limits=image::Limits::default();
    limits.max_image_width=Some(16384);limits.max_image_height=Some(16384);
    limits.max_alloc=Some(room as u64);
    reader.limits(limits);
    let mut decoder=reader.into_decoder().map_err(|_|INVALID_IMAGE)?;
    let (w,h)=decoder.dimensions();
    let mut size=[w,h];
    let turn=decoder.orientation().map_err(|_|INVALID_IMAGE)?;
    if matches!(turn,Orientation::Rotate90|Orientation::Rotate270|Orientation::Rotate90FlipH|Orientation::Rotate270FlipH){
        size.swap(0,1);
    }
    if size!=info.size{return Err(DIMENSIONS.into());}
    let bytes=usize::try_from(decoder.total_bytes()).map_err(|_|BUDGET)?;
    if bytes.saturating_mul(2).saturating_add(256<<10)>room{return Err(BUDGET.into());}
    let mut pixels=Vec::new();
    pixels.try_reserve_exact(bytes).map_err(|_|BUDGET)?;
    pixels.resize(bytes,0u8);
    let result=decoder.read_image(&mut pixels);
    ctx.checkpoint()?;
    result.map_err(|_|INVALID_IMAGE.into())
}

fn decode(url:String,w:&mut Work<'_>)->Result<(Bytes,ImageInfo)>{
    let end=url.as_bytes().iter().take(72).position(|&b|b==b',').ok_or(EMBED)?;
    let prefix=url[..end].to_ascii_lowercase();
    let mime=match prefix.as_str(){
        "data:image/png;base64"=>"image/png",
        "data:image/jpg;base64"|"data:image/jpeg;base64"=>"image/jpeg",
        "data:image/webp;base64"=>"image/webp",
        "data:image/bmp;base64"=>"image/bmp",
        "data:image/gif;base64"=>"image/gif",
        _=>return Err(EMBED.into()),
    };
    let mut raw=url.into_bytes();
    let initial=raw.len();
    let mut n=0usize;
    for i in end+1..raw.len(){
        if i%(256<<10)==0{w.ctx.checkpoint()?;}
        let byte=raw[i];
        if !matches!(byte,b'\r'|b'\n'|b'\t'|b' '){raw[n]=byte;n+=1;}
    }
    raw.truncate(n);
    if n==0||n%4==1{return Err(ENCODING.into());}
    if n>MAX_IMAGE.div_ceil(3)*4{return Err(OVERSIZE.into());}
    let cap=n.div_ceil(4)*3;
    w.claim(cap*2+256)?;
    let mut decoded=Vec::new();
    decoded.try_reserve_exact(cap).map_err(|_|BUDGET)?;
    decoded.resize(cap,0);
    let mut pos=0;
    for chunk in raw.chunks(128<<10){
        w.ctx.checkpoint()?;
        if pos+chunk.len()/4*3<cap&&chunk.contains(&b'='){return Err(ENCODING.into());}
        let engine=if chunk.len()%4==0{&STANDARD}else{&STANDARD_NO_PAD};
        pos+=engine.decode_slice(chunk,&mut decoded[pos..]).map_err(|_|ENCODING)?;
    }
    if pos>MAX_IMAGE{return Err(OVERSIZE.into());}
    decoded.truncate(pos);
    drop(raw);
    // Only original, owned JSON strings enter this path. The input scanner
    // already charged their entire length before allocating the value.
    w.left+=initial;
    let raw:Bytes=decoded.into();
    w.left+=cap;
    let (info,safe)=raster::clean(&raw,w)?;
    if info.mime!=mime{return Err(MIME.into());}
    Ok((safe,info))
}

pub(super) struct Import{
    pub doc:Document,
    pixels:u64,
}
impl Import{
    pub fn new()->Result<Self>{
        Ok(Self{doc:Document::new(1,1,mousedraw_canvas::Depth::Eight)?,pixels:0})
    }
    pub fn load(&mut self,value:Value,w:&mut Work<'_>)->Result<(Value,ImageInfo)>{
        let Value::String(src)=value else{return Err(EMBED.into());};
        let (bytes,info)=decode(src,w)?;
        self.pixels+=u64::from(info.size[0])*u64::from(info.size[1]);
        if self.pixels>MAX_PIXELS{return Err(OVERSIZE.into());}
        check(&bytes,info,w.left,w.ctx)?;
        let i=self.doc.assets.len();
        self.doc.assets.insert(format!("mds1.asset.{i}"),bytes);
        Ok((json!(i),info))
    }
}

/// A reserved control key cannot occur in a cleaned user map. Resolve it
/// only against this export's private encoder, including legacy aliases.
pub(super) fn slot(id:&Value)->Result<Value>{
    Ok(json!({"\u{0000}":id.as_u64().ok_or(MISSING)?}))
}
fn checked_slot(v:&Value)->Option<u64>{
    v.as_object().filter(|map|map.len()==1)?.get("\0")?.as_u64()
}
struct Output<'a>{
    root:&'a Document,
    types:BTreeMap<u64,ImageInfo>,
    bytes:usize,
    pixels:u64,
    budget:usize,
    ctx:&'a Context,
}
impl Output<'_>{
    fn media(&mut self,i:u64)->Result<ImageInfo>{
        let data=self.root.assets.get(&format!("mds1.asset.{i}")).ok_or(MISSING)?;
        self.bytes=self.bytes.saturating_add(data.len().div_ceil(3)*4+32);
        if self.bytes>MAX_JSON{return Err(OVERSIZE.into());}
        let info=if let Some(t)=self.types.get(&i){*t}else{
            let info=image_info_with_context(data,self.ctx)?;
            self.pixels+=u64::from(info.size[0])*u64::from(info.size[1]);
            if self.pixels>MAX_PIXELS{return Err(OVERSIZE.into());}
            check(data,info,self.budget,self.ctx)?;
            self.types.insert(i,info);info
        };
        Ok(info)
    }
    fn preflight(&mut self,value:&Value)->Result<()>{
        if let Some(i)=checked_slot(value){self.media(i)?;return Ok(());}
        match value{
            Value::Object(map)=>{for row in map.values(){self.preflight(row)?;}}
            Value::Array(rows)=>{for row in rows{self.preflight(row)?;}}
            _=>{}
        }
        Ok(())
    }
    fn emit(&self,value:&Value,out:&mut store::Text,scratch:&mut [u8])->Result<()>{
        if let Some(i)=checked_slot(value){
            let data=self.root.assets.get(&format!("mds1.asset.{i}")).ok_or(MISSING)?;
            let mime=self.types.get(&i).ok_or(MISSING)?.mime;
            write!(out,"\"data:{mime};base64,").map_err(|_|BUDGET)?;
            for chunk in data.chunks(3*8192){
                self.ctx.checkpoint()?;
                let n=STANDARD.encode_slice(chunk,scratch).map_err(|_|ENCODING)?;
                out.write_all(&scratch[..n]).map_err(|_|BUDGET)?;
            }
            out.write_all(b"\"").map_err(|_|BUDGET)?;
            return Ok(());
        }
        match value{
            Value::Object(map)=>{
                out.write_all(b"{").map_err(|_|BUDGET)?;
                for (n,(name,item)) in map.iter().enumerate(){
                    if n!=0{out.write_all(b",").map_err(|_|BUDGET)?;}
                    serde_json::to_writer(&mut *out,name).map_err(|_|BUDGET)?;
                    out.write_all(b":").map_err(|_|BUDGET)?;
                    self.emit(item,out,scratch)?;
                }
                out.write_all(b"}").map_err(|_|BUDGET)?;
            }
            Value::Array(rows)=>{
                out.write_all(b"[").map_err(|_|BUDGET)?;
                for (n,item) in rows.iter().enumerate(){
                    if n!=0{out.write_all(b",").map_err(|_|BUDGET)?;}
                    self.emit(item,out,scratch)?;
                }
                out.write_all(b"]").map_err(|_|BUDGET)?;
            }
            _=>serde_json::to_writer(&mut *out,value).map_err(|_|BUDGET)?,
        }
        Ok(())
    }
}
pub(super) fn encode(doc:&Document,root:&Value,w:&mut Work<'_>)->Result<Vec<u8>>{
    w.claim((32<<10)+doc.assets.len()*96)?;
    let mut writer=Output{root:doc,types:BTreeMap::new(),bytes:0,pixels:0,budget:w.left,ctx:w.ctx};
    writer.preflight(root)?;
    let mut out=store::Text{raw:vec![],cap:MAX_JSON.min(w.left)};
    if writer.bytes>out.cap{return Err(BUDGET.into());}
    out.raw.try_reserve_exact(writer.bytes).map_err(|_|BUDGET)?;
    let mut scratch=vec![0u8;32<<10];
    writer.emit(root,&mut out,&mut scratch)?;
    w.ctx.checkpoint()?;
    Ok(out.raw)
}

#[test]
fn buffered_validation_still_splits_large_reads_and_checks_stop_after_seek() {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = Context::from_stop(stop.clone());
    let data: Vec<u8> = (0..300_000).map(|n| (n % 251) as u8).collect();
    let mut src = Input { raw: Cursor::new(data.as_slice()), ctx: &ctx };
    let mut input = buffered_input(&mut src);
    let mut out = vec![0; 256 << 10];
    let n = input.read(&mut out).unwrap();
    assert_eq!(n, 128 << 10);
    assert_eq!(&out[..n], &data[..n]);
    input.seek(SeekFrom::Start(23)).unwrap();
    input.read_exact(&mut out[..3]).unwrap();
    assert_eq!(&out[..3], &data[23..26]);
    assert_eq!(input.seek(SeekFrom::Current(-2)).unwrap(), 24);
    input.read_exact(&mut out[..13]).unwrap();
    assert_eq!(&out[..13], &data[24..37]);
    stop.store(true, Ordering::Release);
    input.rewind().unwrap();
    assert!(input.read_exact(&mut out[..1]).is_err());
}
