use super::*;
use std::collections::HashMap;

fn placement(value:&mut Value,rect:Value,crop:Area,canvas:[u32;2])->Result<()>{
    let f=if rect.is_null(){relative(crop,canvas)}else{rect};
    let area=pixels(&f,canvas)?;
    value["fraction"]=f;
    value["rect"]=json!({});
    rect_into(&mut value["rect"],area);
    Ok(())
}
fn as_picture(url:Value)->Value{
    let mut v=json!({});
    v["dataUrl"]=url;
    v
}
fn candidates(
    row:&mut Value,crop:Area,canvas:[u32;2],images:&mut Import,count:&mut usize,w:&mut Work<'_>,
)->Result<()>{
    let mut raw=take(row,"resultCandidates");
    if raw.is_null(){raw=take(row,"candidates");}
    strip(row,&["candidates"]);
    let mut items=match raw{
        Value::Array(list) if list.len()<=MAX_CANDIDATES=>list,
        Value::Array(_)=>return Err(BIG.into()),
        Value::Null=>vec![],
        _=>return Err(CONTENT.into()),
    };
    for item in &mut items{
        if item.is_string(){*item=as_picture(item.take());}
        object(item)?;
    }
    let selected=take(row,"selectedResultId");
    let date=take(row,"resultAt");
    let legacy=take(row,"resultDataUrl");
    let source=take(row,"resultSource");
    let old_count=items.len();
    if present(&legacy){
        let mut v=as_picture(legacy);
        if let Some(id)=selected.as_str().filter(|s|valid_id(s)){v["id"]=json!(id);}
        v["source"]=if present(&source){source}else{json!("legacy-result")};
        items.push(v);
    }
    // Borrow the original strings to factor out the v4 duplicate without
    // retaining a second copy or using a digest as proof of equality.
    let mut seen=HashMap::<&str,usize>::new();
    let mut keep=vec![];
    let mut alias=None;
    let mut previous=None;
    for (n,item) in items.iter().enumerate(){
        w.ctx.checkpoint()?;
        let url=item["dataUrl"].as_str().filter(|s|!s.is_empty()).ok_or(EMBED)?;
        let index=if let Some(&i)=seen.get(url){
            if n!=old_count{w.warn(DUPLICATE);}
            i
        }else{
            let i=keep.len();keep.push(n);seen.insert(url,i);i
        };
        if selected.is_string()&&item["id"]==selected{alias=Some(index);}
        if n==old_count{previous=Some(index);}
    }
    drop(seen);
    *count+=keep.len();
    if keep.len()>MAX_CANDIDATES||*count>MAX_TOTAL{return Err(BIG.into());}
    let mut ids=BTreeSet::new();
    let mut valid=Vec::with_capacity(keep.len());
    for n in keep{
        w.claim(1024)?;
        let mut item=items[n].take();
        resolve_id(&mut item,"candidate",valid.len(),&mut ids,w);
        let bytes=take(&mut item,"dataUrl");
        let rect=take(&mut item,"rect");
        placement(&mut item,rect,crop,canvas)?;
        item["data"]=images.load(bytes,w)?.0;
        if !present(&item["createdAt"])&&let Some(s)=date.as_str().filter(|s|s.len()<=40){item["createdAt"]=json!(s);}
        valid.push(item);
    }
    let explicit=valid.iter().position(|v|v["id"]==selected);
    if present(&selected)&&alias.is_none()&&explicit.is_none(){w.warn("候选编号失效，已使用同一精修框中的结果图片或末张候选");}
    let choice=explicit.or(alias).or(previous).or_else(||valid.len().checked_sub(1));
    row["selectedResultId"]=choice.map_or_else(||json!(""),|i|valid[i]["id"].clone());
    if choice.is_none(){row["previewMode"]=json!("original");strip(row,&["originalRemoved"]);}
    row["candidates"]=Value::Array(valid);
    Ok(())
}

pub(super) fn restore(
    row:&mut Value,crop:Area,canvas:[u32;2],images:&mut Import,count:&mut usize,w:&mut Work<'_>,
)->Result<()>{
    candidates(row,crop,canvas,images,count,w)?;
    let url=take(row,"maskDataUrl");
    let rect=take(row,"maskRect");
    let enabled=take(row,"maskEnabled");
    if present(&url){
        let mut item=json!({"enabled":enabled!=false});
        if rect.is_null(){item["stretch"]=json!(true);}
        placement(&mut item,rect,crop,canvas)?;
        item["data"]=images.load(url,w)?.0;
        row["mask"]=item;
    }else if enabled==true{w.warn("精修蒙版已启用但缺少图片，已忽略");}
    let mut display=take(row,"displayMask");
    if !display.is_null(){
        object(&display)?;
        let data=take(&mut display,"dataUrl");
        let rect=take(&mut display,"rect");
        placement(&mut display,rect,crop,canvas)?;
        display["data"]=images.load(data,w)?.0;
        row["displayMask"]=display;
    }
    let mut protection=take(row,"protection");
    if !protection.is_null(){
        object(&protection)?;
        let enabled=take(&mut protection,"enabled")!=false;
        let rect=take(&mut protection,"rect");
        let mut area=json!({"enabled":enabled});
        placement(&mut area,rect,crop,canvas)?;
        let mut picture=json!({"enabled":enabled,"rect":area["rect"]});
        // Avoid cloning a potentially large extension on the second side
        // of the pair. Both use exactly the same physical rectangle.
        let mut fraction=json!({});
        for key in ["x","y","width","height"]{fraction[key]=json!(num(&area["fraction"][key]).ok_or(SIZE)?);}
        picture["fraction"]=fraction;
        area["data"]=images.load(take(&mut protection,"mask"),w)?.0;
        picture["data"]=images.load(take(&mut protection,"image"),w)?.0;
        row["lockArea"]=area;row["lockImage"]=picture;
        if protection.as_object().is_some_and(|m|!m.is_empty()){row["fitProtection"]=protection;}
    }
    Ok(())
}
