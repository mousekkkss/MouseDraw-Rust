//! Optional MouseDraw edit data. These helpers are shared by PSD and
//! OpenRaster. Only typed, validated drawing parameters cross this boundary.
//! Font binaries, resource paths and unrelated layer metadata are excluded.
use super::*;
use mousedraw_paths::{self as path,Mask,Paths};
use mousedraw_typography as text;
use sha2::{Digest,Sha256};
use serde_json::{json,Value};

pub const CAP:usize=512<<10;
pub const UNSUPPORTED:&str="部分编辑参数超出限制，已保留图层像素，请同时保存 MDS 工程";
pub const STALE:&str="部分文字或矢量编辑数据已损坏、超限或与像素不匹配，已保留现有画面";

pub(super) fn clean(p:&mut Paths)->Result<(),String>{
    p.validate()?;
    p.rest.clear();
    for curve in &mut p.items{
        // Keep the validated pressure profile, never arbitrary source metadata.
        let nodes=curve.nodes.len();
        curve.rest.retain(|key,value|key=="mousedrawWidth"&&value.as_array().is_some_and(|values|
            values.len()==nodes&&values.iter().all(|n|n.as_f64().is_some_and(|v|(0.01..=8.).contains(&v)))));
        curve.style.rest.clear();
        if let Some(shape)=&mut curve.shape{shape.rest.clear();}
    }
    Ok(())
}
fn check(n:usize,free:usize)->Result<(),String>{
    if n>CAP||n.saturating_mul(32).saturating_add(65536)>free{return Err(UNSUPPORTED.into());}
    Ok(())
}
pub fn mask_data(mask:&Mask,free:usize)->Result<Vec<u8>,String>{
    let mut p=mask.vector.clone();
    clean(&mut p)?;
    let mut encoded=serde_json::to_vec(&json!({"vector":p,"density":mask.density,"feather":mask.feather,
        "linked":mask.linked,"enabled":mask.enabled})).map_err(|_|UNSUPPORTED)?;
    if encoded.len()%2!=0{encoded.push(b' ');}
    check(encoded.len(),free)?;
    Ok(encoded)
}
pub fn read_mask(data:&[u8],free:usize)->Result<Mask,String>{
    check(data.len(),free)?;
    let mut value:Value=serde_json::from_slice(data).map_err(|_|STALE)?;
    let mut vector:Paths=serde_json::from_value(value.get_mut("vector").ok_or(STALE)?.take()).map_err(|_|STALE)?;
    clean(&mut vector)?;
    let m=Mask{
        vector,linked:value["linked"].as_bool().ok_or(STALE)?,
        enabled:value["enabled"].as_bool().ok_or(STALE)?,
        density:value["density"].as_f64().filter(|n|(0.0..=1.).contains(n)).ok_or(STALE)?,
        feather:value["feather"].as_f64().filter(|n|(0.0..=512.).contains(n)).ok_or(STALE)?,
    };
    Ok(m)
}

/// Hash only stored, nonzero pixels in canvas coordinates. The file decoder
/// may omit zero pages, or clear padding on a partially visible edge page.
pub(super) fn seal(l:&Layer,size:[u32;2],depth:Depth,payload:&[u8],ctx:&Context)->Result<[u8;32],String>{
    let mut hash=Sha256::new();
    hash.update(b"MDO1");
    for v in size{hash.update(v.to_be_bytes());}
    hash.update((payload.len() as u32).to_be_bytes());
    hash.update(payload);
    let mut bytes=[0u8;tiles::SIDE*8];
    for ([cx,cy],page) in l.pixels.iter(){
        ctx.checkpoint()?;
        let x=cx*tiles::EDGE;
        let y=cy*tiles::EDGE;
        let w=size[0].saturating_sub(x).min(tiles::EDGE) as usize;
        let h=size[1].saturating_sub(y).min(tiles::EDGE) as usize;
        for (j,row) in page.pixels().chunks_exact(tiles::SIDE).take(h).enumerate(){
            let mut any=false;
            for (part,&pixel) in bytes.chunks_exact_mut(8).zip(&row[..w]){
                let pixel=if depth==Depth::Eight{pixel.map(|c|word(byte(c)))}else{pixel};
                any|=pixel!=[0;4];
                for (v,c) in part.chunks_exact_mut(2).zip(pixel){v.copy_from_slice(&c.to_be_bytes());}
            }
            if any{
                hash.update(x.to_be_bytes());
                hash.update((y+j as u32).to_be_bytes());
                hash.update(&bytes[..8*w]);
            }
        }
    }
    Ok(hash.finalize().into())
}
pub fn encode(l:&Layer,size:[u32;2],depth:Depth,free:usize,ctx:&Context)->Result<Option<Vec<u8>>,String>{
    if l.group{return Ok(None);}
    let shape=l.metadata.get(path::ROW).filter(|row|row.contains("\"vector\""));
    let ty=text::is_text(l);
    if shape.is_none()&&!ty{return Ok(None);}
    if let Some(s)=l.metadata.get(path::ROW){check(s.len(),free)?;}
    if let Some(s)=l.metadata.get(text::TEXT){check(s.len(),free)?;}
    let mut contents=json!({});
    if ty{contents["text"]=serde_json::to_value(text::read(l)?).map_err(|_|UNSUPPORTED)?;}
    if shape.is_some()&&let Some(mut p)=path::layer_vector(l)?{
        clean(&mut p)?;
        contents["vector"]=serde_json::to_value(p).map_err(|_|UNSUPPORTED)?;
    }
    if contents==json!({}){return Ok(None);}
    let mut payload=serde_json::to_vec(&contents).map_err(|_|UNSUPPORTED)?;
    // Per-layer tagged blocks include the even-byte alignment in their
    // declared length. Cover the final JSON whitespace in the checksum.
    if payload.len()%2!=0{payload.push(b' ');}
    check(payload.len()+36,free)?;
    let mut data=b"MDO1".to_vec();
    data.extend_from_slice(&seal(l,size,depth,&payload,ctx)?);
    data.extend_from_slice(&payload);
    Ok(Some(data))
}
pub fn restore(l:&mut Layer,size:[u32;2],depth:Depth,data:&[u8],free:usize,ctx:&Context)->Result<usize,String>{
    check(data.len(),free)?;
    if l.group||data.len()<38||&data[..4]!=b"MDO1"||seal(l,size,depth,&data[36..],ctx)?!=data[4..36]{
        return Err(STALE.into());
    }
    let mut value:Value=serde_json::from_slice(&data[36..]).map_err(|_|STALE)?;
    if !value.is_object(){return Err(STALE.into());}
    let mut candidate=l.clone();
    let mut valid=false;
    if let Some(v)=value.get_mut("text"){
        let spec:text::Spec=serde_json::from_value(v.take()).map_err(|_|STALE)?;
        spec.validate()?;
        let spec=serde_json::to_string(&spec).map_err(|_|STALE)?;
        check(spec.len(),free)?;
        candidate.metadata.insert(text::TEXT.into(),spec.into());
        valid=true;
    }
    if let Some(v)=value.get_mut("vector"){
        let mut p:Paths=serde_json::from_value(v.take()).map_err(|_|STALE)?;
        clean(&mut p)?;
        path::put_layer_vector(&mut candidate,Some(&p))?;
        valid=true;
    }
    if !valid{return Err(STALE.into());}
    let required=candidate.metadata.iter().filter(|(k,_)|matches!(k.as_str(),text::TEXT|path::ROW))
        .map(|(_,v)|v.len()+256).sum::<usize>();
    if required>free{return Err(STALE.into());}
    l.metadata=candidate.metadata;
    Ok(required)
}
