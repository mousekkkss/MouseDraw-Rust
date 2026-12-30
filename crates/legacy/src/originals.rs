//! User-initiated access to embedded MDS 1 crop snapshots and board photos.
//! Slot numbers come exclusively from their typed fields in the root. No
//! route accepts a file name, a free-form key or the index of a raw asset.
use crate::*;
pub use crate::reader::object;
pub use crate::transfer::{embedded,check as check_snapshot};
mod layers;
mod hints;
mod pages;
pub use layers::{layer_sources,restore_sources,LayerSources};
pub use pages::planes_equal;
mod margins;
pub use margins::{Margins,Expanded,expand_plane};
mod colors;
pub use colors::snapshot_colors;
use mousedraw_workset::Context;
use std::{cell::RefCell,sync::{Arc,Weak}};

const DAMAGED:&str="旧版原件的附件或目录无法核对，未写出文件，现有工程保持不变";
const WRONG:&str="原件与工程中的其他附件引用冲突，请保留旧版文件";
const PHOTOS:usize=64;

#[derive(Clone,Copy,Default)]
pub struct Hint{pub crop:bool,pub board:bool}

thread_local! {
    // Never pin document memory. The weak reference also prevents a freed
    // allocation's address from being mistaken for the next document's root.
    static LAST:RefCell<Option<(Weak<str>,Hint)>>=const {RefCell::new(None)};
}

/// O(1) once per immutable metadata revision. A positive result only enables
/// the command. All decisions about the content are made on a worker.
pub fn hint(d:&Document)->Hint{
    if !d.metadata.contains_key(assets::PARTS){return Hint::default();}
    let Some(raw)=d.metadata.get(manifest::ROOT).filter(|v|v.len()<=HEAD_LIMIT)else{return Hint::default()};
    LAST.with(|cache|{
        let mut last=cache.borrow_mut();
        if let Some((key,item))=&*last&&std::ptr::eq(key.as_ptr(),Arc::as_ptr(raw)){return *item;}
        let item=Hint{crop:raw.contains("\"cropSource\""),board:raw.contains("\"referenceBoard\"")};
        *last=Some((Arc::downgrade(raw),item));
        item
    })
}

fn directory(d:&Document,budget:&mut Budget,ctx:&Context)->Result<Value>{
    ctx.checkpoint()?;
    let raw=d.metadata.get(manifest::ROOT).ok_or(DAMAGED)?;
    let root=directory::parse_json(raw.as_bytes(),budget)?;
    if !root.is_object()||root.get("layers").is_some(){return Err(DAMAGED.into());}
    ctx.checkpoint()?;
    Ok(root)
}

pub struct Directory{
    pub crop:bool,
    pub photos:Vec<String>,
}

fn photos(v:&Value)->Result<&[Value]>{
    let list=v["photos"].as_array().filter(|v|v.len()<=PHOTOS).ok_or(DAMAGED)?;
    Ok(list.as_slice())
}
fn photo_name(v:&Value)->String{
    v["name"].as_str().unwrap_or("参考图").rsplit(['\\','/',':']).next().unwrap_or("")
        .chars().filter(|c|!c.is_control()).take(140).collect()
}

/// Labels only. Showing the menu must not decode all the photos or the
/// snapshot. The worker resolves the chosen ordinal again at extraction.
pub fn list(d:&Document,cap:usize,ctx:&Context)->Result<Directory>{
    let mut budget=Budget(cap);
    budget.spend(PHOTOS*640)?;
    let root=directory(d,&mut budget,ctx)?;
    let names=match nonnull(&root,"referenceBoard"){
        Some(v)=>photos(v)?.iter().map(photo_name).collect(),
        None=>Vec::new(),
    };
    Ok(Directory{crop:nonnull(&root,"cropSource").is_some(),photos:names})
}

/// Older isolated layers may have their own attachments without a full
/// document directory. If the directory is present, enforce its ownership.
pub fn object_slot(d:&Document,index:usize,cap:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    let mut budget=Budget(cap);
    if d.metadata.contains_key(assets::PARTS){
        find(d,&parts(d,&mut budget)?,index,ASSET_LIMIT)?;
    }
    if d.metadata.contains_key(manifest::ROOT){
        let mut root=directory(d,&mut budget,ctx)?;
        root["layers"]=Value::Array(Vec::new());
        assets::check_remaining(&mut root,|v|{
            if count(v)?==index{return Err(WRONG.into());}
            Ok(())
        })?;
    }
    Ok(())
}

