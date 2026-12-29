//! PSD vector mask records use signed 8.24 coordinates and 26-byte
//! subrecords. The regular -2 channel remains useful to raster-only readers.
use super::*;
use mousedraw_paths::{self as path,Curve,Mask,Node,Op,Paths,Point};
use sha2::{Digest,Sha256};
pub(crate) mod shape;
pub(crate) mod catalog;
mod origin;

pub(super) const FALLBACK:&str="部分矢量蒙版没有可用路径，已使用兼容蒙版，请保留原件";
const PRECISE:&str="部分高精度矢量参数已更改、损坏或超出限制，已按 PSD 标准路径恢复";
const FIX:f64=16777216.;
const BLOCK:usize=26;
const MAX:usize=8+BLOCK*(path::MAX_NODES+path::MAX_CURVES+8);
fn pair(raw:&[u8],i:usize)->u16{u16::from_be_bytes([raw[i],raw[i+1]])}
fn fixed(v:f64,span:u32)->Option<[u8;4]>{
    let q=(v/f64::from(span)*FIX).round();
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&q){return None;}
    Some((q as i32).to_be_bytes())
}
fn point(raw:&[u8],offset:usize,size:[u32;2])->Point{
    let at=|i|i32::from_be_bytes([raw[i],raw[i+1],raw[i+2],raw[i+3]]);
    Point::new(f64::from(at(offset+4))*f64::from(size[0])/FIX,f64::from(at(offset))*f64::from(size[1])/FIX)
}
fn encode(m:&Mask,size:[u32;2])->Option<Vec<u8>>{
    encode_records(m,size,false,false)
}
fn encode_records(m:&Mask,size:[u32;2],open:bool,legacy:bool)->Option<Vec<u8>>{
    let mut result=3u32.to_be_bytes().to_vec();
    let flags=(u32::from(!m.linked)<<1)|(u32::from(!m.enabled)<<2);
    result.extend_from_slice(&flags.to_be_bytes());
    for selector in [6u16,8]{
        result.extend_from_slice(&selector.to_be_bytes());
        result.extend_from_slice(&[0;24]);
    }
    if m.vector.items.is_empty()||m.vector.items.len()>path::MAX_CURVES{return None;}
    let mut total=0usize;
    for (index,c) in m.vector.items.iter().enumerate(){
        total+=c.nodes.len();
        if total>path::MAX_NODES||(!c.closed&&!open)||c.opacity!=1.{return None;}
        let op=if index==0{Op::Add}else{c.style.op.unwrap_or_default()};
        let op:u16=match op{Op::Xor=>0,Op::Add=>1,Op::Subtract=>2,Op::Intersect=>3};
        let start=if c.closed{0u16}else{3};
        let rule=if !legacy&&c.style.rule==path::Rule::Nonzero{2}else{1};
        for n in [start,c.nodes.len() as u16,op,rule]{result.extend_from_slice(&n.to_be_bytes());}
        result.extend_from_slice(&[0;4]);
        result.extend_from_slice(&(index as u32).to_be_bytes());
        result.extend_from_slice(&[0;10]);
        for n in &c.nodes{
            result.extend_from_slice(&(start+if n.smooth{1u16}else{2u16}).to_be_bytes());
            for p in [n.enter,n.at,n.exit]{
                result.extend_from_slice(&fixed(p.y,size[1])?);
                result.extend_from_slice(&fixed(p.x,size[0])?);
            }
        }
    }
    Some(result)
}
fn decode(raw:&[u8],size:[u32;2])->Option<Mask>{
    decode_records(raw,size,false)
}
fn decode_records(raw:&[u8],size:[u32;2],open:bool)->Option<Mask>{
    if raw.len()<8||raw.len()>MAX||raw[..4]!=3u32.to_be_bytes(){return None;}
    let flags=u32::from_be_bytes(raw[4..8].try_into().ok()?);
    if flags&!6!=0{return None;}
    let mut parts=raw[8..].chunks_exact(BLOCK);
    if parts.remainder().len()>2||parts.remainder().iter().any(|c|*c!=0){return None;}
    let mut paths=Paths::default();
    let mut total=0usize;
    while let Some(record)=parts.next(){
        let start=pair(record,0);
        match start{
            6|7=>continue,
            8 if pair(record,2)==0=>continue,
            0=>{},
            3 if open=>{},
            _=>return None,
        }
        let n=pair(record,2) as usize;
        total+=n;
        if n<2||total>path::MAX_NODES||paths.items.len()>=path::MAX_CURVES||n>parts.len(){return None;}
        let mut c=Curve::new(format!("psd{}",paths.items.len()+1));
        c.closed=start==0;c.filled=true;c.stroked=false;
        c.style.rule=if pair(record,6)==2{path::Rule::Nonzero}else{path::Rule::Evenodd};
        c.style.op=Some(match pair(record,4){
            0=>Op::Xor,1=>Op::Add,
            65535 if paths.items.is_empty()=>Op::Add,
            2 if !paths.items.is_empty()=>Op::Subtract,
            3 if !paths.items.is_empty()=>Op::Intersect,
            _=>return None,
        });
        for p in parts.by_ref().take(n){
            let smooth=match pair(p,0).checked_sub(start)?{1=>true,2=>false,_=>return None};
            c.nodes.push(Node{enter:point(p,2,size),at:point(p,10,size),exit:point(p,18,size),smooth});
        }
        paths.items.push(c);
    }
    paths.validate().ok()?;
    let mut m=Mask::new(paths);
    m.enabled=flags&4==0;m.linked=flags&2==0;
    Some(m)
}
fn checksum(native:&[u8],size:[u32;2],density:u8,feather:f64,payload:&[u8])->[u8;32]{
    let mut h=Sha256::new();
    h.update(b"MDV1");
    for dim in size{h.update(dim.to_be_bytes());}
    h.update([density]);
    h.update(feather.to_be_bytes());
    h.update((native.len() as u32).to_be_bytes());
    h.update(native);
    h.update(payload);
    h.finalize().into()
}

