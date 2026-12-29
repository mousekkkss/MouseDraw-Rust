//! C116 clears the layer contents, regardless of selection or current
//! mask target. Preserve the masks, position, effects and shared sources.
use super::*;
use mousedraw_canvas::effect;

pub fn check(doc:&Document)->Result<bool>{
    let l=doc.active_layer();
    if l.group{return Err("请只选择一个图层".into());}
    if l.locked||doc.ancestors(l.id).any(|p|p.locked)||paper::background(doc).is_some_and(|p|p.id==l.id){
        return Err("请先解锁图层或图层组".into());
    }
    if l.alpha_lock||l.lock_pixels{return Err("请先解除透明像素和图像像素锁定".into());}
    if effect::editing(l){return Err("请先完成滤镜原图编辑".into());}
    Ok(effect::protected(l)||l.metadata.contains_key("mousedraw.frame.v1")||l.metadata.get(effect::OLD_ROW)
        .is_some_and(|v|v.contains("\"comic\"")||v.contains("\"frame\"")))
}
/// Called on an isolated snapshot. The caller publishes the whole edit only
/// when the original project, revision and layer still match.
pub fn content(doc:&mut Document,w:&mut Work<'_>)->Result<()>{
    check(doc)?;
    let id=doc.active;
    let row=doc.active_layer().metadata.get(effect::OLD_ROW).cloned();
    let mut retired=None;
    if let Some(raw)=row{
        w.reserve(raw.len().saturating_mul(8))?;
        let mut data:serde_json::Value=serde_json::from_str(&raw).map_err(|_|"原图层参数无法读取")?;
        let fields=data.as_object_mut().ok_or("原图层参数无效")?;
        for k in ["text","gradient","adjustment","smart","frame","comic","vector","perspectiveWarp","warpSelection"]{fields.remove(k);}
        if let Some(source)=fields.get("filterBase").filter(|s|!s.is_null()){
            let n=source.as_u64().ok_or("滤镜原图编号无效")?;
            retired=Some(format!("mds1.plane.{n}"));
        }
        let updated=serde_json::to_string(&data).map_err(|_|"无法更新图层参数")?;
        doc.active_mut().metadata.insert(effect::OLD_ROW.into(),updated.into());
    }
    if let Some(source)=retired{
        if doc.layers.iter().any(|l|l.id!=id&&l.metadata.get(effect::OLD_ROW).is_some_and(|raw|{
            serde_json::from_str::<serde_json::Value>(raw).ok().and_then(|r|r["filterBase"].as_u64())
                .is_some_and(|n|format!("mds1.plane.{n}")==source)
        })){return Err("此滤镜原图由多个图层共用，请先在当前层合并滤镜".into());}
        doc.planes.insert(source,Tiles::default());
    }
    if doc.active_layer().metadata.contains_key(effect::STACK){
        doc.planes.insert(effect::source_key(id),Tiles::default());
    }
    let layer=doc.active_mut();
    for key in [effect::ADJUSTMENT,effect::TEXT,effect::SMART,"mousedraw.text.metrics.v1","mousedraw.frame.v1","psd.tagged"]{
        layer.metadata.remove(key);
    }
    layer.pixels=Tiles::default();
    layer.forget_exterior(false);
    doc.edit_mask=false;
    effect::prune(doc);
    w.checkpoint()
}