fn parts(d:&Document,budget:&mut Budget)->Result<Value>{
    let raw=d.metadata.get(assets::PARTS).ok_or(DAMAGED)?;
    let table=directory::parse_json(raw.as_bytes(),budget)?;
    if !table.as_array().is_some_and(|v|(1..=2048).contains(&v.len())){return Err(DAMAGED.into());}
    Ok(table)
}
fn find<'a>(d:&'a Document,table:&Value,index:usize,limit:usize)->Result<&'a Arc<[u8]>>{
    let data=d.assets.get(&assets::key(index)).filter(|v|(2..=limit).contains(&v.len())).ok_or(DAMAGED)?;
    let parts=table.get(index).and_then(Value::as_array)
        .filter(|v|(1..=MAX_REFS).contains(&v.len())).ok_or(DAMAGED)?;
    let mut available=data.len();
    for part in parts{
        let n=count(part)?;
        if !(2..=MAX_BLOCK).contains(&n){return Err(DAMAGED.into());}
        available=available.checked_sub(n).ok_or(DAMAGED)?;
    }
    if available!=0{return Err(DAMAGED.into());}
    Ok(data)
}

/// Verify only fields the legacy schema defines as asset references. Layer
/// positions, image plane numbers and arbitrary extra fields are not slots.
fn exclusive(mut root:Value,d:&Document,ids:&[usize],budget:&mut Budget,ctx:&Context)->Result<()>{
    let rows=root.as_object_mut().ok_or(DAMAGED)?;
    rows.insert("layers".into(),Value::Array(vec![]));
    assets::check_remaining(&mut root,|v|{
        if ids.contains(&count(v)?){return Err(WRONG.into());}
        Ok(())
    })?;
    let mut inspected=budget.0;
    for layer in &d.layers{
        ctx.checkpoint()?;
        let Some(raw)=layer.metadata.get(manifest::ROW)else{continue};
        inspected=inspected.checked_sub(raw.len()).ok_or(BUDGET)?;
        let mut per_row=Budget(budget.0);
        let data=directory::parse_json(raw.as_bytes(),&mut per_row)?;
        for path in ["/smart/attachment","/smart/develop/attachment","/gradient/fill/tile/attachment"]{
            if let Some(index)=data.pointer(path).filter(|v|!v.is_null())&&ids.contains(&count(index)?){
                return Err(WRONG.into());
            }
        }
    }
    ctx.checkpoint()
}

/// The original outer document owns the bytes, which are never fetched by
/// path. Validate the full child before restoring it or returning its bytes.
pub fn crop(d:&Document,cap:usize,ctx:&Context)->Result<(Document,Arc<[u8]>)>{
    let (data,size)={
        let mut budget=Budget(cap);
        let mut root=directory(d,&mut budget,ctx)?;
        let crop=root.as_object_mut().and_then(|v|v.remove("cropSource")).ok_or(DAMAGED)?;
        let size=[count(&crop["width"])?,count(&crop["height"])?];
        dims(size[0],size[1])?;
        let idx=count(&crop["data"])?;
        let table=parts(d,&mut budget)?;
        let data=find(d,&table,idx,ASSET_LIMIT)?;
        if !data.starts_with(MAGIC){return Err(DAMAGED.into());}
        exclusive(root,d,&[idx],&mut budget,ctx)?;
        (data,size)
    };
    let restored=reader::cropped(data,size,cap,ctx)?;
    Ok((restored,data.clone()))
}

/// Return the full photo, never its thumbnail. The caller additionally
/// decodes the selected image before returning a file to the save dialog.
pub fn photo(d:&Document,position:usize,cap:usize,ctx:&Context)->Result<(String,Arc<[u8]>)>{
    let mut budget=Budget(cap);
    let mut root=directory(d,&mut budget,ctx)?;
    let board=root.as_object_mut().and_then(|v|v.remove("referenceBoard")).ok_or(DAMAGED)?;
    let entries=photos(&board)?;
    let selected=entries.get(position).ok_or(DAMAGED)?;
    let table=parts(d,&mut budget)?;
    let mut remaining=256usize<<20;
    for row in entries{
        ctx.checkpoint()?;
        for slot in ["data","thumb"]{
            let idx=count(&row[slot])?;
            let bytes=d.assets.get(&assets::key(idx)).filter(|v|(2..=(64<<20)).contains(&v.len())).ok_or(DAMAGED)?;
            remaining=remaining.checked_sub(bytes.len()).ok_or(DAMAGED)?;
        }
    }
    let full=count(&selected["data"])?;
    let small=count(&selected["thumb"])?;
    exclusive(root,d,&[full,small],&mut budget,ctx)?;
    let data=find(d,&table,full,64<<20)?;
    let thumb=find(d,&table,small,64<<20)?;
    budget.need(2<<20)?;
    let preview=mousedraw_refine::image_info_with_context(thumb,ctx)?;
    if preview.size.into_iter().any(|v|v>128){return Err(DAMAGED.into());}
    if full!=small{mousedraw_refine::image_info_with_context(data,ctx)?;}
    ctx.checkpoint()?;
    Ok((photo_name(selected),data.clone()))
}
