//! Quarantine failed legacy attachments in a recovery copy. The directory
//! and the ownership of every slot have already been checked. Keep surviving
//! indices fixed: links in other layers must not silently switch originals.
use crate::{assets::{self,Kind},directory::Directory,manifest,*};
use mousedraw_workset::Context;
use std::{io::Cursor,sync::Arc};

fn absent(value:&Value,bad:&[bool])->bool{
    value.as_u64().and_then(|i|usize::try_from(i).ok()).and_then(|i|bad.get(i)).copied()==Some(true)
}

fn detach(root:&mut Value,bad:&[bool],notes:&mut Vec<String>,ctx:&Context)->Result<()>{
    let mut smart=false;
    let mut pattern=false;
    for row in root["layers"].as_array_mut().ok_or(INVALID)?{
        ctx.checkpoint()?;
        if absent(&row["smart"]["attachment"],bad)||absent(&row["smart"]["develop"]["attachment"],bad){
            // The original file is gone. Retain only the independent,
            // checked source plane and its placement. Never advertise the
            // cached raster as an original, or follow a former linked path.
            let item=row["smart"].as_object_mut().ok_or(INVALID)?;
            for key in ["attachment","develop","linked","format","sourceMap","variant","id"]{
                item.remove(key);
            }
            smart=true;
        }
        if absent(&row["gradient"]["fill"]["tile"]["attachment"],bad){
            row.as_object_mut().ok_or(INVALID)?.remove("gradient");
            pattern=true;
        }
    }
    if smart{notes.push("部分智能对象的原件已损坏，仅保留缓存像素与位置，未连接外部文件。".into());}
    if pattern{notes.push("部分图案附件已损坏，相应填充层按已存像素恢复。".into());}
    if absent(&root["cropSource"]["data"],bad){
        root.as_object_mut().ok_or(INVALID)?.remove("cropSource");
        notes.push("裁剪前的内嵌原稿已损坏，保留当前画布。".into());
    }
    if let Some(map)=root.get_mut("margins").and_then(Value::as_object_mut){
        let mut missing=0;
        map.retain(|_,list|{
            let Some(items)=list.as_array_mut() else{return true;};
            let before=items.len();
            items.retain(|piece|!absent(&piece["attachment"],bad));
            missing+=before-items.len();
            !items.is_empty()
        });
        if map.is_empty(){root.as_object_mut().ok_or(INVALID)?.remove("margins");}
        if missing!=0{notes.push(format!("有 {missing} 个画布外区域损坏，已保留其余画布外像素。"));}
    }
    if let Some(settings)=root.pointer_mut("/extra/colorManagement").and_then(Value::as_object_mut){
        let lost=|v:&Value|v["id"]=="icc"&&absent(&v["attachment"],bad);
        let assigned=settings.get("assigned").is_some_and(lost);
        let target=settings.get("proof").is_some_and(|v|lost(&v["target"]));
        if assigned{settings.remove("assigned");}
        if target{settings.remove("proof");}
        if assigned||target{
            if let Some(meta)=root.get_mut(manifest::STATE).and_then(Value::as_object_mut){
                meta.remove("colorSettings");
            }
            notes.push("ICC 附件损坏，已移除受影响的配置并保留原始颜色数值。请核对色彩和校样设置。".into());
        }
    }
    Ok(())
}

// Only the UI thumbnail is substituted. The replacement is a neutral
// crossed square, not a reconstruction of the lost thumbnail or original.
fn missing_thumbnail(budget:&mut Budget)->Result<Arc<[u8]>>{
    use image::{DynamicImage,ImageFormat,Rgba,RgbaImage};
    budget.need(512<<10)?;
    let tile=RgbaImage::from_fn(16,16,|x,y|{
        if x==y||x+y==15{Rgba([218,218,218,255])}else{Rgba([69,69,69,255])}
    });
    let mut out=Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(tile).write_to(&mut out,ImageFormat::Png).map_err(|_|INVALID)?;
    budget.spend(out.get_ref().len())?;
    Ok(out.into_inner().into())
}

fn photos(
    root:&mut Value,bad:&[bool],values:&mut [Arc<[u8]>],notes:&mut Vec<String>,budget:&mut Budget,
)->Result<()>{
    let Some(board)=root.get_mut("referenceBoard").filter(|v|!v.is_null())else{return Ok(())};
    let chosen=count(&board["index"]).unwrap_or(0);
    let list=board["photos"].as_array_mut().ok_or(INVALID)?;
    let mut missing=0;
    let mut thumbs=0;
    let mut index=chosen;
    let mut i=0;
    list.retain(|photo|{
        let lost=absent(&photo["data"],bad);
        if lost{
            if i<chosen{index-=1;}
            missing+=1;
        }
        i+=1;
        !lost
    });
    let mut replacement=None;
    let mut available=256usize<<20;
    for photo in list.iter(){
        if absent(&photo["thumb"],bad){
            let slot=count(&photo["thumb"])?;
            if replacement.is_none(){replacement=Some(missing_thumbnail(budget)?);}
            values[slot]=replacement.clone().ok_or(INVALID)?;
            thumbs+=1;
        }
        for role in ["data","thumb"]{
            let bytes=values.get(count(&photo[role])?).ok_or(INVALID)?.len();
            available=available.checked_sub(bytes).ok_or(RANGE)?;
        }
    }
    if thumbs!=0{
        notes.push(format!("{thumbs} 张参考图的缩略图损坏，已用叉号标记，原图字节保留。"));
    }
    if missing!=0{
        let len=list.len();
        board["index"]=index.min(len.saturating_sub(1)).into();
        if len==0{board["live"]=true.into();}
        notes.push(format!("{missing} 张参考图的原图无法校验，已从修复副本的参考板中移除。"));
    }
    Ok(())
}

pub(super) fn attachments(
    dir:&mut Directory,kinds:&[Kind],values:&mut Vec<Arc<[u8]>>,
    notes:&mut Vec<String>,budget:&mut Budget,ctx:&Context,
)->Result<()>{
    ctx.checkpoint()?;
    if values.len()!=dir.assets.len()||values.len()!=kinds.len(){return Err(INVALID.into());}
    budget.spend(values.len()*32+4096)?;
    let bad:Vec<_>=values.iter().map(|data|data.is_empty()).collect();
    detach(&mut dir.root,&bad,notes,ctx)?;
    photos(&mut dir.root,&bad,values,notes,budget)?;
    let mut live=vec![false;values.len()];
    assets::check_remaining(&mut dir.root,|value|{
        let i=count(value)?;
        let used=live.get_mut(i).ok_or(INVALID)?;
        // Refine owns candidate fallback, link masks and source validation.
        // Its checked copy repair will remove damaged references together.
        if values[i].is_empty()&&kinds[i]!=Kind::Refine{return Err(INVALID.into());}
        *used=true;
        Ok(())
    })?;
    let mut size=0usize;
    for (i,entry) in dir.assets.iter_mut().enumerate(){
        if !live[i]{values[i]=Arc::from([]);}
        if bad[i]||!live[i]{
            entry.parts.clear();
            entry.size=values[i].len();
        }
        size=size.checked_add(values[i].len()).ok_or(RANGE)?;
        if size>ASSET_LIMIT{return Err(RANGE.into());}
    }
    // Preserve interior holes and never renumber surviving slots.
    while values.last().is_some_and(|v|v.is_empty())&&!live[values.len()-1]{
        values.pop();
    }
    dir.assets.truncate(values.len());
    ctx.checkpoint()
}
