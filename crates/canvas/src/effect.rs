//! Ownership rules for auxiliary images. No filter evaluation runs while a
//! brush stroke is using the document. Clones get separate keys and share pages.
use crate::{Document,Layer,LayerId};
use std::{collections::BTreeSet,sync::Arc,cell::RefCell};
use crate::descriptor_cache::Cache;
use mousedraw_tone::{Adjustment,Program};
use crate::{Color,Blend,blend_at,interpolate};

pub const STACK:&str = "mousedraw.fx.stack.v1";
pub const SOURCE_EDIT:&str = "mousedraw.fx.source-edit.v1";
pub const ADJUSTMENT:&str = "mousedraw.adjustment.v1";
pub const TEXT:&str="mousedraw.text.v1";
pub const SMART:&str="mousedraw.smart";
pub const OLD_ROW:&str="mds1.row";
const PREFIX:&str="mousedraw.fx.v1.";

pub fn plane_prefix(owner:LayerId)->String { format!("{PREFIX}{owner}.") }
pub fn source_key(owner:LayerId)->String {format!("{}source",plane_prefix(owner))}
pub fn mask_key(owner:LayerId,slot:usize)->String {format!("{}mask.{slot}",plane_prefix(owner))}
pub fn depth_key(owner:LayerId,slot:usize)->String {format!("{}depth.{slot}",plane_prefix(owner))}

#[derive(Clone)]
struct Memo{
    has_stack:bool,
    adjustment:bool,
    text:bool,
    vector:bool,
    smart:bool,
    gradient:bool,
    program:Option<Arc<Program>>,
}
thread_local!{
    static CACHE:RefCell<Cache<Memo>> = RefCell::new(Cache::new());
}
fn valid_legacy_text(t:&serde_json::Value)->bool{
    t["font"].is_string()&&t["value"].is_string()&&["x","y","size","spacing","stroke"]
        .iter().all(|&k|t[k].as_f64().is_some_and(f64::is_finite))
}
fn parse(data:&Arc<str>,old:bool)->Memo{
    let mut result=Memo{has_stack:false,adjustment:!old,text:false,vector:false,smart:false,gradient:false,program:None};
    if data.len()>8<<20{
        result.has_stack=old&&data.contains("filterBase");
        result.adjustment=!old||data.contains("adjustment");
        if old{
            result.vector=data.contains("\"vector\"");
            result.smart=data.contains("\"smart\"");
            result.gradient=data.contains("\"gradient\"");
            #[derive(serde::Deserialize)]
            struct TextRow{text:serde_json::Value}
            result.text=serde_json::from_str::<TextRow>(data).is_ok_and(|r|valid_legacy_text(&r.text));
        }
        return result
    }
    let model=if old{
        let Ok(v)=serde_json::from_str::<serde_json::Value>(data)else{
            result.has_stack=data.contains("filterBase");result.adjustment=data.contains("adjustment");
            return result
        };
        result.text=valid_legacy_text(&v["text"]);
        result.vector=v["vector"]["items"].is_array();
        result.gradient=v["gradient"].is_object();
        result.smart=v["smart"].is_object()||v["smart"].as_bool()==Some(true);
        result.has_stack=!v["filterBase"].is_null();
        result.adjustment=!v["adjustment"].is_null();
        if !result.adjustment{return result}
        mousedraw_tone::legacy(&v["adjustment"]).ok()
    }else{serde_json::from_str::<Adjustment>(data).ok()};
    result.program=model.and_then(|a|Program::compile(Arc::new(a)).ok()).map(Arc::new);
    result
}
pub(super) fn trim_descriptors() {
    CACHE.with(|c| c.borrow_mut().clear());
}

#[cfg(test)]
pub(super) fn reference_cache(enabled: bool) {
    CACHE.with(|c| c.borrow_mut().reference(if enabled { 24 } else { 0 }));
}

