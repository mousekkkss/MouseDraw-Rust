//! Placed image metadata and self-contained sources. Only embedded payloads
//! are inspected. A path, alias, or external link never authorizes file I/O.
use super::*;
use descriptor::{Field,Fields,Reader};
use mousedraw_canvas::{Coord,effect};
use serde_json::{Value,json};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet},sync::Arc};
mod geometry;
mod filters;
mod input;
mod output;
#[cfg(test)]
mod tests;
pub(super) use input::restore;
pub(super) use output::{Export,Placement};

const PREFIX:&str="mousedraw.smart.source.";
const INVALID:&str="PSD 智能对象的嵌入源、尺寸或投影无效";
const FALLBACK:&str="部分智能对象只能保留兼容像素和原始记录，编辑前请核对原件";
const LEGACY:&str="部分链接或不支持的智能对象仅按已有画面写出，请保留 MDS 工程";
const MAX_PAYLOAD:usize=64<<20;
const MAX_NEST:u8=6;
fn sha(data:&[u8],ctx:&Context)->Res<String>{
    let mut hash=Sha256::new();
    for piece in data.chunks(256<<10){ctx.checkpoint()?;hash.update(piece);}
    Ok(format!("{:x}",hash.finalize()))
}
fn uuid(id:&str)->Option<String>{
    if id.len()!=32||!id.bytes().all(|c|c.is_ascii_hexdigit()){return None;}
    Some(format!("{}-{}-{}-{}-{}",&id[..8],&id[8..12],&id[12..16],&id[16..20],&id[20..]).to_ascii_lowercase())
}
fn title(raw:&str)->String{
    let file=raw.rsplit(['/',':','\\']).next().unwrap_or("");
    let valid=file.chars().filter(|c|!c.is_control()&&!"*?\"<>|".contains(*c)).take(120).collect::<String>();
    let valid=valid.trim_matches([' ','.']);
    if valid.is_empty(){"智能对象".into()}else{valid.into()}
}
fn format(raw:&[u8])->Option<(&'static str,[u8;4])>{
    if raw.len()<8{return None;}
    Some(match &raw[..4]{
        b"8BPS" if raw[4]==0&&raw[5]==1=>("psd",*b"8BPS"),
        b"8BPS" if raw[4]==0&&raw[5]==2=>("psb",*b"8BPB"),
        b"\x89PNG" if raw[4..8]==*b"\r\n\x1a\n"=>("png",*b"PNGf"),
        b"GIF8"=>("gif",*b"GIFf"),
        b"MM\0*"|b"II*\0"=>("tif",*b"TIFF"),
        b"RIFF" if raw.get(8..12)==Some(b"WEBP")=>("webp",*b"WEBP"),
        _ if raw.starts_with(&[255,216,255])=>("jpg",*b"JPEG"),
        _ if raw.starts_with(b"BM")=>("bmp",*b"BMPf"),
        _=>return None,
    })
}
fn block(raw:&[u8])->Option<Fields>{
    if raw.len()>4<<20||!raw.starts_with(b"soLD")||!matches!(raw.get(4..8)?,b"\0\0\0\x04"|b"\0\0\0\x05"){return None;}
    let (_,f)=Reader::new(&raw[8..]).descriptor()?;
    Some(f)
}
fn object(v:&Field)->Option<&Fields>{match v{Field::Object(_,f)=>Some(f),_=>None}}
fn numeric(v:&Field)->Option<f64>{
    match v{Field::Int(n)=>Some(f64::from(*n)),Field::Real(n)|Field::Unit(_,n)=>Some(*n),_=>None}
}
fn size([w,h]:Coord)->Option<Coord>{
    (w>0&&h>0&&w<=mousedraw_canvas::MAX_SIDE&&h<=mousedraw_canvas::MAX_SIDE).then_some([w,h])
}
fn native_size(raw:&[u8])->Option<Coord>{
    let read=|p:usize|u32::from_be_bytes(raw[p..p+4].try_into().expect("checked image header"));
    match format(raw)?.0{
        "psd"|"psb" if raw.len()>=26=>size([read(18),read(14)]),
        "png" if raw.len()>=24&&&raw[12..16]==b"IHDR"=>size([read(16),read(20)]),
        _=>None,
    }
}
