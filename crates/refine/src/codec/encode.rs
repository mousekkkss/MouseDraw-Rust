use super::*;
use album::Writer;

// Reserve room before cloning extensible public data. A caller can attach
// values which did not originate in the bounded JSON reader.
fn measure(v:&Value,w:&mut Work<'_>,depth:usize)->Result<()>{
    if depth>26{return Err(BIG.into());}
    let n=match v{
        Value::Object(map)=>{
            for (name,value) in map{
                if name.len()>256{return Err(BIG.into());}
                w.claim(name.len()+96)?;
                measure(value,w,depth+1)?;
            }
            0
        }
        Value::Array(list)=>{
            if list.len()>300_000{return Err(BIG.into());}
            w.claim(list.len()*48)?;
            for item in list{measure(item,w,depth+1)?;}
            0
        }
        Value::String(s)=>s.len(),
        _=>0,
    };
    if n>256<<10{return Err(BIG.into());}
    w.claim(n+16)
}
fn extend(v:&Value,w:&mut Work<'_>)->Result<Value>{
    object(v)?;
    measure(v,w,0)?;
    Ok(v.clone())
}
fn mask(m:&Mask,size:[u32;2],paint:bool,images:&mut Writer,w:&mut Work<'_>)->Result<Value>{
    bounds(m.area,size)?;
    let mut data=extend(&m.extra,w)?;
    fraction(&mut data,m.area,size)?;
    let (id,info)=images.add(&m.data,w)?;
    if paint{info.crop(m.area)?;strip(&mut data,&["enabled"]);}
    else{data["enabled"]=json!(m.enabled);}
    rect_into(&mut data["rect"],m.area);
    data["data"]=json!(id);
    Ok(data)
}
fn link(l:&Link,images:&mut Writer,w:&mut Work<'_>)->Result<Value>{
    if !valid_id(&l.layer_id){return Err(BAD_ID.into());}
    bounds(l.area,dimension(l.size)?)?;
    let (id,info)=images.add(&l.data,w)?;
    info.crop(l.area)?;
    let mut data=extend(&l.extra,w)?;
    strip(&mut data,&["paint"]);
    data["layerId"]=json!(l.layer_id);
    if !data["size"].is_object(){data["size"]=json!({});}
    data["size"]["width"]=json!(l.size[0]);data["size"]["height"]=json!(l.size[1]);
    rect_into(&mut data["rect"],l.area);
    data["data"]=json!(id);
    data["refreshOnUnlock"]=json!(l.refresh_on_unlock);
    if let Some(ink)=&l.paint{data["paint"]=mask(ink,l.size,true,images,w)?;}
    Ok(data)
}
fn candidate(c:&Candidate,canvas:[u32;2],images:&mut Writer,w:&mut Work<'_>)->Result<Value>{
    let mut row=extend(&c.extra,w)?;
    strip(&mut row,&["params"]);
    fraction(&mut row,c.area,canvas)?;
    rect_into(&mut row["rect"],c.area);
    row["id"]=json!(c.id);
    row["data"]=json!(images.add(&c.data,w)?.0);
    if !c.created_at.is_empty()||!row["createdAt"].is_number(){row["createdAt"]=json!(c.created_at);}
    row["source"]=json!(c.source);
    if !c.params.is_null(){row["params"]=extend(&c.params,w)?;}
    Ok(row)
}
fn details(row:&mut Value,f:&Frame,canvas:[u32;2],images:&mut Writer,w:&mut Work<'_>)->Result<()>{
    strip(row,WORKSPACE_FIELDS);
    fraction(row,f.area,canvas)?;
    for (name,item) in [("mask",&f.mask),("displayMask",&f.display_mask),("lockArea",&f.lock_area),("lockImage",&f.lock_image)]{
        if let Some(m)=item{row[name]=mask(m,canvas,false,images,w)?;}
    }
    if let Some(l)=&f.link{row["link"]=link(l,images,w)?;}
    let mut rows=Vec::with_capacity(f.candidates.len());
    for c in &f.candidates{
        w.claim(1024)?;
        rows.push(candidate(c,canvas,images,w)?);
    }
    row["candidates"]=Value::Array(rows);
    row["selectedResultId"]=json!(f.remembered().map_or("",|v|v.id.as_str()));
    row["previewMode"]=json!(if f.result{"result"}else{"original"});
    Ok(())
}
pub(crate) fn write_frames(frames:&[Frame],canvas:[u32;2],mut images:Option<&mut Writer>,w:&mut Work<'_>)->Result<Value>{
    if frames.len()>MAX_BOXES{return Err(BIG.into());}
    let mut ids=BTreeSet::new();
    let mut links=BTreeSet::new();
    let mut items=Vec::with_capacity(frames.len());
    for f in frames{
        validate_frame(f,canvas,images.is_some())?;
        if !ids.insert(f.id.as_str())||f.link.as_ref().is_some_and(|v|!links.insert(v.layer_id.as_str())){
            return Err(BAD_ID.into());
        }
        w.claim(3200+f.prompt.len()+f.negative.len())?;
        let mut row=extend(&f.extra,w)?;
        strip(&mut row,FRAME_FIELDS);
        rect_into(&mut row,f.area);
        row["id"]=json!(f.id);
        row["name"]=json!(f.name);
        row["color"]=json!(f.color);
        row["fill"]=json!(f.fill);
        row["border"]=json!(f.border);
        row["stroke"]=json!(f.stroke);
        row["prompt"]=json!(f.prompt);
        row["negative"]=json!(f.negative);
        row["seed"]=json!(f.seed);
        row["seedMode"]=json!(f.seed_mode);
        row["locked"]=json!(f.locked);
        row["ratioLock"]=json!(f.ratio_lock);
        row["enabled"]=json!(f.enabled);
        row["own"]=json!(f.own);
        row["overlap"]=json!(f.overlap);
        row["feather"]=json!(f.feather);
        row["strength"]=json!(f.strength);
        row["noise"]=json!(f.noise);
        if let Some(images)=images.as_deref_mut(){details(&mut row,f,canvas,images,w)?;}
        items.push(row);
    }
    let mut value=Value::Array(items);
    guards::clean(&mut value,w)?;
    Ok(value)
}
pub(crate) fn write_board(board:&Board,images:&mut Writer,w:&mut Work<'_>)->Result<Value>{
    validate_board(board)?;
    let mut v=extend(&board.extra,w)?;
    strip(&mut v,BOARD_FIELDS);
    v["width"]=json!(board.size[0]);v["height"]=json!(board.size[1]);
    v["scale"]=json!(board.scale);v["followDrawing"]=json!(board.follow_drawing);
    v["autosave"]=json!(board.autosave);v["upscaleMode"]=json!(board.upscale_mode);
    v["settings"]=extend(&board.settings,w)?;
    let mut declared=board.source_size;
    if let Some(raw)=&board.source{
        let (id,info)=images.add(raw,w)?;
        if declared.is_some_and(|size|size!=info.size){return Err(SIZE.into());}
        declared=Some(info.size);
        v["source"]=json!(id);
    }
    if let Some([x,y])=declared{v["sourceWidth"]=json!(x);v["sourceHeight"]=json!(y);}
    if let Some(matte)=&board.matte{v["matte"]=json!(images.add(matte,w)?.0);}
    v["boxes"]=write_frames(&board.boxes,board.size,Some(images),w)?;
    guards::clean(&mut v,w)?;
    Ok(v)
}
