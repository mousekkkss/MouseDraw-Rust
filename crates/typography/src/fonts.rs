use super::*;
use sha2::{Digest,Sha256};
use std::{collections::BTreeMap,io::Read};
use ttf_parser as ttf;

pub const MAX_FONT:usize=48<<20;
const BAD_FONT:&str="字体不完整，或超出单个字体的读取限制";
const NO_FONT:&str="没有可用的轮廓字体，请导入本机字体";
#[derive(Clone,Copy)]
pub struct Face<'a>{pub key:&'a str,pub data:&'a [u8],pub index:u32}
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct Family{pub index:u32,pub name:String,pub postscript:String,pub bold:bool,pub italic:bool}
pub struct LocalFont{
    pub data:Vec<u8>,
    pub digest:String,
    pub families:Vec<Family>,
}
impl LocalFont{
    pub fn key(&self,family:&Family)->String{
        format!("MDLocal_{}_{}",&self.digest[..24],family.postscript)
    }
}

fn label(face:&ttf::Face<'_>,ids:&[u16])->Option<String>{
    for &id in ids{
        let mut first=None;
        for n in face.names().into_iter().take(512).filter(|v|v.name_id==id&&v.name.len()<=2048){
            let Some(text)=n.to_string()else{continue;};
            let name:String=text.trim().chars().filter(|c|!c.is_control()&&!"\\/:<>;{}\"".contains(*c)).take(120).collect();
            if name.is_empty(){continue;}
            if n.language_id==0x0409||n.language_id==0{return Some(name);}
            if first.is_none(){first=Some(name);}
        }
        if first.is_some(){return first;}
    }
    None
}
pub fn inspect(data:&[u8])->Result<Vec<Family>>{
    if data.len()>MAX_FONT{return Err(BAD_FONT.into());}
    let total=ttf::fonts_in_collection(data).unwrap_or(1);
    if !(1..=96).contains(&total){return Err(BAD_FONT.into());}
    let mut out=Vec::with_capacity(total as usize);
    for i in 0..total{
        let Ok(face)=ttf::Face::parse(data,i)else{continue;};
        let tables=face.tables();
        if tables.glyf.is_none()&&tables.cff.is_none()&&tables.cff2.is_none(){continue;}
        let Some(name)=label(&face,&[4,16,1,6])else{continue;};
        let postscript=label(&face,&[6]).unwrap_or_else(||name.replace(' ',""));
        out.push(Family{index:i,name,postscript,bold:face.is_bold(),italic:face.is_italic()});
    }
    if out.is_empty(){return Err(NO_FONT.into());}
    Ok(out)
}

