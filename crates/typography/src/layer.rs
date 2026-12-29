use super::*;
use mousedraw_canvas::effect;
use serde_json::Value;

pub use effect::TEXT;
pub const METRICS:&str="mousedraw.text.metrics.v1";
#[derive(Serialize)]
struct Guides<'a>{
    frame:[f32;4],
    baselines:&'a [[[f32;2];2]],
}
pub fn is_text(layer:&Layer)->bool{!layer.group&&effect::text(layer)}

fn parse(raw:&str)->Result<Value>{
    if raw.len()>MAX_DATA{return Err(LIMIT.into());}
    serde_json::from_str(raw).map_err(error)
}
pub fn read(layer:&Layer)->Result<Spec>{
    let mut value=if let Some(raw)=layer.metadata.get(TEXT){
        parse(raw)?
    }else{
        let mut source=parse(layer.metadata.get(effect::OLD_ROW).ok_or(INVALID)?)?;
        source.get_mut("text").ok_or(INVALID)?.take()
    };
    if value["bubble"]["kind"].as_str().is_some_and(|v|v!="none"){
        return Err("此文字包含漫画气泡，已保留原始画面。请复制图层后栅格化，或另建文字层".into());
    }
    if value["value"].as_str().is_none()||value["font"].as_str().is_none(){return Err(INVALID.into());}
    let obj=value.as_object_mut().ok_or(INVALID)?;
    obj.retain(|_,v|!v.is_null());
    let spec:Spec=serde_json::from_value(value).map_err(error)?;
    spec.validate()?;
    Ok(spec)
}
fn detach(l:&mut Layer)->Result<()>{
    if let Some(raw)=l.metadata.get(effect::OLD_ROW){
        let mut value=parse(raw)?;
        if let Some(row)=value.as_object_mut()&&row.remove("text").is_some(){
            l.metadata.insert(effect::OLD_ROW.into(),value.to_string().into());
        }
    }
    l.metadata.remove(TEXT);
    // A rasterised copy must not silently resurrect an old native text tag.
    l.metadata.remove("psd.tagged");
    Ok(())
}
pub fn rasterize(layer:&mut Layer)->Result<bool>{
    if !is_text(layer){return Ok(false);}
    detach(layer)?;
    layer.metadata.remove(METRICS);
    Ok(true)
}
fn encode(spec:&Spec)->Result<String>{
    spec.validate()?;
    let data=serde_json::to_string(spec).map_err(error)?;
    if data.len()>MAX_DATA{return Err(LIMIT.into());}
    Ok(data)
}
/// Update the editable coordinates when the caller has already resampled a
/// whole layer. The affine convention matches the six SVG matrix parameters.
pub fn transform(layer:&mut Layer,[a,b,c,d,tx,ty]:[f32;6])->Result<bool>{
    if !is_text(layer){return Ok(false);}
    let mut spec=read(layer)?;
    let origin=Point::new(spec.x,spec.y).matrix([a,b,c,d])+Point::new(tx,ty);
    let [u,v,w,h]=spec.matrix;
    spec.x=origin.x;spec.y=origin.y;
    spec.matrix=[a*u+c*v,b*u+d*v,a*w+c*h,b*w+d*h];
    let data=encode(&spec)?;
    detach(layer)?;
    layer.metadata.insert(TEXT.into(),data.into());
    Ok(true)
}
fn title(s:&str)->String{
    let text=s.trim().lines().next().unwrap_or_default().chars().filter(|c|!c.is_control()).take(48).collect::<String>();
    if text.is_empty(){"文字".into()}else{text}
}
fn check(doc:&Document,id:LayerId,spec:&Spec)->Result<Spec>{
    let layer=doc.layer(id).ok_or(INVALID)?;
    if !is_text(layer)||!doc.editable(id)||layer.lock_pixels||layer.alpha_lock||effect::editing(layer)||effect::adjustment(layer){
        return Err("请先结束原图编辑，并解锁文字图层".into());
    }
    if effect::has_stack(layer){return Err("文字图层含可编辑滤镜，请先在副本上处理滤镜".into());}
    let old=read(layer)?;
    if (layer.lock_position||doc.ancestors(id).any(|l|l.lock_position))&&
        (spec.x!=old.x||spec.y!=old.y||spec.matrix!=old.matrix){return Err("图层位置已锁定".into());}
    Ok(old)
}
/// Resolve fonts and finish a fresh document-resolution raster before
/// publishing the metadata and pixels together. Preview tiles are never inputs.
pub fn apply(doc:&mut Document,editing:Option<LayerId>,spec:&Spec,fonts:&[Face<'_>],budget:usize,ctx:&Context)->Result<Metrics>{
    doc.validate()?;
    ctx.checkpoint()?;
    if spec.value.trim().is_empty(){return Err("请输入文字".into());}
    let previous=editing.map(|id|check(doc,id,spec)).transpose()?;
    let data=encode(spec)?;
    let view=Viewport::full(doc.dimensions(),doc.depth);
    let mut next=doc.clone();
    let id=if let Some(id)=editing{id}else{
        let parent=if doc.active_layer().group{Some(doc.active)}else{doc.active_layer().parent};
        if parent.is_some_and(|i|!doc.editable(i)){return Err("请先解锁或显示目标图层组".into());}
        let id=doc.next_id();
        let mut layer=Layer::empty(id,title(&spec.value));layer.parent=parent;
        let pos=doc.active_index().ok_or(INVALID)?+usize::from(!doc.active_layer().group);
        next.layers.insert(pos,layer);
        if let Some(folder)=parent.and_then(|p|next.layer_mut(p)){folder.expanded=true;}
        next.canonicalize()?;
        id
    };
    next.active=id;next.edit_mask=false;
    next.validate()?;
    let output=render(spec,fonts,view,budget.checked_sub(data.len()).ok_or(LIMIT)?,ctx)?;
    let l=next.active_mut();
    if let Some(old)=previous{
        if l.name==title(&old.value){l.name=title(&spec.value);}
        detach(l)?;
    }
    l.forget_exterior(false);
    l.metadata.remove(METRICS);
    if spec.path.is_none()&&!spec.warp.active()&&output.metrics.rows<=4096{
        let guides=Guides{frame:output.metrics.frame,baselines:&output.metrics.baselines};
        let raw=serde_json::to_string(&guides).map_err(error)?;
        if raw.len()<=512<<10{l.metadata.insert(METRICS.into(),raw.into());}
    }
    l.metadata.insert(TEXT.into(),data.into());
    l.pixels=output.pixels;
    next.validate()?;
    ctx.checkpoint()?;
    *doc=next;
    Ok(output.metrics)
}
