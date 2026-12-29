//! Adobe ASL v2 style libraries. This module consumes memory buffers only.
//! External references, paths and actions are never resolved.
use super::*;
use descriptor::{Field,Fields,Reader,get};
use styles::{effect,options,exact,tileset::Pool};
use mousedraw_style::Style;

const MAGIC:&[u8;8]=b"\0\x028BSL\0\x03";
const INVALID:&str="样式库不完整，请选择 Photoshop 第 2 版 ASL 文件";
const SKIP:&str="跳过了损坏或包含不支持效果的样式";
const LARGE:&str="ASL 每次可处理 1 至 512 项，单项不能超过 16 MiB，文件不能超过 64 MiB";
const MAX:usize=64<<20;
const ROW:usize=16<<20;
#[derive(Clone,Debug)]
pub struct Entry{
    pub name:String,
    pub id:String,
    pub style:Style,
    pub opacity:u16,
    pub fill:u16,
    pub blend:Blend,
}
#[derive(Clone,Copy,Debug,Eq,PartialEq)]
pub enum Part{Full,Effects,Blend}
pub fn decode(bytes:&[u8],budget:usize,ctx:&Context)->Result<(Vec<Entry>,Vec<String>),String>{
    let (items,warnings)=decode_parts(bytes,budget,ctx)?;
    Ok((items.into_iter().map(|(entry,_)|entry).collect(),warnings))
}
pub type Parts=(Vec<(Entry,Part)>,Vec<String>);
pub fn decode_parts(bytes:&[u8],budget:usize,ctx:&Context)->Result<Parts,String>{
    let mut b=Budget::new(budget,ctx).map_err(|e|e.0)?;
    let values=library(bytes,&mut b).map_err(|e|e.0)?;
    Ok((values,b.warnings))
}
pub fn encode(entries:&[Entry],budget:usize,ctx:&Context)->Result<Vec<u8>,String>{
    let mut b=Budget::new(budget,ctx).map_err(|e|e.0)?;
    build(entries.iter().map(|e|(e,Part::Full)),&mut b).map_err(|e|e.0)
}
pub fn encode_parts(entries:&[(Entry,Part)],budget:usize,ctx:&Context)->Result<Vec<u8>,String>{
    let mut b=Budget::new(budget,ctx).map_err(|e|e.0)?;
    build(entries.iter().map(|(e,p)|(e,*p)),&mut b).map_err(|e|e.0)
}
fn block<'a>(input:&mut &'a [u8])->Res<&'a [u8]>{
    let (len,rest)=input.split_at_checked(4).ok_or(INVALID)?;
    let len=u32::from_be_bytes(len.try_into().map_err(|_|INVALID)?)as usize;
    let (bytes,rest)=rest.split_at_checked(len).ok_or(INVALID)?;
    *input=rest;
    Ok(bytes)
}
fn library(bytes:&[u8],b:&mut Budget<'_>)->Res<Vec<(Entry,Part)>>{
    if bytes.len()>MAX{return Err(LARGE.into());}
    let mut input=bytes.strip_prefix(MAGIC).ok_or(INVALID)?;
    let mut pool=Pool::default();
    pool.collect(block(&mut input)?,b)?;
    let (head,tail)=input.split_at_checked(4).ok_or(INVALID)?;
    let count=u32::from_be_bytes(head.try_into().map_err(|_|INVALID)?)as usize;
    input=tail;
    if !(1..=512).contains(&count){return Err(LARGE.into());}
    b.claim(count*1024)?;
    let mut out=Vec::with_capacity(count);
    for i in 0..count{
        b.ctx.checkpoint()?;
        let bytes=block(&mut input)?;
        if bytes.len()>ROW{return Err(LARGE.into());}
        let before=b.free;
        if bytes.len()>b.free/12{return Err(LIMIT.into());}
        match entry(bytes,i,&pool,b){
            Ok(item)=>{
                b.claim(bytes.len()*3+item.0.style.items.len()*2048)?;
                out.push(item);
            }
            Err(e)=>{
                b.ctx.checkpoint()?;
                if e.0==LIMIT{return Err(e);}
                b.free=before;
                b.warn(SKIP);
            }
        }
    }
    if let Some(mut rest)=input.strip_prefix(b"8BIMphry"){
        block(&mut rest)?;
        input=rest;
        b.warn("ASL 分组已按文件顺序展开");
    }
    if input.len()>3||input.iter().any(|n|*n!=0){return Err(INVALID.into());}
    if out.is_empty(){return Err("ASL 中没有可用的图层样式".into());}
    Ok(out)
}
fn entry(raw:&[u8],i:usize,pool:&Pool,b:&mut Budget<'_>)->Res<(Entry,Part)>{
    let mut r=Reader::presets(raw);
    let (_,identity)=r.descriptor().ok_or(INVALID)?;
    let (_,mut content)=r.descriptor().ok_or(INVALID)?;
    if r.remaining().len()>3||r.remaining().iter().any(|v|*v!=0){return Err(INVALID.into());}
    let mut name=styles::clean(get(&identity,"Nm  ").unwrap_or_default());
    if name.is_empty(){name=format!("样式 {}",i+1);}
    let id=styles::clean(get(&identity,"Idnt").unwrap_or_default());
    let effects=styles::object(&content,"Lefx");
    let options=styles::object(&content,"blendOptions");
    let part=match (effects.is_some(),options.is_some()){
        (true,true)=>Part::Full,(true,false)=>Part::Effects,(false,true)=>Part::Blend,_=>return Err(INVALID.into()),
    };
    let mut style=if let Some(f)=effects{effect::decode(f,pool,b)?}else{Style::default()};
    let (opacity,fill,blend)=if let Some(f)=options{options::decode(f,&mut style)?}else{(ONE,ONE,Blend::Normal)};
    style.validate()?;
    let style=exact::resolve(&mut content,style,pool,b);
    Ok((Entry{name,id,style,opacity,fill,blend},part))
}
fn build<'a>(entries:impl ExactSizeIterator<Item=(&'a Entry,Part)>,b:&mut Budget<'_>)->Res<Vec<u8>>{
    if !(1..=512).contains(&entries.len()){return Err(LARGE.into());}
    let mut pool=Pool::default();
    let mut rows=Vec::new();
    let mut names=std::collections::BTreeSet::new();
    let mut total=16;
    for (index,(item,part)) in entries.enumerate(){
        b.ctx.checkpoint()?;
        let mut id=styles::clean(&item.id);
        if id.is_empty()||!id.bytes().all(|v|v.is_ascii_alphanumeric()||b"._-".contains(&v))||!names.insert(id.clone()){
            let mut n=index+1;
            loop{
                id=format!("1a8136c0-eeda-4fca-b830-{n:012x}");
                if names.insert(id.clone()){break;}
                n+=1;
            }
        }
        let name=styles::clean(&item.name);
        let mut row=Vec::new();
        descriptor::write(&mut row,"null",&Fields::from([
            ("Nm  ".into(),Field::Text(name)),("Idnt".into(),Field::Text(id)),
        ]));
        let mut fields=Fields::from([("documentMode".into(),Field::Object("documentMode".into(),Fields::from([
                ("ClrS".into(),Field::choice("ClrS","RGBC")),("Dpth".into(),Field::Int(16)),
            ])))]);
        let style=match part{
            Part::Full=>item.style.clone(),
            Part::Effects=>Style{enabled:item.style.enabled,angle:item.style.angle,altitude:item.style.altitude,
                effect_scale:item.style.effect_scale,items:item.style.items.clone(),..Style::default()},
            Part::Blend=>Style{items:Vec::new(),..item.style.clone()},
        };
        if part!=Part::Blend{
            let fx=effect::encode(&style,&mut pool,b)?;
            fields.insert("Lefx".into(),Field::Object("Lefx".into(),fx));
        }
        if part!=Part::Effects{
            fields.insert("blendOptions".into(),options::encode(&style,item.opacity,item.fill,item.blend));
        }
        exact::bind(&mut fields,&style,&pool,b)?;
        descriptor::write(&mut row,"Styl",&fields);
        row.resize(row.len().next_multiple_of(4),0);
        total+=4+row.len();
        if row.len()>ROW||total+pool.data.len()>MAX{return Err(LARGE.into());}
        b.claim(row.capacity())?;
        rows.push(row);
    }
    total+=pool.data.len();
    b.claim(total)?;
    let mut out=Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(pool.data.len()as u32).to_be_bytes());
    out.extend_from_slice(&pool.data);
    out.extend_from_slice(&(rows.len()as u32).to_be_bytes());
    for row in rows{
        b.ctx.checkpoint()?;
        out.extend_from_slice(&(row.len()as u32).to_be_bytes());
        out.extend(row);
    }
    Ok(out)
}
#[cfg(test)]
mod tests;
