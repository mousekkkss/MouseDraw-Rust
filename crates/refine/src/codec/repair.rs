//! Fault containment for recovery copies. Keep the strict reader as the
//! normal path, then isolate only the individual fields that do not decode.
use super::*;
use album::Reader;

const BOXES:&str="已跳过损坏的精修区域或重置其中无效的参数";
const OPTIONS:&str="已重置无效的工作台参数，保留可用的底图和区域";
const CANDIDATES:&str="已跳过受损的精修候选或重置其无效参数";
const PICTURES:&str="已移除损坏、缺失或与其他工具冲突的精修图片引用";
const LINKS:&str="已跳过无效的精修链接或手绘覆盖";
const PROTECT:&str="已移除不完整的精修保护图对";

fn keep<T>(value:Result<T>,note:&str,w:&mut Work<'_>)->Result<Option<T>>{
    match value{
        Ok(item)=>Ok(Some(item)),
        Err(error) if error==BUDGET||error==BIG=>Err(error),
        Err(_)=>{w.ctx.checkpoint()?;w.warn(note);Ok(None)}
    }
}
fn list(value:Value,limit:usize,note:&str,w:&mut Work<'_>)->Result<Vec<Value>>{
    match value{
        Value::Null=>Ok(vec![]),
        Value::Array(rows) if rows.len()<=limit=>Ok(rows),
        Value::Array(_)=>Err(BIG.into()),
        _=>{w.warn(note);Ok(vec![])}
    }
}
fn unique(v:&mut Value,ids:&mut BTreeSet<String>,kind:&str,index:usize,w:&mut Work<'_>){
    if let Some(id)=v["id"].as_str().filter(|s|valid_id(s))&&ids.insert(id.to_owned()){return;}
    let mut n=index+1;
    let mut value=format!("restored-{kind}-{n}");
    while !ids.insert(value.clone()){n+=1;value=format!("restored-{kind}-{n}");}
    v["id"]=json!(value);
    w.warn(if kind=="box"{BOXES}else{CANDIDATES});
}
fn placement(row:&mut Value,canvas:[u32;2],nested:bool,w:&mut Work<'_>){
    let Ok(area)=rect(if nested{&row["rect"]}else{&*row},canvas)else{return;};
    if fraction(row,area,canvas).is_err(){strip(row,&["fraction"]);w.warn(BOXES);}
}

fn restore_content(
    f:&mut Frame,mut content:Value,canvas:[u32;2],images:&mut Reader<'_>,
    links:&mut BTreeSet<String>,w:&mut Work<'_>,
)->Result<()>{
    let selected=take(&mut content,"selectedResultId");
    let showing=content["previewMode"]!="original";
    let mut ids=BTreeSet::new();
    let items=list(take(&mut content,"candidates"),MAX_CANDIDATES,CANDIDATES,w)?;
    for (n,mut item) in items.into_iter().enumerate(){
        w.claim(512)?;
        if !item.is_object(){w.warn(CANDIDATES);continue;}
        guards::clean(&mut item,w)?;
        unique(&mut item,&mut ids,"candidate",n,w);
        placement(&mut item,canvas,true,w);
        if parameters(&item["params"]).is_err(){strip(&mut item,&["params"]);w.warn(CANDIDATES);}
        for (key,max) in [("source",96),("createdAt",40)]{
            if item[key].as_str().is_some_and(|s|!length(s,max)){
                strip(&mut item,&[key]);w.warn(CANDIDATES);
            }
        }
        if let Some(c)=keep(decode::candidate(item,n,canvas,images,w),CANDIDATES,w)?{f.candidates.push(c);}
    }
    if let Some(last)=f.candidates.last(){
        f.selected=if let Some(id)=selected.as_str().filter(|s|f.candidates.iter().any(|c|c.id==*s)){
            id.to_owned()
        }else{
            if !selected.is_null()&&selected!=""{w.warn(SELECTED);}
            last.id.clone()
        };
        f.result=showing||f.extra["originalRemoved"]==true;
    }else if f.extra["originalRemoved"]==true{
        f.extra["originalRemoved"]=json!(false);w.warn(CANDIDATES);
    }
    for (key,target) in [("mask",&mut f.mask),("displayMask",&mut f.display_mask),
        ("lockArea",&mut f.lock_area),("lockImage",&mut f.lock_image)]{
        let mut value=take(&mut content,key);
        guards::clean(&mut value,w)?;
        placement(&mut value,canvas,true,w);
        *target=keep(decode::mask(value,canvas,false,images,w),PICTURES,w)?.flatten();
    }
    if f.lock_area.is_some()!=f.lock_image.is_some(){
        f.lock_area=None;f.lock_image=None;w.warn(PROTECT);
    }
    let mut raw=take(&mut content,"link");
    guards::clean(&mut raw,w)?;
    let paint=take(&mut raw,"paint");
    if let Some(mut link)=keep(decode::link(raw,images,w),LINKS,w)?.flatten(){
        if links.insert(link.layer_id.clone()){
            link.paint=keep(decode::mask(paint,link.size,true,images,w),LINKS,w)?.flatten();
            f.link=Some(link);
        }else{w.warn(LINKS);}
    }
    Ok(())
}

