//! Legacy vector masks live in the layer JSON. Their raster coverage is
//! separate from the editable brush mask. Do not expose hidden colour by
//! constructing an apparently valid document without that coverage.
use crate::{Budget,BUDGET,INVALID,Result,directory,manifest};
use mousedraw_canvas::{Document,Layer,Tiles,tiles,vector_mask};
use mousedraw_workset::Context;
use std::sync::Arc;

struct Projected{
    base:Arc<str>,
    pixels:Tiles,
    bytes:usize,
}

fn project(
    d:&Document,l:&Layer,marked:bool,ready:bool,free:usize,ctx:&Context,
)->Result<Option<Projected>>{
    let missing=||->Result<Option<Projected>>{
        if marked&&!ready {Err("找不到蒙版对应的可编辑路径或覆盖面".into())}else{Ok(None)}
    };
    let Some(row)=l.metadata.get(manifest::ROW)else{return missing()};
    if !row.contains("\"vectorMask\"")&&!row.contains("\\u"){return missing();}
    // layer_mask uses the canonical editable-path decoder. Reserve both
    // the parsed layer and the selected path subtree during its conversion.
    let mut budget=Budget(free/2);
    directory::reserve_json(row.as_bytes(),&mut budget)?;
    let Some(mask)=mousedraw_paths::layer_mask(l)? else{return missing()};
    if !mask.enabled{return missing();}
    let available=budget.0*2;
    let coverage=mask.rasterize(d.dimensions(),mousedraw_paths::Work::new(ctx,available))?;
    let bytes=coverage.iter().count().saturating_mul(tiles::BYTES+768).saturating_add(512);
    if bytes.saturating_add(coverage.bytes())>available{return Err(BUDGET.into());}
    ctx.checkpoint()?;
    // Construct into an isolated, empty shell. No clone of the source's
    // potentially large attachment table or layer names is needed.
    let mut tmp=Document::new(d.width,d.height,d.depth)?;
    let id=tmp.active;
    vector_mask::set(&mut tmp,id,Some(&coverage))?;
    let pixels=tmp.planes.remove(&vector_mask::key(id)).ok_or(INVALID)?;
    let base=tmp.active_mut().metadata.remove(vector_mask::BASE).ok_or(INVALID)?;
    Ok(Some(Projected{base,pixels,bytes}))
}

/// Complete a newly loaded image before displaying, flattening, placing or
/// saving it. The allowance excludes the already loaded document. Valid
/// native coverage is authoritative on normal opens. Recovery can recreate
/// damaged cached pages, but retains the underlying paths and paint.
pub fn complete_masks(d:&mut Document,repair:bool,mut free:usize,ctx:&Context)->Result<Vec<String>>{
    let mut install=Vec::new();
    let mut hidden=Vec::new();
    let mut notes=Vec::new();
    for (index,l) in d.layers.iter().enumerate(){
        ctx.checkpoint()?;
        let present=l.metadata.contains_key(vector_mask::BASE);
        let cached=present&&vector_mask::for_layer(d,l).is_some();
        if cached&&!repair{continue;}
        let marked=present||d.planes.contains_key(&vector_mask::key(l.id));
        match project(d,l,marked,cached,free,ctx) {
            Ok(None)=>{}
            Ok(Some(plane))=>{
                free=free.checked_sub(plane.bytes).ok_or(BUDGET)?;
                install.push((index,plane));
            }
            Err(error)=>{
                ctx.checkpoint()?;
                if !repair{
                    return Err(format!("图层 {} 的矢量蒙版无法还原，已停止读取以免显示被遮挡的像素。请提高内存上限或尝试修复副本。{error}",l.id));
                }
                hidden.push(index);
                if notes.len()<12{
                    notes.push(format!("修复副本已隐藏图层 {}，保留了像素和无法还原的矢量蒙版记录。{error}",l.id));
                }
            }
        }
    }
    if hidden.len()>notes.len(){
        notes.push(format!("共有 {} 个蒙版未能还原，对应图层已隐藏，请保留原工程。",hidden.len()));
    }
    ctx.checkpoint()?;
    for (index,mask) in install{
        let l=&mut d.layers[index];
        l.metadata.insert(vector_mask::BASE.into(),mask.base);
        d.planes.insert(vector_mask::key(l.id),mask.pixels);
    }
    for index in hidden{d.layers[index].visible=false;}
    Ok(notes)
}
