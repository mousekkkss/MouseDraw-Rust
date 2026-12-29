//! Native grid, guide and web-slice resources. Keep editor-only options
//! separate from the native data, bound to the exact file geometry.
use super::*;
use serde_json::{Value,json};
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};
mod guides;
mod slices;
#[cfg(test)]mod tests;

const GUIDE:[u8;4]=*b"mDgu";
const SLICE:[u8;4]=*b"mDsl";
const ROOT:&str="mds1.root";
const FINE:usize=1<<20;
const FALLBACK:&str="部分参考线或切片附加设置已过时、损坏或超出预算，已使用标准 Photoshop 数据";
const SKIP:&str="部分参考线或切片超出支持范围，已保留原生记录，请保留原件";
const WRITE:&str="部分参考线或切片无法准确交换，已跳过这些布局设置，请保留 MDS 原稿";
const GUIDE_IDS:[u16;3]=[1032,1092,1097];
const SLICE_IDS:[u16;1]=[1050];
fn ids(tag:[u8;4])->&'static [u16]{if tag==GUIDE{&GUIDE_IDS}else{&SLICE_IDS}}
fn asset(id:u16)->String{format!("psd.resource.{id}")}
fn hash<'a>(tag:[u8;4],size:[u32;2],items:impl IntoIterator<Item=(u16,&'a [u8])>,data:&[u8])->[u8;32]{
    let mut h=Sha256::new();
    h.update(tag);
    for v in size{h.update(v.to_be_bytes());}
    for (id,raw) in items{
        h.update(id.to_be_bytes());h.update((raw.len()as u64).to_be_bytes());h.update(raw);
    }
    h.update(data);
    h.finalize().into()
}
fn exact(doc:&Document,tag:[u8;4],raw:&[u8],b:&Budget<'_>)->Option<Value>{
    if !(36..=FINE).contains(&raw.len())||&raw[..4]!=b"MDL1"{return None;}
    let rows=ids(tag).iter().filter_map(|&i|doc.assets.get(&asset(i)).map(|bytes|(i,bytes.as_ref())));
    if raw[4..36]!=hash(tag,doc.dimensions(),rows,&raw[36..]){return None;}
    spot::parse(std::str::from_utf8(&raw[36..]).ok()?,b,FINE).ok()
}

