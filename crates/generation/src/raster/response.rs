//! Accept a single still image, never a path from the service. Bound the
//! central directory *before* passing it to the ZIP parser and stream only the
//! selected image. No archive entry is ever written to disk.
use super::*;
use std::io::{Cursor,Read};
use base64::{Engine as _,engine::general_purpose::STANDARD as B64};

const INVALID:&str="生成服务没有返回有效静态图片，未重新提交";
const ZIP:&str="候选压缩包异常，未解包到磁盘";
fn word(d:&[u8],i:usize)->Result<u16>{
    Ok(u16::from_le_bytes(d.get(i..i+2).ok_or(ZIP)?.try_into().map_err(|_|ZIP)?))
}
fn number(d:&[u8],i:usize)->Result<usize>{
    Ok(u32::from_le_bytes(d.get(i..i+4).ok_or(ZIP)?.try_into().map_err(|_|ZIP)?)as usize)
}
fn probe(bytes:&[u8])->Result<usize>{
    let first=bytes.len().saturating_sub(65535+22);
    let end=bytes[first..].windows(4).rposition(|b|b==b"PK\x05\x06").ok_or(ZIP)?+first;
    if end+22+usize::from(word(bytes,end+20)?)!=bytes.len()||number(bytes,end+4)?!=0{return Err(ZIP.into());}
    let count=usize::from(word(bytes,end+10)?);
    let mut pos=number(bytes,end+16)?;
    let len=number(bytes,end+12)?;
    if !(1..=32).contains(&count)||usize::from(word(bytes,end+8)?)!=count||len>128<<10||pos.checked_add(len)!=Some(end){
        return Err(ZIP.into());
    }
    let mut total=0usize;
    for _ in 0..count{
        if pos+46>end||&bytes[pos..pos+4]!=b"PK\x01\x02"||word(bytes,pos+8)?&1!=0
            ||!matches!(word(bytes,pos+10)?,0|8)||word(bytes,pos+34)?!=0{
            return Err(ZIP.into());
        }
        let name=usize::from(word(bytes,pos+28)?);
        let local=number(bytes,pos+42)?;
        if name>1024||local>=pos||bytes.get(local..local+4)!=Some(b"PK\x03\x04"){return Err(ZIP.into());}
        total=total.checked_add(number(bytes,pos+24)?).ok_or(ZIP)?;
        if total>128*MIB||number(bytes,pos+20)?>bytes.len(){return Err(ZIP.into());}
        pos+=46+name+usize::from(word(bytes,pos+30)?)+usize::from(word(bytes,pos+32)?);
    }
    if pos!=end{return Err(ZIP.into());}
    Ok(count)
}
fn extract(data:&[u8],budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let count=probe(data)?;
    let mut ar=zip::ZipArchive::new(Cursor::new(data)).map_err(|_|ZIP)?;
    if ar.len()!=count{return Err(ZIP.into());}
    for i in 0..count{
        ctx.checkpoint()?;
        let mut f=ar.by_index(i).map_err(|_|ZIP)?;
        if f.enclosed_name().is_none()||f.name().contains(['\\',':'])||f.is_symlink(){return Err(ZIP.into());}
        let ext=f.name().rsplit_once('.').map_or(String::new(),|(_,s)|s.to_ascii_lowercase());
        if f.is_dir()||!matches!(ext.as_str(),"png"|"webp"|"jpg"|"jpeg"){continue;}
        let size=usize::try_from(f.size()).map_err(|_|ZIP)?;
        if size==0||size>budget.min(MAX_REPLY){return Err(BUDGET.into());}
        let mut out=buf(size,0u8)?;
        for block in out.chunks_mut(512<<10){ctx.checkpoint()?;f.read_exact(block).map_err(|_|ZIP)?;}
        // Force CRC verification and reject a stream exceeding its metadata.
        if f.read(&mut [0u8;1]).map_err(|_|ZIP)?!=0{return Err(ZIP.into());}
        return Ok(out);
    }
    Err(INVALID.into())
}
pub fn response_image(raw:Vec<u8>,budget:usize,ctx:&Context)->Result<Bytes>{
    ctx.checkpoint()?;
    if raw.is_empty()||raw.len()>MAX_REPLY{return Err(INVALID.into());}
    let room=reserve(budget,raw.len())?;
    let data=if raw.starts_with(b"PK\x03\x04"){
        extract(&raw,room,ctx)?
    }else if raw.iter().find(|x|!x.is_ascii_whitespace())==Some(&b'{'){
        // Avoid building an arbitrary tree or surfacing account-related errors.
        #[derive(Deserialize)]struct Picture<'a>{image:&'a str}
        #[derive(Deserialize)]struct Reply<'a>{#[serde(borrow)]images:[Picture<'a>;1]}
        let res:Reply<'_>=serde_json::from_slice(&raw).map_err(|_|INVALID)?;
        if res.images[0].image.len()>room{return Err(BUDGET.into());}
        B64.decode(res.images[0].image).map_err(|_|INVALID)?
    }else{return verified(&raw,room,ctx);};
    drop(raw);
    verified(&data,reserve(budget,data.len())?,ctx)
}
/// Decode once under a hard budget and re-encode pixels without EXIF,
/// account details or embedded prompts before keeping a candidate.
pub fn verified(data:&[u8],budget:usize,ctx:&Context)->Result<Bytes>{
    ctx.checkpoint()?;
    if data.len()>MAX_REPLY{return Err(BUDGET.into());}
    let info=mousedraw_refine::image_info_with_context(data,ctx).map_err(|_|INVALID)?;
    if !matches!(info.mime,"image/png"|"image/jpeg"|"image/webp"){return Err(INVALID.into());}
    let depth=if info.mime=="image/png"&&data.get(24)==Some(&16){Depth::Sixteen}else{Depth::Eight};
    let plane=Plane::decode(data,whole(info.size),budget,ctx)?;
    ctx.checkpoint()?;
    plane.png(depth,reserve(budget,plane.bytes())?,ctx)
}
