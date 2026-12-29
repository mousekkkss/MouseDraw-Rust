//! Existing editable layer rows and compressed pattern attachments. The
//! renderer accepts only bytes addressed by the current document.
use super::*;
use std::io::{Read,Write};
use flate2::{bufread::ZlibDecoder,write::ZlibEncoder,Compression};
use base64::{Engine,engine::general_purpose::STANDARD};
use sha2::{Sha256,Digest};
use mousedraw_canvas::effect::OLD_ROW;
const PARTS:&str="mds1.parts";
const LIMIT:usize=(64<<20)+65536;
fn key(n:usize)->String{format!("mds1.asset.{n}")}
fn row(l:&Layer)->Result<Value>{
    let Some(s)=l.metadata.get(OLD_ROW)else{return Ok(serde_json::json!({}))};
    if s.len()>8<<20{return Err("图层描述过大，已保留当前像素".into());}
    let v:Value=serde_json::from_str(s).map_err(|_|"图层参数损坏")?;
    if !v.is_object(){return Err("图层参数无效".into());}
    Ok(v)
}
pub fn open(l:&Layer)->Result<Spec>{Spec::from_value(row(l)?["gradient"].take())}
fn replace(l:&mut Layer,model:Option<Value>)->Result<()>{
    let mut v=row(l)?;
    let obj=v.as_object_mut().ok_or("图层参数无效")?;
    if let Some(m)=model{obj.insert("gradient".into(),m);}else{obj.remove("gradient");}
    if obj.is_empty(){l.metadata.remove(OLD_ROW);return Ok(());}
    let data=v.to_string();
    if data.len()>8<<20{return Err("图层参数超出工程容量".into());}
    l.metadata.insert(OLD_ROW.into(),data.into());
    Ok(())
}
pub fn save(l:&mut Layer,spec:&Spec)->Result<()>{
    let mut spec=spec.clone();spec.validate()?;
    if let Some(Material::Pattern(fill))=&spec.fill&&fill.tile.attachment.is_none(){
        return Err("保存图案填充前须嵌入原图".into());
    }
    replace(l,Some(serde_json::to_value(spec).map_err(|e|e.to_string())?))
}
pub fn detach(l:&mut Layer)->Result<()>{
    if l.metadata.contains_key(OLD_ROW){replace(l,None)?;}
    Ok(())
}
pub fn project(l:&mut Layer,layer_only:bool,mut map:impl FnMut([f64;2])->[f64;2])->Result<()>{
    if !mousedraw_canvas::effect::gradient(l){return Ok(());}
    let mut spec=open(l)?;
    if layer_only&&matches!(&spec.fill,Some(Material::Pattern(p)) if !p.linked){return Ok(());}
    for p in [&mut spec.start,&mut spec.end,&mut spec.axis]{*p=map((*p).into()).into();}
    save(l,&spec)
}
fn sizes(doc:&Document)->Result<Vec<Vec<usize>>>{
    let Some(raw)=doc.metadata.get(PARTS)else{return Ok(Vec::new());};
    if raw.len()>8<<20{return Err("工程附件目录过大".into());}
    let index:Vec<Vec<usize>>=serde_json::from_str(raw).map_err(|_|"工程附件目录损坏")?;
    if index.len()>2048||index.iter().enumerate().any(|(i,sizes)|{
        sizes.iter().try_fold(0usize,|n,x|n.checked_add(*x)).is_none_or(|total|
            doc.assets.get(&key(i)).is_none_or(|v|v.len()!=total))
    }){return Err("工程附件目录和图层不一致".into());}
    Ok(index)
}
fn intern(doc:&mut Document,bytes:Vec<u8>)->Result<usize>{
    let mut parts=sizes(doc)?;
    for i in 0..parts.len(){
        if doc.assets.get(&key(i)).is_some_and(|v|v.as_ref()==bytes.as_slice()){return Ok(i);}
    }
    let index=parts.len();
    if index>=2048||doc.assets.contains_key(&key(index)){return Err("工程无法加入新的图案附件".into());}
    let mut remaining=bytes.len();
    let mut lengths=Vec::new();
    while remaining>0{
        let n=remaining.min(256*1024);
        let count=if remaining==n+1{n-1}else{n};
        lengths.push(count);remaining-=count;
    }
    parts.push(lengths);
    let raw=serde_json::to_string(&parts).map_err(|e|e.to_string())?;
    doc.metadata.insert(PARTS.into(),raw.into());
    doc.assets.insert(key(index),bytes.into());
    Ok(index)
}
struct Capped{buffer:Vec<u8>,limit:usize}
impl Write for Capped{
    fn write(&mut self,buf:&[u8])->std::io::Result<usize>{
        if buf.len()>self.limit.saturating_sub(self.buffer.len()){
            return Err(std::io::Error::other("图案压缩后超过附件或内存上限"));
        }
        self.buffer.extend_from_slice(buf);Ok(buf.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
pub(super) fn encode(tile:&Swatch,pattern:&Tiles,w:&mut Work<'_>)->Result<Vec<u8>>{
    tile.area()?;
    w.reserve(512*1024+tile.width as usize*8)?;
    let target=Capped{buffer:Vec::new(),limit:(w.remaining()/2).min(LIMIT)};
    let mut writer=ZlibEncoder::new(target,Compression::new(3));
    let mut line=Vec::with_capacity(tile.width as usize*8);
    for y in 0..tile.height{
        if y%32==0{w.checkpoint()?;}
        line.clear();
        for x in (0..tile.width).step_by(SIDE){
            for p in pattern.row(x,y,tile.width){
                for c in p{line.extend_from_slice(&c.to_le_bytes());}
            }
        }
        writer.write_all(&line).map_err(|e|e.to_string())?;
    }
    let bytes=writer.finish().map_err(|e|e.to_string())?.buffer;
    w.reserve(bytes.len()*2)?;
    Ok(bytes)
}
pub fn embed(doc:&mut Document,spec:&mut Spec,pattern:&Tiles,w:&mut Work<'_>)->Result<()>{
    spec.validate()?;
    let Some(Material::Pattern(p))=&mut spec.fill else{return Err("没有图案填充".into());};
    let bytes=encode(&p.tile,pattern,w)?;
    let id=format!("md{:x}",Sha256::digest(&bytes));
    let index=intern(doc,bytes)?;
    p.tile.attachment=Some(index);p.tile.depth=Some(16);p.tile.data=None;p.tile.id=id;
    Ok(())
}
pub fn pattern_tile(doc:&Document,spec:&Spec,w:&mut Work<'_>)->Result<Option<Tiles>>{
    let Some(Material::Pattern(p))=&spec.fill else{return Ok(None);};
    let tile=&p.tile;tile.area()?;
    let payload;
    let bytes=if let Some(index)=tile.attachment{
        doc.assets.get(&key(index)).ok_or("当前图层的图案附件不存在")?.as_ref()
    }else if let Some(data)=&tile.data{
        w.reserve(data.len())?;
        payload=STANDARD.decode(data.as_bytes()).map_err(|_|"图案编码损坏")?;
        payload.as_slice()
    }else{return Err("请选择图案素材".into());};
    if bytes.len()<6||bytes.len()>LIMIT{return Err("图案压缩数据大小无效".into());}
    let high=tile.depth==Some(16);
    let bpp=if high{8}else{4};
    w.reserve(256*1024+tile.width as usize*bpp)?;
    let mut z=ZlibDecoder::new(bytes);
    let mut row=vec![0;tile.width as usize*bpp];
    let mut result=Tiles::default();
    for y in 0..tile.height{
        if y%32==0{w.checkpoint()?;}
        if y%EDGE==0{w.reserve(tile.width.div_ceil(EDGE)as usize*(PIXELS*8+96))?;}
        z.read_exact(&mut row).map_err(|_|"图案数据不完整")?;
        for x in (0..tile.width).step_by(SIDE){
            let dst=result.row_mut(x,y,tile.width);
            let pixels=row[x as usize*bpp..].chunks_exact(bpp);
            for (v,b) in dst.iter_mut().zip(pixels){
                *v=std::array::from_fn(|i|if high{u16::from_le_bytes([b[2*i],b[2*i+1]])}else{b[i]as u16*257});
            }
        }
    }
    if z.read(&mut[0]).map_err(|_|"图案校验失败")?!=0||z.total_in()!=bytes.len()as u64{return Err("图案数据长度与尺寸不符".into());}
    Ok(Some(result))
}