fn uint(bytes:&[u8],offset:usize)->Result<usize>{
    let raw=bytes.get(offset..offset+4).ok_or(BAD_FONT)?;
    Ok(u32::from_be_bytes(raw.try_into().map_err(|_|BAD_FONT)?) as usize)
}
/// WOFF 1 stores each sfnt table separately. Reconstruct a sorted sfnt
/// directory and bound inflation per table even if compressed lengths lie.
fn woff(input:&[u8],limit:usize,ctx:&Context)->Result<Vec<u8>>{
    let declared=uint(input,16)?;
    if declared>limit||uint(input,8)?!=input.len()||input.len()<44{return Err(BAD_FONT.into());}
    let count=u16::from_be_bytes([input[12],input[13]]) as usize;
    if !(1..=512).contains(&count)||input.len()<44+20*count||declared<12+16*count{return Err(BAD_FONT.into());}
    let mut out=Vec::with_capacity(declared);
    out.extend_from_slice(&input[4..8]);
    out.extend_from_slice(&(count as u16).to_be_bytes());
    let log=count.ilog2() as u16;
    let search=16u16<<log;
    for n in [search,log,count as u16*16-search]{out.extend_from_slice(&n.to_be_bytes());}
    out.resize(12+16*count,0);
    let mut last=0;
    for i in 0..count{
        ctx.checkpoint()?;
        let j=44+i*20;
        let tag=uint(input,j)?;
        let off=uint(input,j+4)?;
        let compressed=uint(input,j+8)?;
        let size=uint(input,j+12)?;
        let pos=out.len();
        if tag<=last||off<44+count*20||off%4!=0||compressed>size||size>declared-pos{return Err(BAD_FONT.into());}
        last=tag;
        let data=input.get(off..off.checked_add(compressed).ok_or(BAD_FONT)?).ok_or(BAD_FONT)?;
        let at=12+16*i;
        out[at..at+4].copy_from_slice(&input[j..j+4]);
        out[at+4..at+8].copy_from_slice(&input[j+16..j+20]);
        out[at+8..at+12].copy_from_slice(&(pos as u32).to_be_bytes());
        out[at+12..at+16].copy_from_slice(&(size as u32).to_be_bytes());
        if compressed==size{out.extend_from_slice(data);}else{
            let mut z=flate2::read::ZlibDecoder::new(data);
            out.resize(pos+size,0);
            z.read_exact(&mut out[pos..]).map_err(|_|BAD_FONT)?;
            if z.read(&mut [0]).map_err(|_|BAD_FONT)?!=0{return Err(BAD_FONT.into());}
        }
        let padded=out.len().next_multiple_of(4);
        if padded>declared{return Err(BAD_FONT.into());}
        out.resize(padded,0);
    }
    if out.len()!=declared{return Err(BAD_FONT.into());}
    Ok(out)
}
/// Only call for a font explicitly selected by the user. The returned local
/// identity is derived from the original container, independent of its name.
pub fn decode_font(source:Vec<u8>,budget:usize,ctx:&Context)->Result<LocalFont>{
    ctx.checkpoint()?;
    if source.len()>MAX_FONT||source.len()<12{return Err(BAD_FONT.into());}
    let free=budget.checked_sub(source.len()+(1<<20)).ok_or(LIMIT)?;
    let digest=format!("{:x}",Sha256::digest(&source));
    let data=match &source[..4]{
        b"wOFF"=>woff(&source,free.min(MAX_FONT),ctx)?,
        b"wOF2"=>{
            let cap=(free.saturating_sub(24<<20)/4).min(MAX_FONT);
            let size=uint(&source,16)?;
            if source.len()<48||size<12||size>cap||uint(&source,8)?!=source.len()||&source[4..8]==b"ttcf"{
                return Err(BAD_FONT.into());
            }
            let limits=woff2_rs::Limits{input:MAX_FONT,decoded:cap,intermediate:cap,..Default::default()};
            let decoded=woff2_rs::decode_with_limits(&source,&limits).map_err(|_|BAD_FONT)?;
            if decoded.len()>cap{return Err(BAD_FONT.into());}
            decoded
        }
        _=>source,
    };
    ctx.checkpoint()?;
    let families=inspect(&data)?;
    Ok(LocalFont{digest,data,families})
}

fn canonical(name:&str)->String{
    name.chars().filter(|c|!c.is_whitespace()&&!"-._".contains(*c)).flat_map(char::to_lowercase).collect()
}
pub(crate) struct Book<'a>{
    pub faces:Vec<rustybuzz::Face<'a>>,
    names:BTreeMap<String,Vec<usize>>,
}
impl<'a> Book<'a>{
    pub fn new(data:&[Face<'a>])->Result<Self>{
        let mut table=Self{faces:Vec::new(),names:BTreeMap::new()};
        if data.len()>256{return Err(LIMIT.into());}
        for input in data{
            if input.data.len()>MAX_FONT{continue;}
            let Some(face)=rustybuzz::Face::from_slice(input.data,input.index)else{continue;};
            let i=table.faces.len();
            let mut aliases=vec![input.key.to_owned()];
            for id in [1,4,6,16]{
                if let Some(s)=label(&face,&[id]){aliases.push(s);}
            }
            for alias in aliases{
                let index=table.names.entry(canonical(&alias)).or_default();
                if index.last()!=Some(&i){index.push(i);}
            }
            table.faces.push(face);
        }
        if table.faces.is_empty(){return Err(NO_FONT.into());}
        Ok(table)
    }
    pub fn choose(&self,c:&Character,text:&str)->Result<usize>{
        let key=canonical(&c.font);
        let family=self.names.get(&key);
        let default=match key.as_str(){
            "sansserif"|"serif"|"monospace"|"systemui"|"cursive"|"fantasy"=>Some(0),
            _=>None,
        };
        let wanted=family.and_then(|ids|ids.iter().copied().min_by_key(|&i|{
            let f=&self.faces[i];
            (f.is_bold()!=c.weight) as u8+(f.is_italic()!=c.italic) as u8
        })).or(default).ok_or_else(||format!("缺少字体 {}，请导入或替换。原有图层像素已保留",c.font))?;
        let can=|id:usize|text.chars().all(|ch|matches!(ch,'\u{200d}'|'\u{fe0f}'|'\u{fe0e}')||ch.is_control()||self.faces[id].glyph_index(ch).is_some());
        if can(wanted){return Ok(wanted);}
        Ok((0..self.faces.len()).find(|&i|can(i)).unwrap_or(wanted))
    }
}