#[derive(Default)]
pub(super) struct Source{
    tags:BTreeMap<[u8;4],Vec<u8>>,
    layers:BTreeMap<u64,u64>,
}
impl Source{
    pub fn layer(&mut self,native:u64,current:u64){
        // A missing or duplicated lyid is never an implicit reference to
        // whichever layer happened to receive the same generated number.
        if native!=0{self.layers.entry(native).and_modify(|id|*id=0).or_insert(current);}
    }
    pub fn collect<R:Read+Seek>(&mut self,key:[u8;4],r:&mut Input<R>,b:&mut Budget<'_>)->Res<()>{
        let len=usize::try_from(r.remaining()).map_err(|_|LIMIT)?;
        if self.tags.contains_key(&key)||len>FINE||len.saturating_mul(12)>b.free{
            b.warn(FALLBACK);return Ok(());
        }
        b.claim(len)?;
        self.tags.insert(key,r.bytes(len)?);
        Ok(())
    }
    pub fn apply(self,doc:&mut Document,b:&mut Budget<'_>)->Res<()>{
        let mut root=None;
        let mut used=vec![];
        for (tag,key) in [(GUIDE,"guides"),(SLICE,"slices")]{
            b.ctx.checkpoint()?;
            let size=ids(tag).iter().filter_map(|&i|doc.assets.get(&asset(i))).map(|v|v.len()).sum::<usize>();
            if size==0{continue;}
            if size>8<<20||size.saturating_mul(6).saturating_add(64<<10)>b.free{
                b.preserve(SKIP);continue;
            }
            let precise=self.tags.get(&tag).and_then(|v|exact(doc,tag,v,b));
            if self.tags.contains_key(&tag)&&precise.is_none(){b.warn(FALLBACK);}
            let decoded=if tag==GUIDE{guides::read(doc,precise,b)}else{slices::read(doc,precise,&self.layers,b)};
            let Ok(value)=decoded else{b.ctx.checkpoint()?;b.preserve(SKIP);continue;};
            if root.is_none(){root=Some(spot::root(doc,b)?);}
            let target=root.as_mut().ok_or(BAD)?;
            if target["extra"].is_null(){target["extra"]=json!({});}
            if !target["extra"].is_object()||!target["extra"][key].is_null(){
                b.preserve(SKIP);continue;
            }
            target["extra"][key]=value;
            used.extend_from_slice(ids(tag));
        }
        if let Some(root)=root{
            let raw=serde_json::to_string(&root).map_err(|_|BAD)?;
            if raw.len()>16<<20||raw.len().saturating_mul(2)>b.free{
                b.preserve(SKIP);return Ok(());
            }
            b.claim(raw.len()*2)?;
            doc.metadata.insert(ROOT.into(),raw.into());
            for id in used{doc.assets.remove(&asset(id));}
        }
        Ok(())
    }
}
pub(super) struct OutputData{
    native:Vec<(u16,Vec<u8>)>,
    options:Value,
}
#[derive(Default)]
pub(super) struct Plan{
    resources:BTreeMap<u16,Vec<u8>>,
    tags:BTreeMap<[u8;4],Vec<u8>>,
    replaced:BTreeSet<u16>,
}
impl Plan{
    pub fn prepare(doc:&Document,layer_ids:&BTreeMap<u64,u32>,b:&mut Budget<'_>)->Res<Self>{
        let mut out=Self::default();
        let Some(raw)=doc.metadata.get(ROOT)else{return Ok(out);};
        if !raw.contains("guides")&&!raw.contains("slices"){return Ok(out);}
        let mut root=spot::root(doc,b)?;
        for (tag,key) in [(GUIDE,"guides"),(SLICE,"slices")]{
            b.ctx.checkpoint()?;
            let Some(v)=root.get_mut("extra").and_then(|x|x.get_mut(key)).filter(|v|!v.is_null())else{continue;};
            let data=if tag==GUIDE{guides::encode(v.take(),b)}
                else{slices::encode(doc,v,layer_ids,b)};
            let Ok(data)=data else{b.ctx.checkpoint()?;b.warn(WRITE);continue;};
            let bytes=data.native.iter().map(|(_,v)|v.len()).sum::<usize>();
            if bytes>b.free{b.warn(WRITE);continue;}
            b.claim(bytes)?;
            out.replaced.extend(ids(tag));
            let value=serde_json::to_vec(&data.options).map_err(|_|BAD)?;
            if value.len()+36<=FINE&&value.len().saturating_mul(2)+36<=b.free{
                let mut block=b"MDL1".to_vec();
                let records=data.native.iter().map(|(id,raw)|(*id,raw.as_slice()));
                block.extend_from_slice(&hash(tag,doc.dimensions(),records,&value));
                block.extend_from_slice(&value);
                b.claim(block.len())?;
                out.tags.insert(tag,block);
            }else{b.warn(FALLBACK);}
            out.resources.extend(data.native);
        }
        Ok(out)
    }
    pub fn resources<W:Write+Seek>(&self,w:&mut Output<W>)->Res<()>{
        for (&id,data) in &self.resources{w.resource(id,data)?;}
        Ok(())
    }
    pub fn replaces(&self,id:u16)->bool{self.replaced.contains(&id)}
    pub fn tags<W:Write+Seek>(&self,w:&mut Output<W>,h:Header)->Res<()>{
        for (key,raw) in &self.tags{w.tag(key,raw,h.long(),4)?;}
        Ok(())
    }
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a>{
    fn take(&mut self,n:usize)->Res<&'a [u8]>{
        let (a,b)=self.0.split_at_checked(n).ok_or(BAD)?;
        self.0=b;Ok(a)
    }
    fn byte(&mut self)->Res<u8>{Ok(self.take(1)?[0])}
    fn number(&mut self)->Res<u32>{Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))}
    fn text(&mut self,limit:usize)->Res<String>{
        let count=self.number()? as usize;
        if count>limit*2+1{return Err(BAD.into());}
        let units=self.take(2*count)?.chunks_exact(2).map(|q|u16::from_be_bytes([q[0],q[1]])).collect::<Vec<_>>();
        let text=String::from_utf16(&units).map_err(|_|BAD)?;
        let text=text.trim_end_matches('\0');
        if text.chars().count()>limit||text.contains('\0'){return Err(BAD.into());}
        Ok(text.into())
    }
}
fn push(out:&mut Vec<u8>,word:u32){out.extend_from_slice(&word.to_be_bytes())}
fn valid_id(s:&str)->bool{
    !s.is_empty()&&s.len()<=96&&s.bytes().all(|n|n.is_ascii_alphanumeric()||matches!(n,b'_'|b'-'))
}