pub(super) struct Encoded{
    pub native:Vec<u8>,pub exact:Option<Vec<u8>>,pub density:u8,pub feather:f64,
}
pub(super) fn plan(doc:&Document,l:&Layer,b:&mut Budget<'_>)->Res<Option<Encoded>>{
    let has_cache=mousedraw_canvas::vector_mask::for_layer(doc,l).is_some();
    let Some(row)=l.metadata.get(path::ROW).filter(|s|s.contains("\"vectorMask\"")) else{
        if has_cache{b.warn(FALLBACK);}
        return Ok(None);
    };
    if row.len()>object::CAP||row.len().saturating_mul(32)>b.free{
        b.warn(FALLBACK);return Ok(None);
    }
    let Ok(Some(m))=path::layer_mask(l)else{b.warn(FALLBACK);return Ok(None);};
    if m.enabled!=has_cache{b.warn(FALLBACK);return Ok(None);}
    let size=doc.dimensions();
    let Some(native)=encode(&m,size)else{b.warn(FALLBACK);return Ok(None);};
    b.claim(native.len()+256)?;
    let density=(m.density*255.).round() as u8;
    let exact=if let Ok(payload)=object::mask_data(&m,b.free){
        b.claim(payload.len()+36)?;
        let mut data=b"MDV1".to_vec();
        data.extend_from_slice(&checksum(&native,size,density,m.feather,&payload));
        data.extend_from_slice(&payload);
        Some(data)
    }else{b.warn(PRECISE);None};
    Ok(Some(Encoded{native,exact,density,feather:m.feather}))
}
#[derive(Default)]
pub(super) struct Source{
    pub native:Option<Vec<u8>>,pub exact:Option<Vec<u8>>,
    pub density:Option<u8>,pub feather:f64,
}
impl Source{
    pub fn read(&self,size:[u32;2],b:&mut Budget<'_>)->Option<Mask>{
        let native=self.native.as_deref()?;
        if native.len().saturating_mul(32)>b.free{return None;}
        let mut m=decode(native,size)?;
        let density=self.density.unwrap_or(255);
        m.density=f64::from(density)/255.;
        m.feather=self.feather;
        if let Some(data)=&self.exact{
            if data.len()>36&&&data[..4]==b"MDV1"&&checksum(native,size,density,self.feather,&data[36..])==data[4..36]
                &&let Ok(exact)=object::read_mask(&data[36..],b.free)
                &&exact.feather==self.feather&&(exact.density*255.).round() as u8==density
                &&(encode(&exact,size).as_deref()==Some(native)||encode_records(&exact,size,false,true).as_deref()==Some(native)){
                return Some(exact);
            }
            b.warn(PRECISE);
        }
        Some(m)
    }
    pub fn apply(&self,doc:&mut Document,l:&mut Layer,b:&mut Budget<'_>)->Res<bool>{
        if self.native.is_none(){
            if self.exact.is_some(){b.warn(PRECISE);}
            return Ok(false);
        }
        let Some(m)=self.read(doc.dimensions(),b)else{b.preserve(FALLBACK);return Ok(false);};
        // Stage the path against the new layer alone, without cloning any of
        // the already-decoded pages or inserting a half-finished layer.
        let mut staged=Document::new(doc.width,doc.height,doc.depth)?;
        let id=l.id;
        staged.active=id;
        staged.layers[0]=l.clone();
        let work=path::Work::new(b.ctx,b.free/2);
        if path::set_mask(&mut staged,id,Some(&m),work).is_err(){
            b.ctx.checkpoint()?;b.preserve(FALLBACK);return Ok(false);
        }
        let key=mousedraw_canvas::vector_mask::key(id);
        let pages=staged.planes.remove(&key);
        let n=staged.layers[0].metadata.get(path::ROW).map_or(0,|s|s.len());
        let charge=n+pages.as_ref().map_or(0,|t|t.len()*(tiles::BYTES+512));
        if charge>b.free/2{b.preserve(FALLBACK);return Ok(false);}
        b.claim(charge)?;
        l.metadata=std::mem::take(&mut staged.layers[0].metadata);
        if let Some(p)=pages{doc.planes.insert(key,p);}
        Ok(true)
    }
}
