//! Self-contained sources and independently positioned smart instances.
//! Stored metadata grants no authority to access a file. Only explicit paths
//! passed by the host's current file-picker session are ever opened.
#![forbid(unsafe_code)]
use mousedraw_canvas::{self as canvas,Layer,Document,Depth,Coord,Tiles,Color,Blend,effect,tiles,vector_mask};
use mousedraw_workset::Context;
use mousedraw_interchange as io;
use mousedraw_mds as mds;
use serde::{Serialize,Deserialize};
use sha2::{Digest,Sha256};
use std::{collections::{BTreeMap,BTreeSet},sync::Arc,path::Path};
mod source;
mod original;
mod project;
mod content;
mod group;
pub mod comps;
#[cfg(test)]
mod tests;
#[cfg(test)]
#[path="../../interchange/src/camera/fixture.rs"]
mod camera_fixture;
pub use source::{Source,Format,Object,info,source,export_bytes,is_smart,prune};
pub use original::{Attachment,Payload,PayloadKind,has_original,extract_content,extract_original};
pub use original::{CROP_SOURCE,has_legacy_crop,recover_crop,original_choices};
pub use content::{place,replace,embed,rasterize,independent,reset,transform,transform_canvas,upgrade};
pub use group::{convert,unpack,isolate_layer};
pub use project::{Fit,Matrix};
pub type Result<T>=std::result::Result<T,String>;
pub const MAX_DEPTH:u8=6;
pub const MAX_SOURCE:usize=512<<20;
const PREFIX:&str="mousedraw.smart.source.";
const META:&str=effect::SMART;
const LIMIT:&str="智能对象原稿或投影超出工作内存，请缩小原稿或提高内存上限";
const BAD:&str="智能对象参数或原稿损坏，已保留当前画面";
const MISS:&str="找不到智能对象，可能已删除或栅格化";
const LOCK:&str="请先解锁智能对象并结束原图编辑";
const LEVEL:&str="智能对象最多嵌套六层，请先整理内部原稿";
const MIB:usize=1<<20;
const PAGE:usize=tiles::BYTES+512;
fn memory(d:&Document,budget:usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    let mut fixed=std::mem::size_of::<Document>();
    for (name,asset) in &d.assets{
        fixed=fixed.saturating_add(name.len()+256).saturating_add(asset.len());
    }
    for name in d.planes.keys(){fixed=fixed.saturating_add(name.len()+192);}
    for layer in &d.layers{fixed=fixed.saturating_add(layer.name.len()+std::mem::size_of::<Layer>());}
    for fields in std::iter::once(&d.metadata).chain(d.layers.iter().map(|l|&l.metadata)){
        for (key,value) in fields{
            fixed=fixed.saturating_add(key.len()+192).saturating_add(value.len());
        }
    }
    let pages=mds::tile_charge(d,budget.saturating_sub(fixed),ctx)?;
    Ok(fixed.saturating_add(pages))
}
fn title(name:&str)->String{
    let value=name.rsplit(['\\','/',':']).next().unwrap_or("").chars()
        .filter(|c|!c.is_control()&&!"*?\"<>|".contains(*c)).take(120).collect::<String>();
    let value=value.trim_matches([' ','.']);
    if value.is_empty(){"智能对象".into()}else{value.into()}
}
fn writable(d:&Document,id:u64)->Result<&Layer>{
    let l=d.layer(id).ok_or(MISS)?;
    if l.locked||l.lock_pixels||d.ancestors(id).any(|p|p.locked)||effect::editing(l){return Err(LOCK.into());}
    Ok(l)
}
fn publish(d:&mut Document,mut next:Document,ctx:&Context)->Result<()>{
    next.canonicalize()?;
    next.validate()?;
    ctx.checkpoint()?;
    *d=next;
    Ok(())
}
