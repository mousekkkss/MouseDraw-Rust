//! Large UTF-8 fields reuse ordinary 1 MiB checked attachment blocks. The
//! logical metadata is restored before it reaches editors or collaboration.
//! Keep the old root layout for documents that fit, and leave commit slots
//! unchanged so a pre-extension reader selects the newest revision first.
use crate::{
    Document,INVALID,BUDGET,Result,
    block::{MAX_ROOT,PART},
    directory::{Asset,Manifest,Metadata},
};
use serde::{Deserialize,Serialize};
use std::{collections::{BTreeMap,BTreeSet},io::{self,Write},sync::Weak};

pub(crate) const THRESHOLD:usize=1024;
pub(crate) const MAX_FIELD:usize=16<<20;
pub(crate) const MAX_TOTAL:usize=256<<20;
pub(crate) const MAX_REFS:usize=16_384;
pub(crate) const TOO_LARGE:&str="单个工程扩展参数最多 16 MiB，全部扩展参数最多 256 MiB。请拆分工程或减少扩展数据";
pub(crate) const DIRECTORY_FULL:&str="工程目录超过 16 MiB，请减少扩展项目或附件数量";
pub(crate) type Id=(Option<u64>,String);

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Field{
    pub layer:Option<u64>,
    pub key:String,
    pub data:Asset,
}
pub(crate) struct State{
    pub token:Weak<str>,
    pub data:Asset,
    pub quoted_len:usize,
}

#[derive(Default)]
struct Limits{count:usize,keys:usize,values:usize}
impl Limits{
    fn add(&mut self,key:&str,len:usize)->Result<()>{
        self.count+=1;
        self.keys=self.keys.saturating_add(key.len());
        self.values=self.values.saturating_add(len);
        if self.count>65_536||self.keys>MAX_ROOT{return Err(DIRECTORY_FULL.into());}
        if len>MAX_FIELD||self.values>MAX_TOTAL{return Err(TOO_LARGE.into());}
        Ok(())
    }
    fn map(&mut self,map:&Metadata)->Result<()>{
        for (key,value) in map{self.add(key,value.len())?;}
        Ok(())
    }
}
/// Validate before allocating the output directory or encoding any pixels.
pub(crate) fn preflight(doc:&Document)->Result<()>{
    let mut limits=Limits::default();
    limits.map(&doc.metadata)?;
    for layer in &doc.layers{limits.map(&layer.metadata)?;}
    Ok(())
}

pub(crate) fn check(m:&Manifest,upper:u64)->Result<()>{
    if m.fields.len()>MAX_REFS{return Err(DIRECTORY_FULL.into());}
    let mut limits=Limits::default();
    limits.map(&m.metadata)?;
    let mut layers=BTreeMap::new();
    for layer in &m.layers{
        limits.map(&layer.metadata)?;
        layers.insert(layer.id,&layer.metadata);
    }
    let mut used=BTreeSet::new();
    for field in &m.fields{
        let owner=if let Some(id)=field.layer{*layers.get(&id).ok_or(INVALID)?}else{&m.metadata};
        if owner.contains_key(&field.key)||!used.insert((field.layer,field.key.as_str()))||
            field.data.parts.len()>MAX_FIELD.div_ceil(PART){return Err(INVALID.into());}
        field.data.check(upper)?;
        let bytes=field.data.len();
        if bytes<THRESHOLD{return Err(INVALID.into());}
        limits.add(&field.key,bytes)?;
    }
    Ok(())
}

/// For a layer-only request, charge just its metadata. Otherwise count
/// every logical value, even if identical blocks will be shared in memory.
pub(crate) fn required(fields:&[Field],layer:Option<u64>)->usize{
    fields.iter().filter(|f|layer.is_none()||f.layer==layer).fold(0usize,|n,f|{
        n.saturating_add(cost(f.data.len()))
    })
}
pub(crate) fn cost(n:usize)->usize{
    // Assembly, Arc<str> and a decompressed input block, including codec scratch.
    n.saturating_mul(2).saturating_add(n.min(PART).saturating_mul(2))
}

/// JSON string bytes including quotes. This lower bound for the whole root
/// lets unchanged, heavily escaped strings skip repeated inline attempts.
pub(crate) fn quoted(s:&str)->usize{
    s.bytes().fold(2usize,|n,b|n+match b{
        b'"'|b'\\'|8|9|10|12|13=>2,
        0..=31=>6,
        _=>1,
    })
}

struct Buffer{data:Vec<u8>,overflow:bool}
impl Write for Buffer{
    fn write(&mut self,src:&[u8])->io::Result<usize>{
        let len=self.data.len()+src.len();
        if len>MAX_ROOT{
            self.overflow=true;
            return Err(io::Error::other(DIRECTORY_FULL));
        }
        if len>self.data.capacity(){
            let capacity=len.max((self.data.capacity()*2).max(4096)).min(MAX_ROOT);
            self.data.try_reserve_exact(capacity-self.data.len()).map_err(|_|io::Error::other(BUDGET))?;
        }
        self.data.extend_from_slice(src);
        Ok(src.len())
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
pub(crate) fn encode(m:&Manifest)->Result<Option<Vec<u8>>>{
    let mut out=Buffer{data:vec![],overflow:false};
    match serde_json::to_writer(&mut out,m){
        Ok(())=>Ok(Some(out.data)),
        Err(_)if out.overflow=>Ok(None),
        Err(_)=>Err("工程目录编码失败或内存不足".into()),
    }
}
