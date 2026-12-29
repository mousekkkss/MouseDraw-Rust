//! Non-destructive layer appearances. The document owns its original pixels
//! and a bounded descriptor. Computed blocks are disposable and thread-local.
use crate::{Blend,CLEAR,Color,Coord,Document,EDGE,Layer,LayerId,PIXELS,SIDE,Tiles,blend_at,interpolate,mul,tiles};
use crate::effect::OLD_ROW;
use mousedraw_style::{Appearance,Knockout,Pixels,Program,Rect,Style,MAX_BYTES};
use std::{cell::RefCell,collections::VecDeque,sync::{Arc,Weak}};
mod cache;
mod stack;
mod source;
#[cfg(test)]mod tests;

#[derive(serde::Deserialize)]
struct Row{style:Option<serde_json::Value>}

pub fn read(layer:&Layer)->Result<Option<Style>,String>{
    let Some(text)=layer.metadata.get(OLD_ROW)else{return Ok(None)};
    if text.len()>MAX_BYTES{return Err("图层扩展信息过大，未解析样式".into())}
    let row:Row=serde_json::from_str(text).map_err(|_|"无法读取此图层的扩展信息")?;
    row.style.map(Style::read).transpose()
}
/// Preserve unrelated text, vector and other legacy fields. Validate and
/// compile before replacing the descriptor, even for imported presets.
pub fn set(layer:&mut Layer,style:Option<&Style>)->Result<(),String>{
    let mut row=match layer.metadata.get(OLD_ROW){
        Some(text)if text.len()<=MAX_BYTES=>serde_json::from_str::<serde_json::Value>(text)
            .map_err(|_|"图层扩展信息损坏，未替换样式")?,
        Some(_)=>return Err("图层扩展信息过大，未替换样式".into()),
        None=>serde_json::json!({}),
    };
    let map=row.as_object_mut().ok_or("图层扩展信息格式无效，未替换样式")?;
    if let Some(style)=style{
        Program::new(style.clone())?;
        map.insert("style".into(),serde_json::to_value(style).map_err(|e|e.to_string())?);
    }else{map.remove("style");}
    if map.is_empty(){layer.metadata.remove(OLD_ROW);}
    else{
        let text=row.to_string();
        if text.len()>MAX_BYTES{return Err("图层样式与扩展信息超出容量".into())}
        layer.metadata.insert(OLD_ROW.into(),text.into());
    }
    Ok(())
}
pub fn write(layer:&mut Layer,style:&Style)->Result<(),String>{set(layer,Some(style))}

struct Memo{key:Weak<str>,program:Option<Arc<Program>>,bytes:usize}
thread_local!{
    static CACHE:RefCell<VecDeque<Memo>>=const{RefCell::new(VecDeque::new())};
}
pub fn compiled(layer:&Layer)->Option<Arc<Program>>{
    let key=layer.metadata.get(OLD_ROW)?;
    CACHE.with(|store|{
        let mut store=store.borrow_mut();
        if let Some(i)=store.iter().position(|m|std::ptr::eq(m.key.as_ptr(),Arc::as_ptr(key))){
            let item=store.remove(i).unwrap();
            let result=item.program.clone();store.push_front(item);return result
        }
        let program=read(layer).ok().flatten().filter(Style::active)
            .and_then(|s|Program::new(s).ok()).map(Arc::new);
        let bytes=if program.is_some(){key.len().saturating_mul(2).saturating_add(8192)}else{0};
        store.retain(|m|m.key.strong_count()>0);
        let mut used=store.iter().map(|m|m.bytes).sum::<usize>().saturating_add(bytes);
        while store.len()>=128||used>24<<20&&!store.is_empty(){
            used=used.saturating_sub(store.pop_back().unwrap().bytes);
        }
        store.push_front(Memo{key:Arc::downgrade(key),program:program.clone(),bytes});
        program
    })
}
pub fn active(layer:&Layer)->bool{compiled(layer).is_some()}
pub fn present(doc:&Document)->bool{doc.layers.iter().any(|l|l.visible&&l.opacity!=0&&active(l))}
pub fn padding(layer:&Layer)->u32{compiled(layer).map_or(0,|p|p.padding())}
pub fn extension(layer:&Layer)->u32{compiled(layer).map_or(0,|p|p.extension())}
pub fn global(layer:&Layer)->bool{
    compiled(layer).is_some_and(|p|p.full_surface()||p.needs_bounds())
}
pub(crate) fn render(doc:&Document,key:Coord,start:usize,out:&mut[Color]){
    let x=key[0]*EDGE+start as u32%EDGE;
    let y=key[1]*EDGE+start as u32/EDGE;
    let r=if out.len()==PIXELS{Rect::new(x,y,EDGE,EDGE)}
        else{Rect::new(x,y,out.len()as u32,1)};
    cache::draw(doc,r,out);
}
