//! Native smart filters plus a bounded precision record for the editor's
//! source tiles, independent masks, and recipes with no PSD equivalent.
use super::*;
use mousedraw_filters::{Stack,Step};
mod base;
mod recipe;
#[cfg(test)]
mod tests;
const IDENTITY:geometry::Matrix=[1.,0.,0.,0.,1.,0.,0.,0.,1.];
pub(super) const TAG:[u8;4]=*b"mDfx";
pub(super) const PIXELS:&str="部分滤镜仅输出当前像素，无法完整保留编辑数据。请保留 MDS 正本";
pub(super) const CUSTOM:&str="部分滤镜或逐项蒙版通过 MouseDraw 扩展保留，其他软件显示已渲染的图层";
pub(super) const NATIVE:&str="智能滤镜的渲染方式因软件而异，已保留导出时的可见像素，请对照合成图";
pub(super) const STALE:&str="滤镜扩展与当前图层不符或超出预算，已优先读取标准记录及可见像素";
const MAX:usize=32<<20;

pub(super) struct Original{
    pub key:String,
    pub data:Arc<[u8]>,
    pub info:Arc<str>,
}
pub(super) struct Recovered{
    pub stack:Stack,
    pub plain:bool,
    pub smart:Option<Original>,
}
impl Recovered{
    pub fn planes(&self)->usize{
        1+self.stack.steps.iter().map(|s|usize::from(s.mask.is_some())+usize::from(s.depth.is_some())).sum::<usize>()
    }
}
pub(super) fn native(stack:&Stack,size:Coord)->Option<Field>{recipe::encode(stack,size)}
pub(super) fn load(doc:&Document,l:&Layer,b:&mut Budget<'_>)->Res<Stack>{
    let len=l.metadata.get(effect::STACK).or_else(||l.metadata.get(effect::OLD_ROW)).map_or(0,|d|d.len());
    if len>8<<20||len.saturating_mul(5)>b.free{return Err(LIMIT.into());}
    let mut stack=Stack::read(doc,l.id)?.ok_or(INVALID)?;
    // LUT names are descriptive only. A producer may have put a full
    // preset path there, so strip it before building the private document.
    for step in &mut stack.steps{
        if let mousedraw_filters::Op::Tone(a)=&mut step.op
            &&let Some(c)=Arc::make_mut(a).cube.as_mut(){
            let label=title(&c.name);
            if label!=c.name{Arc::make_mut(c).name=label;}
        }
    }
    Ok(stack)
}
#[derive(Clone,Copy)]
pub(super) struct Binding<'a>{
    pub descriptor:&'a [u8],
    pub digest:&'a str,
}
fn seal(doc:&Document,l:&Layer,token:Option<Binding<'_>>,flags:u8,raw:&[u8],ctx:&Context)->Res<[u8;32]>{
    let mut hash=Sha256::new();
    hash.update(b"MDF2");
    hash.update([flags,if doc.depth==Depth::Sixteen{16}else{8}]);
    if let Some(item)=token{
        hash.update(item.digest.as_bytes());
        hash.update(item.descriptor);
    }
    for chunk in raw.chunks(256<<10){ctx.checkpoint()?;hash.update(chunk);}
    Ok(crate::object::seal(l,doc.dimensions(),doc.depth,&hash.finalize(),ctx)?)
}
pub(super) fn encode(doc:&Document,l:&Layer,stack:&Stack,token:Option<Binding<'_>>,source:Option<Original>,b:&mut Budget<'_>)->Res<Vec<u8>>{
    let cap=(b.free/4).min(MAX-64);
    if cap<1<<20{return Err(LIMIT.into());}
    let mut temp=Document::new(doc.width,doc.height,doc.depth)?;
    temp.paper=None;
    stack.store(&mut temp,1)?;
    if let Some(item)=source{
        temp.assets.insert(item.key,item.data);
        temp.active_mut().metadata.insert(effect::SMART.into(),item.info);
    }
    let flags=u8::from(token.is_some())|u8::from(!effect::smart(l))<<1;
    // stack.store owns the serialized parameters. The source pages and
    // original bytes are shared with the input, not a newly decoded copy.
    let scratch=temp.active_layer().metadata.values().fold(b.free,|n,v|n.saturating_sub(v.len()+256));
    let data=mousedraw_mds::encode_embedded_with_limit(&temp,cap,scratch,b.ctx)?;
    let signature=seal(doc,l,token,flags,&data,b.ctx)?;
    let mut out=Vec::with_capacity(data.len()+45);
    out.extend_from_slice(b"MDF2");
    out.extend_from_slice(&[flags,0,0,0]);
    out.extend_from_slice(&(data.len()as u32).to_be_bytes());
    out.extend_from_slice(&signature);out.extend_from_slice(&data);
    if out.len()%2!=0{out.push(0);}
    b.claim(out.capacity())?;
    Ok(out)
}
pub(super) fn decode(doc:&Document,l:&Layer,token:Option<Binding<'_>>,raw:&[u8],b:&mut Budget<'_>)->Res<Recovered>{
    if !(44..=MAX).contains(&raw.len())||&raw[..4]!=b"MDF2"||raw[4]>3||raw[5..8]!=[0;3]{
        return Err(INVALID.into());
    }
    let flags=raw[4];
    if token.is_some()!=(flags&1!=0){return Err(INVALID.into());}
    let n=u32::from_be_bytes(raw[8..12].try_into().map_err(|_|BAD)?)as usize;
    if n>MAX||raw.len()!=44+n+n%2{return Err(INVALID.into());}
    let data=&raw[44..44+n];
    if seal(doc,l,token,flags,data,b.ctx)?!=raw[12..44]{return Err(INVALID.into());}
    let temp=mousedraw_mds::decode_with_limit(data,b.free/2,b.ctx)?;
    if temp.layers.len()!=1||temp.active!=1||temp.dimensions()!=doc.dimensions()||temp.depth!=doc.depth
        ||!temp.active_layer().pixels.is_empty()||temp.planes.len()>49||temp.assets.len()>1{return Err(INVALID.into());}
    let meta=temp.active_layer().metadata.values().map(|s|s.len()).sum::<usize>();
    let resident=mousedraw_mds::document_charge(&temp,b.free/2,b.ctx)?;
    if meta.saturating_mul(5)>b.free.saturating_sub(resident){return Err(LIMIT.into());}
    let stack=load(&temp,temp.active_layer(),b)?;
    let plain=flags&2!=0;
    let smart=if token.is_none()&&!plain{
        Some(output::original(&temp,b.ctx)?)
    }else{
        if !temp.assets.is_empty()||effect::smart(temp.active_layer()){return Err(INVALID.into());}
        None
    };
    let used=resident.saturating_add(meta.saturating_mul(2)).saturating_add(4096);
    b.claim(used)?;
    Ok(Recovered{stack,plain,smart})
}
pub(super) struct Source<'a>{
    pub raw:&'a[u8],
    pub dimensions:Coord,
    pub matrix:geometry::Matrix,
    pub variant:Option<i32>,
}
pub(super) fn read_native(doc:&Document,source:Source<'_>,fx:&Field,b:&mut Budget<'_>)->Res<Recovered>{
    if source.variant.is_some(){return Err(INVALID.into());}
    let steps=recipe::decode(fx,doc.dimensions()).ok_or(INVALID)?;
    let base=base::project(doc,source.raw,source.dimensions,source.matrix,b)?;
    b.preserve(NATIVE);
    Ok(Recovered{stack:Stack{base,steps,editing:false},plain:false,smart:None})
}
