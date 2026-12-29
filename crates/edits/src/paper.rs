//! A flat colour can stay virtual in the document. A background that
//! contains artwork remains a full image plane. Its role is explicit; a
//! locked white layer alone does not identify a background.
use super::*;
use serde_json::{Value,json};
use std::collections::BTreeMap;
const ROW:&str="mds1.row";
const TITLE:&str="mousedraw.paper.title";
const HIDDEN:&str="mousedraw.paper.hidden";
fn field(l:&Layer,key:&str)->bool{
    l.metadata.get(ROW).filter(|s|s.contains(key))
        .and_then(|s|serde_json::from_str::<Value>(s).ok()).is_some_and(|r|r[key]==true)
}
fn update(l:&mut Layer,f:impl FnOnce(&mut Value))->Result<()>{
    let mut row=match l.metadata.get(ROW){
        Some(old)=>serde_json::from_str(old).map_err(|_|"不能改写未知图层参数")?,
        None=>json!({}),
    };
    if !row.is_object(){return Err("原始图层属性损坏".into());}
    f(&mut row);
    l.metadata.insert(ROW.into(),row.to_string().into());Ok(())
}
pub fn reference(l:&Layer)->bool{field(l,"reference")}
pub fn toggle_reference(d:&mut Document,ids:&[u64])->Result<()>{
    let on=!reference(d.active_layer());
    let mut layers=d.layers.clone();
    for l in &mut layers{
        if ids.contains(&l.id)||l.id==d.active{update(l,|row|row["reference"]=json!(on))?;}
    }
    d.layers=layers;Ok(())
}
pub fn hidden(d:&Document)->Option<Color>{
    d.metadata.get(HIDDEN).and_then(|v|serde_json::from_str(v).ok())
}
pub fn title(d:&Document)->&str{
    d.metadata.get(TITLE).map_or("纸张",|v|v.as_ref())
}
pub fn background(d:&Document)->Option<&Layer>{
    d.layers.first().filter(|l|l.locked&&l.parent.is_none()&&!l.clip&&!l.group&&l.mask.is_none()
        &&l.opacity==FULL&&l.fill_opacity==FULL&&l.blend==Blend::Normal&&field(l,"background"))
}
pub fn has_paper(d:&Document)->bool{d.paper.is_some()||hidden(d).is_some()||background(d).is_some()}
pub fn visibility(d:&mut Document,visible:bool){
    if visible{
        if d.paper.is_none()&&background(d).is_none(){d.paper=hidden(d).or(Some([FULL;4]));}
        d.metadata.remove(HIDDEN);
    }else if let Some(old)=d.paper.take(){
        d.metadata.insert(HIDDEN.into(),json!(old).to_string().into());
    }
}
fn label(name:&str,default:&str)->String{
    let clean=name.trim().chars().filter(|c|!c.is_control()).take(120).collect::<String>();
    if clean.is_empty(){default.into()}else{clean}
}
/// Build at most four solid pages for one colour (interior, two strips and
/// the corner). COW detaches only a touched tile during subsequent painting.
pub fn solid(size:Coord,color:Color,w:&mut Work<'_>)->Result<Tiles>{
    let dims=size.map(|n|n.div_ceil(EDGE)as usize);
    w.reserve(dims[0].saturating_mul(dims[1]).saturating_mul(80))?;
    let mut pages=BTreeMap::<Coord,Arc<Tile>>::new();let mut tiles=Tiles::default();
    for key in keys(size){
        w.checkpoint()?;
        let dims=[0,1].map(|i|(size[i]-key[i]*EDGE).min(EDGE));
        if let std::collections::btree_map::Entry::Vacant(e)=pages.entry(dims){
            w.page()?;
            let mut pixels=vec![CLEAR;PIXELS];
            for row in pixels.chunks_exact_mut(SIDE).take(dims[1]as usize){row[..dims[0]as usize].fill(color);}
            e.insert(Arc::new(Tile::from_pixels(pixels).ok_or("生成用纸失败")?));
        }
        tiles.set(key,Some(pages[&dims].clone()));
    }
    Ok(tiles)
}
pub fn release(d:&mut Document,name:&str,w:&mut Work<'_>)->Result<()>{
    w.checkpoint()?;
    if let Some(bg)=background(d){
        let mut l=bg.clone();
        update(&mut l,|r|{
            r["background"]=json!(false);
            if let Some(map)=r.as_object_mut(){map.remove("paperColor");}
        })?;
        l.locked=false;l.lock_pixels=false;l.lock_position=false;l.alpha_lock=false;
        l.name=label(name,&l.name);d.active=l.id;
        d.layers[0]=l;
    }else{
        if d.layers.len()>=MAX_LAYERS{return Err("图层数量已达上限".into());}
        let color=d.paper.or_else(||hidden(d)).ok_or("当前没有用纸或背景")?;
        let mut l=Layer::empty(d.next_id(),label(name,title(d)));
        l.visible=d.paper.is_some();l.pixels=solid(d.dimensions(),color,w)?;
        d.active=l.id;d.paper=None;d.layers.insert(0,l);
    }
    d.metadata.remove(HIDDEN);d.metadata.remove(TITLE);d.edit_mask=false;
    Ok(())
}
pub fn as_background(d:&mut Document,mut color:Color,w:&mut Work<'_>)->Result<()>{
    if has_paper(d){return Err("已有背景，请先从背景建立图层".into());}
    let source=d.active_layer();
    if source.group||mousedraw_canvas::effect::adjustment(source){return Err("请选择一个图像图层".into());}
    if source.locked||source.lock_pixels||source.lock_position||d.ancestors(source.id).any(|l|l.locked)
        ||mousedraw_canvas::effect::editing(source){return Err("请先解锁图层并结束原稿编辑".into());}
    color[3]=FULL;color=quantize(color,d.depth);
    let mut result=Layer::empty(source.id,"背景");
    result.visible=source.visible;result.tag=source.tag;result.locked=true;
    if let Some(raw)=source.metadata.get(ROW)&&let Ok(v)=serde_json::from_str::<Value>(raw)&&let Some(id)=v["id"].as_str(){
        result.metadata.insert(ROW.into(),json!({"id":id}).to_string().into());
    }
    update(&mut result,|r|r["background"]=json!(true))?;
    let mut isolated=d.clone();let mut item=source.clone();
    item.visible=true;item.parent=None;item.clip=false;item.blend=Blend::Normal;
    isolated.layers=vec![item];isolated.paper=Some(color);isolated.selection=None;isolated.edit_mask=false;
    result.pixels=solid(d.dimensions(),color,w)?;
    for (key,_) in source.pixels.iter(){
        w.page()?;
        let mut values=flatten_tile(&isolated,key,true);
        if d.depth==Depth::Eight{for p in &mut values{*p=quantize(*p,d.depth);}}
        result.pixels.set(key,Tile::from_pixels(values).map(Arc::new));
    }
    let mut next=d.clone();
    let group=source.parent;
    let mut remove=group;
    next.layers.retain(|l|l.id!=source.id);
    while let Some(id)=remove{
        if next.layers.iter().any(|l|l.parent==Some(id)){break;}
        remove=next.layer(id).and_then(|l|l.parent);
        next.layers.retain(|l|l.id!=id);
    }
    next.layers.insert(0,result);
    let mut first=BTreeSet::new();
    for l in &mut next.layers{if first.insert(l.parent){l.clip=false;}}
    next.edit_mask=false;
    mousedraw_canvas::effect::prune(&mut next);
    mousedraw_canvas::vector_mask::prune(&mut next);
    mousedraw_smart::prune(&mut next);
    next.canonicalize()?;next.validate()?;w.checkpoint()?;
    *d=next;Ok(())
}
pub fn paper_color(d:&Document,w:&Work<'_>)->Result<Color>{
    if let Some(p)=d.paper.or_else(||hidden(d)){return Ok(p);}
    let bg=background(d).ok_or("当前没有用纸或背景")?;
    let p=bg.pixels.pixel(0,0);
    let error="背景中有图像，请先将背景转为普通图层";
    if p[3]!=FULL{return Err(error.into());}
    let mut seen=BTreeSet::new();
    for key in keys(d.dimensions()){
        w.checkpoint()?;
        let tile=bg.pixels.tile(key).ok_or(error)?;
        let [x,y]=d.tile_size(key);
        if !seen.insert((Arc::as_ptr(tile),x,y)){continue;}
        for row in tile.pixels().chunks_exact(SIDE).take(y as usize){
            if row[..x as usize].iter().any(|&v|v!=p){return Err(error.into());}
        }
    }
    Ok(p)
}
pub fn color(d:&mut Document,create:bool,mut p:Color,name:&str,w:&mut Work<'_>)->Result<()>{
    let name=label(name,"纸张");p[3]=FULL;p=quantize(p,d.depth);
    if create{
        if has_paper(d){return Err("当前工程已有用纸或背景".into());}
    }else{
        paper_color(d,w)?;
        if background(d).is_some(){
            let pixels=solid(d.dimensions(),p,w)?;
            let mut bg=d.layers[0].clone();bg.pixels=pixels;bg.name=name;
            let [r,g,b,_]=rgba8(p);
            update(&mut bg,|v|v["paperColor"]=json!(format!("#{r:02x}{g:02x}{b:02x}")))?;
            d.layers[0]=bg;
            return Ok(());
        }
    }
    if create||d.paper.is_some(){d.paper=Some(p);}else{d.metadata.insert(HIDDEN.into(),json!(p).to_string().into());}
    d.metadata.insert(TITLE.into(),name.into());
    Ok(())
}
#[cfg(test)]
mod tests;
