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
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Editor;
    #[test]
    fn whole_layer_clear_keeps_selection_mask_and_opaque_legacy_metadata(){
        for depth in [Depth::Eight,Depth::Sixteen]{
            let mut d=Document::new(215,113,depth).unwrap();
            let a=d.active_mut();
            a.pixels.row_mut(156,63,215)[0]=[202,707,9911,54321];
            a.mask=Some(Tiles::default());a.mask_default=31001;
            a.metadata.insert(effect::OLD_ROW.into(),r#"{"gradient":{"v":9},"foreign":{"original":true},"vectorMask":{"items":[]}}"#.into());
            a.metadata.insert("mousedraw.crop.pixels".into(),"true".into());
            a.metadata.insert("mousedraw.crop.mask".into(),"true".into());
            d.edit_mask=true;
            d.selection=Some(Selection::new(d.dimensions(),115));
            assert_eq!(check(&d),Ok(true));
            let mut e=Editor::new(d);
            let context=Context::standalone();
            e.edit("清除图层",|d|content(d,&mut Work::new(&context,1024*1024))).unwrap();
            let doc=e.doc();let row=doc.active_layer();
            assert!(!doc.edit_mask&&row.pixels.is_empty()&&row.mask.is_some());
            assert_eq!(row.mask_default,31001);
            assert!(!row.metadata.contains_key("mousedraw.crop.pixels"));
            assert!(row.metadata.contains_key("mousedraw.crop.mask"));
            let kept:serde_json::Value=serde_json::from_str(&row.metadata[effect::OLD_ROW]).unwrap();
            assert!(kept.get("gradient").is_none());
            assert!(kept["vectorMask"]["items"].is_array());
            assert_eq!(kept["foreign"]["original"],true);
            assert_eq!(doc.selection.as_ref().unwrap().base(),115);
            assert!(e.undo());assert!(e.doc().edit_mask);
            assert_eq!(e.doc().active_layer().pixels.row(156,63,215)[0],[202,707,9911,54321]);
            assert!(effect::gradient(e.doc().active_layer()));
        }
    }
    #[test]
    fn clearing_locked_or_corrupt_content_cannot_replace_a_document(){
        let mut d=Document::new(90,90,Depth::Sixteen).unwrap();
        d.active_mut().metadata.insert(effect::OLD_ROW.into(),"{".into());
        d.active_mut().pixels.row_mut(0,0,90)[0]=[102,803,3900,45731];
        let mut e=Editor::new(d);let state=e.revision();
        let ctx=Context::standalone();
        assert!(e.edit("clear",|d|content(d,&mut Work::new(&ctx,1000))).is_err());
        assert_eq!(state,e.revision());
        assert_eq!(e.doc().active_layer().pixels.row(0,0,90)[0],[102,803,3900,45731]);
        e.edit("lock",|d|{d.active_mut().lock_pixels=true;Ok(())}).unwrap();
        assert!(check(e.doc()).is_err());
    }
}