pub(crate) fn rows(
    raw:Value,canvas:[u32;2],settings:Option<&Value>,images:&mut Reader<'_>,w:&mut Work<'_>,
)->Result<Vec<Frame>>{
    let mut ids=BTreeSet::new();
    let mut links=BTreeSet::new();
    let mut count=0;
    let mut result=vec![];
    for (n,mut row) in list(raw,MAX_BOXES,BOXES,w)?.into_iter().enumerate(){
        w.ctx.checkpoint()?;
        if !row.is_object(){w.warn(BOXES);continue;}
        let area=if settings.is_some(){rect(&row,canvas)}else{decode::ordinary_area(&row,canvas)};
        let Some(area)=keep(area,BOXES,w)?else{continue;};
        let mut content=json!({});
        if settings.is_some(){
            for &key in WORKSPACE_FIELDS{content[key]=take(&mut row,key);}
            count+=content["candidates"].as_array().map_or(0,Vec::len);
            if count>MAX_TOTAL{return Err(BIG.into());}
            placement(&mut row,canvas,false,w);
        }
        guards::clean(&mut row,w)?;
        unique(&mut row,&mut ids,"box",n,w);
        let id=row["id"].as_str().ok_or(BAD)?.to_owned();
        let decoded=frames(Value::Array(vec![row]),canvas,settings,images,w);
        let mut f=if let Some(mut good)=keep(decoded,BOXES,w)?{good.pop().ok_or(BAD)?}else{
            let mut minimal=Frame::new(area);
            minimal.id=id;
            minimal.name=format!("区域 {}",n+1);
            minimal
        };
        if settings.is_some(){restore_content(&mut f,content,canvas,images,&mut links,w)?;}
        validate_frame(&f,canvas,settings.is_some())?;
        result.push(f);
    }
    Ok(result)
}

pub(crate) fn workspace(mut raw:Value,images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Option<Board>>{
    if raw.is_null(){return Ok(None);}
    let Some(canvas)=keep(size(&raw,["width","height"]),BOXES,w)?else{return Ok(None);};
    let boxes=take(&mut raw,"boxes");
    let source=take(&mut raw,"source");
    let matte=take(&mut raw,"matte");
    guards::clean(&mut raw,w)?;
    let mut b=Board::new(canvas);
    b.follow_drawing=raw["followDrawing"]==true;
    b.autosave=raw["autosave"]!=false;
    if let Some(mode)=raw["upscaleMode"].as_str().filter(|s|matches!(*s,"canvas"|"detail"|"ai")){
        b.upscale_mode=mode.to_owned();
    }else if !raw["upscaleMode"].is_null(){w.warn(OPTIONS);}
    if let Some(scale)=num(&raw["scale"]).filter(|n|within(*n,f64::MIN_POSITIVE,16384.)){b.scale=scale;}
    else if !raw["scale"].is_null(){w.warn(OPTIONS);}
    if !raw["sourceWidth"].is_null()||!raw["sourceHeight"].is_null(){
        b.source_size=keep(size(&raw,["sourceWidth","sourceHeight"]),OPTIONS,w)?;
    }
    if !source.is_null()&&let Some((data,info))=keep(images.fetch(&source,w),PICTURES,w)?{
        if b.source_size.is_some_and(|s|s!=info.size){w.warn(OPTIONS);}
        b.source_size=Some(info.size);b.source=Some(data);
    }
    if !matte.is_null(){b.matte=keep(images.fetch(&matte,w),PICTURES,w)?.map(|pair|pair.0);}
    let settings=take(&mut raw,"settings");
    if let Value::Object(map)=settings{
        for (key,v) in map{
            b.settings[&key]=v;
            if validate_board(&b).is_err(){strip(&mut b.settings,&[&key]);w.warn(OPTIONS);}
        }
    }else if !settings.is_null(){w.warn(OPTIONS);}
    strip(&mut raw,BOARD_FIELDS);
    b.extra=raw;
    b.boxes=rows(boxes,b.size,Some(&b.settings),images,w)?;
    validate_board(&b)?;
    Ok(Some(b))
}
