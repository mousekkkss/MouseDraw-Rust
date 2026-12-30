//! MDS 1 stores the editable mask in the layer record. The independent A16
//! cache in MDS 2 is dispensable only when those exact paths reproduce it.
use crate::{BUDGET, MISSING, Result};
use mousedraw_canvas::{Document, Layer, vector_mask};
use mousedraw_paths::{Work, layer_mask};
use mousedraw_workset::Context;

const GROUP:&str="旧版无法还原图层组上的矢量蒙版，请保留 MDS 2 原稿";
const STALE:&str="矢量蒙版与其可编辑路径不一致，已保留原稿，请重新生成蒙版或改存 MDS 2";

pub(super) fn check(doc:&Document,l:&Layer,bytes:usize,ctx:&Context)->Result<usize>{
    if !l.metadata.contains_key(vector_mask::BASE){return Ok(0);}
    ctx.checkpoint()?;
    if l.group{return Err(GROUP.into());}
    let (cache,base)=vector_mask::for_layer(doc,l).ok_or(MISSING)?;
    let mask=layer_mask(l)?.filter(|m|m.enabled).ok_or(STALE)?;
    if bytes<256<<10{return Err(BUDGET.into());}
    let raster=mask.rasterize(doc.dimensions(),Work::new(ctx,bytes))?;
    if raster.base()!=base{return Err(STALE.into());}
    let mut pages=0;
    for (key,coverage) in raster.iter(){
        ctx.checkpoint()?;
        if coverage.iter().all(|&a|a==base){continue;}
        let page=cache.tile(key).ok_or(STALE)?;
        if !(0..mousedraw_canvas::SIDE).flat_map(|y|page.row(y)).zip(coverage).all(|(&p,&a)|p==[0,0,0,a]){
            return Err(STALE.into());
        }
        pages+=1;
    }
    if pages!=cache.len(){return Err(STALE.into());}
    Ok(1)
}