fn cached(data: &Arc<str>, old: bool) -> Memo {
    CACHE.with(|cache| {
        cache.borrow_mut().resolve(data, old, || {
            let item = parse(data, old);
            // Each channel program can populate 256 pages of 256 RGB16 words.
            let bytes = item.program.as_ref().map_or(0, |p| {
                let fixed = if matches!(p.settings.command, 78 | 79 | 83..=85 | 90) {
                    408 << 10
                } else {
                    24 << 10
                };
                data.len().saturating_add(fixed)
            });
            (item, bytes)
        })
    })
}
fn has_legacy(l:&Layer,field:&str)->bool{
    l.metadata.get(OLD_ROW).is_some_and(|data|{
        let entry=cached(data,true);
        if field=="filterBase"{entry.has_stack}else{entry.adjustment}
    })
}
/// Cache identity is weak so a closed project does not keep its auxiliary
/// images alive. Invalid or unknown recipes continue to show their raster.
pub fn compiled(l:&Layer)->Option<Arc<Program>>{
    if let Some(data)=l.metadata.get(ADJUSTMENT){cached(data,false).program}
    else{l.metadata.get(OLD_ROW).and_then(|data|cached(data,true).program)}
}
pub fn set_adjustment(l:&mut Layer,a:&Adjustment)->Result<(),String>{
    a.validate()?;
    let data=serde_json::to_string(a).map_err(|e|e.to_string())?;
    if data.len()>8<<20{return Err("调整图层参数过大".into())}
    if let Some(old)=l.metadata.get(OLD_ROW){
        let mut v:serde_json::Value=serde_json::from_str(old).map_err(|e|e.to_string())?;
        if let Some(row)=v.as_object_mut(){row.remove("adjustment");}
        l.metadata.insert(OLD_ROW.into(),v.to_string().into());
    }
    l.metadata.insert(ADJUSTMENT.into(),data.into());
    Ok(())
}
pub fn adjust_pixel(program:&Program,original:Color,opacity:u16,mode:Blend,x:u32,y:u32)->Color{
    if opacity==0||original[3]==0{return original}
    let result=program.apply(original,x,y);
    if mode==Blend::Normal{return interpolate(original,result,opacity)}
    let mut top=result;top[3]=65535;
    let mut bottom=original;bottom[3]=65535;
    let mut mixed=blend_at(bottom,top,opacity,mode,x,y);
    mixed[3]=original[3];mixed
}
pub fn has_stack(l:&Layer)->bool {
    l.metadata.contains_key(STACK)||has_legacy(l,"filterBase")
}
pub fn adjustment(l:&Layer)->bool { l.metadata.contains_key(ADJUSTMENT)||has_legacy(l,"adjustment") }
pub fn editing(l:&Layer)->bool {
    l.metadata.contains_key(STACK)&&l.metadata.get(SOURCE_EDIT).is_some_and(|s|s.as_ref()=="true")
}
pub fn text(l:&Layer)->bool{
    l.metadata.contains_key(TEXT)||l.metadata.get(OLD_ROW).is_some_and(|v|cached(v,true).text)
}
pub fn vector(l:&Layer)->bool {
    l.metadata.get(OLD_ROW).is_some_and(|v|cached(v,true).vector)
}
pub fn smart(l:&Layer)->bool{
    l.metadata.contains_key(SMART)||l.metadata.get(OLD_ROW).is_some_and(|v|cached(v,true).smart)
}
pub fn gradient(l:&Layer)->bool{
    l.metadata.get(OLD_ROW).is_some_and(|v|cached(v,true).gradient)
}
pub fn protected(l:&Layer)->bool {
    gradient(l)||vector(l)||smart(l)||text(l)||adjustment(l)||(has_stack(l)&&!editing(l))
}

