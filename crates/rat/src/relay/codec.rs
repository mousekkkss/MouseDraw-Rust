//! A constrained binary envelope. Image bytes stay binary and separate from the
//! typed request. A peer cannot choose a port, route, HTTP header, or graph.
use super::*;
use crate::{Job,Output,Settings,media,settings::{valid_id,valid_prompt}};
use serde::{Deserialize,Serialize,de::DeserializeOwned};
use std::io::{self,Write};

const META:usize=320*1024;
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Query{
    Health,
    Catalog{refresh:bool,last:String},
    Preview{token:String,kind:String,id:String,large:bool},
    Generate(Box<Plan>),
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan{
    token:String,
    settings:Settings,
    prompt:String,
    negative:String,
    mode:String,
    width:u32,
    height:u32,
    seed:u32,
    strength:f32,
    refs:u8,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Answer{
    Health{pid:u64,port:u16,healthy:bool},
    Unchanged,
    Catalog,
    Preview,
    Pictures(Box<Settings>),
    Declined(String),
}
pub(super) fn token_ok(s:&str)->bool{
    s.len()==36&&s.bytes().all(|b|b.is_ascii_hexdigit()||b==b'-')
}
pub(super) fn check_slot(token:&str,kind:&str,id:&str)->Result<()>{
    if !matches!(kind,"model"|"clip"|"vae"|"lora"|"aux")||!token_ok(token)||!valid_id(id){return Err(INVALID.into())}
    Ok(())
}
struct Bounded{
    bytes:Vec<u8>,
    limit:usize,
}
impl Write for Bounded{
    fn write(&mut self,chunk:&[u8])->io::Result<usize>{
        if chunk.len()>self.limit.saturating_sub(self.bytes.len()){return Err(io::Error::other(LARGE))}
        self.bytes.extend_from_slice(chunk);
        Ok(chunk.len())
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
pub(super) fn encode<T:Serialize>(value:&T,limit:usize)->Result<Vec<u8>>{
    let mut writer=Bounded{bytes:Vec::new(),limit};
    serde_json::to_writer(&mut writer,value).map_err(|_|LARGE)?;
    Ok(writer.bytes)
}
pub(super) fn pack<'a,T:Serialize>(value:&T,parts:impl IntoIterator<Item=&'a [u8]>,limit:usize)->Result<Vec<u8>>{
    let meta=encode(value,META)?;
    let mut bytes=Vec::from((meta.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&meta);
    if bytes.len()>limit{return Err(LARGE.into())}
    for part in parts{
        if part.is_empty()||part.len()+4>limit.saturating_sub(bytes.len()){return Err(LARGE.into())}
        bytes.try_reserve_exact(4+part.len()).map_err(|_|LARGE)?;
        bytes.extend_from_slice(&(part.len() as u32).to_le_bytes());
        bytes.extend_from_slice(part);
    }
    Ok(bytes)
}
fn segment<'a>(p:&mut &'a [u8])->Result<&'a [u8]>{
    let (len,rest)=p.split_at_checked(4).ok_or(INVALID)?;
    let n=u32::from_le_bytes(len.try_into().map_err(|_|INVALID)?)as usize;
    if n==0{return Err(INVALID.into())}
    let (item,more)=rest.split_at_checked(n).ok_or(INVALID)?;
    *p=more;
    Ok(item)
}
pub(super) fn unpack<T:DeserializeOwned>(mut bytes:&[u8])->Result<(T,Vec<&[u8]>)>{
    let head=segment(&mut bytes)?;
    if head.len()>META{return Err(LARGE.into())}
    let meta=serde_json::from_slice(head).map_err(|_|INVALID)?;
    let mut parts=Vec::new();
    while !bytes.is_empty(){
        if parts.len()==5{return Err(INVALID.into())}
        parts.push(segment(&mut bytes)?)
    }
    Ok((meta,parts))
}

fn validate_images<'a>(parts:impl IntoIterator<Item=&'a [u8]>)->Result<()>{
    let mut bytes=0;
    let mut pixels=0;
    for data in parts{
        bytes+=data.len();
        pixels+=media::inspect(data)?.1;
        if bytes>crate::MAX_MEDIA||pixels>64*1024*1024{return Err(LARGE.into())}
    }
    Ok(())
}
impl Plan{
    fn check(&self)->Result<()>{
        self.settings.preflight(self.width,self.height,&self.mode,&self.prompt)?;
        if !valid_prompt(&self.negative)||!token_ok(&self.token)||!(0.0..=1.).contains(&self.strength)
            ||self.refs as usize>self.settings.reference_limit(&self.mode){
            return Err(INVALID.into())
        }
        Ok(())
    }
    pub fn serialize(j:Job,limit:usize)->Result<Vec<u8>>{
        let p=Self{
            token:j.token,settings:j.settings,prompt:j.prompt,negative:j.negative,
            mode:j.mode,width:j.width,height:j.height,seed:j.seed,strength:j.strength,
            refs:j.refs.len().try_into().map_err(|_|INVALID)?,
        };
        p.check()?;
        if j.image.is_some()!=(p.mode!="text")||j.mask.is_some()!=(p.mode=="inpaint"){
            return Err(INVALID.into())
        }
        let media=j.image.iter().chain(&j.mask).chain(&j.refs).map(Vec::as_slice);
        validate_images(media.clone())?;
        pack(&Query::Generate(Box::new(p)),media,limit)
    }
    pub fn job(self,images:Vec<&[u8]>)->Result<Job>{
        self.check()?;
        if images.len()!=usize::from(self.mode!="text")+usize::from(self.mode=="inpaint")+self.refs as usize{
            return Err(INVALID.into())
        }
        validate_images(images.iter().copied())?;
        let mut bytes=images.into_iter().map(<[u8]>::to_vec);
        let image=if self.mode!="text"{bytes.next()}else{None};
        let mask=if self.mode=="inpaint"{bytes.next()}else{None};
        Ok(Job{token:self.token,settings:self.settings,prompt:self.prompt,negative:self.negative,mode:self.mode,
            width:self.width,height:self.height,seed:self.seed,strength:self.strength,image,mask,refs:bytes.collect()})
    }
}
pub(super) fn output(settings:Settings,parts:Vec<&[u8]>,expected:&str)->Result<Output>{
    settings.check()?;
    if settings.flow!=expected||parts.is_empty()||parts.len()>settings.estimate().max_images as usize{return Err(INVALID.into())}
    validate_images(parts.iter().copied())?;
    Ok(Output{settings,pictures:parts.into_iter().map(<[u8]>::to_vec).collect()})
}