pub fn duplicate(d:&mut Document,old:LayerId,new:LayerId)->Result<(),String>{
    if old==new {return Err("滤镜副本必须使用新图层编号".into())}
    let before=plane_prefix(old);
    let after=plane_prefix(new);
    let copies:Vec<_>=d.planes.range(before.clone()..).take_while(|(key,_)|key.starts_with(&before))
        .map(|(key,tiles)|(format!("{after}{}",&key[before.len()..]),tiles.clone())).collect();
    if d.planes.len().saturating_add(copies.len())>4096||copies.iter().any(|(key,_)|d.planes.contains_key(key)){
        return Err("滤镜原图或蒙版数量超出工程容量，未复制图层".into())
    }
    d.planes.extend(copies);
    Ok(())
}
fn prune_smart_sources(d:&mut Document){
    const PREFIX:&str="mousedraw.smart.source.";
    if !d.assets.keys().any(|k|k.starts_with(PREFIX)){return;}
    #[derive(serde::Deserialize)]
    struct Source<'a>{id:&'a str}
    let mut used=BTreeSet::new();
    for l in &d.layers{
        if let Some(v)=l.metadata.get(SMART){
            if v.len()>4096{return;}
            let Ok(item)=serde_json::from_str::<Source>(v)else{return;};
            if item.id.len()!=32||!item.id.bytes().all(|c|c.is_ascii_hexdigit()){return;}
            used.insert(item.id);
        }
    }
    d.assets.retain(|k,_|k.strip_prefix(PREFIX).is_none_or(|id|used.contains(id)));
}
pub fn prune(d:&mut Document){
    prune_smart_sources(d);
    if d.planes.is_empty(){return}
    let live:BTreeSet<_>=d.layers.iter().filter(|l|l.metadata.contains_key(STACK)).map(|l|l.id).collect();
    d.planes.retain(|key,_|{
        key.strip_prefix(PREFIX).and_then(|s|s.split_once('.')).and_then(|(id,_)|id.parse::<LayerId>().ok())
            .is_none_or(|id|live.contains(&id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth,Tiles};
    #[test]
    fn paths_and_vector_masks_keep_separate_edit_permissions(){
        let mut l=Layer::empty(1,"对象");
        l.metadata.insert(OLD_ROW.into(),r#"{"vectorMask":{"items":[]}}"#.into());
        assert!(!protected(&l));
        l.metadata.insert(OLD_ROW.into(),r#"{"vector":{"items":[]}}"#.into());
        assert!(protected(&l)&&vector(&l));
    }
    #[test]
    fn only_valid_legacy_type_layers_block_direct_paint(){
        let mut d=Document::new(32,32,Depth::Sixteen).unwrap();
        let l=d.active_mut();
        for raw in [r#"{"text":null}"#,r#"{"text":"caption"}"#,r#"{"text":{"value":"abc"}}"#,r#"{"name":"text"}"#]{
            l.metadata.insert(OLD_ROW.into(),raw.into());
            assert!(!protected(l))
        }
        l.metadata.insert(OLD_ROW.into(),r#"{"text":{"value":"abc","font":"sans","x":0,"y":8,"size":12,"stroke":0,"spacing":0}}"#.into());
        assert!(text(l)&&protected(l));
        l.metadata.remove(OLD_ROW);
        assert!(!protected(l));
        l.metadata.insert(TEXT.into(),"{}".into());
        assert!(protected(l))
    }
    #[test]
    fn auxiliary_pages_share_on_copy_but_do_not_dangle_on_removal(){
        let mut d=Document::new(128,128,Depth::Sixteen).unwrap();
        let mut src=Tiles::default();
        src.row_mut(0,0,128)[0]=[123,11,2,1];
        d.planes.insert(source_key(1),src);
        d.planes.insert("other.extension".into(),Tiles::default());
        d.active_mut().metadata.insert(STACK.into(),"[]".into());
        assert!(protected(d.active_layer()));
        duplicate(&mut d,1,2).unwrap();
        let mut copy=d.active_layer().clone();copy.id=2;
        d.layers.push(copy);
        assert!(d.planes[&source_key(1)].same(&d.planes[&source_key(2)]));
        d.planes.get_mut(&source_key(2)).unwrap().row_mut(0,0,128)[0][0]=56;
        assert_eq!(d.planes[&source_key(1)].pixel(0,0)[0],123);
        d.layers.remove(0);d.active=2;
        prune(&mut d);
        assert!(!d.planes.contains_key(&source_key(1)));
        assert!(d.planes.contains_key(&source_key(2))&&d.planes.contains_key("other.extension"));
        d.active_mut().metadata.insert(SOURCE_EDIT.into(),"true".into());
        assert!(editing(d.active_layer())&&!protected(d.active_layer()));
    }
}
