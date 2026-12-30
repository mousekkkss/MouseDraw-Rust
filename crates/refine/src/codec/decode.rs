use super::*;
use album::Reader;

fn text(v:&Value,key:&str,default:&str)->String{v[key].as_str().unwrap_or(default).to_owned()}
fn list(raw:Value,max:usize)->Result<Vec<Value>>{
    match raw{Value::Array(v) if v.len()<=max=>Ok(v),Value::Array(_)=>Err(BIG.into()),Value::Null=>Ok(vec![]),_=>Err(BAD.into())}
}
fn params(raw:Value)->Result<Value>{
    if raw.is_null(){return Ok(json!({}));}
    object(&raw)?;Ok(raw)
}
pub(super) fn mask(mut raw:Value,canvas:[u32;2],paint:bool,images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Option<Mask>>{
    if raw.is_null(){return Ok(None);}
    let area=rect(&raw["rect"],canvas)?;
    fraction(&mut raw,area,canvas)?;
    let (data,info)=images.fetch(&raw["data"],w)?;
    if paint{info.crop(area)?;}
    let enabled=paint||raw["enabled"]!=false;
    strip(&mut raw,&["data","enabled"]);
    keep_rect(&mut raw);
    Ok(Some(Mask{data,area,enabled,extra:raw}))
}
pub(super) fn link(mut raw:Value,images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Option<Link>>{
    if raw.is_null(){return Ok(None);}
    let layer_id=text(&raw,"layerId","");
    if !valid_id(&layer_id){return Err(BAD_ID.into());}
    let size=size(&raw["size"],["width","height"])?;
    let area=rect(&raw["rect"],size)?;
    let (data,info)=images.fetch(&raw["data"],w)?;
    info.crop(area)?;
    let paint=mask(take(&mut raw,"paint"),size,true,images,w)?;
    let refresh_on_unlock=raw["refreshOnUnlock"]==true;
    strip(&mut raw,&["layerId","data","refreshOnUnlock"]);
    keep_rect(&mut raw);
    Ok(Some(Link{layer_id,size,area,data,paint,refresh_on_unlock,extra:raw}))
}
pub(super) fn candidate(mut raw:Value,n:usize,canvas:[u32;2],images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Candidate>{
    let id=text(&raw,"id",&format!("candidate-{}",n+1));
    let source=text(&raw,"source","candidate");
    let created_at=text(&raw,"createdAt","");
    let area=rect(&raw["rect"],canvas)?;
    fraction(&mut raw,area,canvas)?;
    let (data,_)=images.fetch(&raw["data"],w)?;
    let settings=params(take(&mut raw,"params"))?;
    if !raw["createdAt"].is_number(){strip(&mut raw,&["createdAt"]);}
    strip(&mut raw,&["id","data","source"]);
    keep_rect(&mut raw);
    Ok(Candidate{id,source,created_at,area,data,params:settings,extra:raw})
}
fn details(f:&mut Frame,raw:&mut Value,canvas:[u32;2],images:&mut Reader<'_>,w:&mut Work<'_>)->Result<()>{
    fraction(raw,f.area,canvas)?;
    let source=list(take(raw,"candidates"),MAX_CANDIDATES)?;
    for (i,item) in source.into_iter().enumerate(){
        f.candidates.push(candidate(item,i,canvas,images,w)?);
    }
    f.mask=mask(take(raw,"mask"),canvas,false,images,w)?;
    f.display_mask=mask(take(raw,"displayMask"),canvas,false,images,w)?;
    f.lock_area=mask(take(raw,"lockArea"),canvas,false,images,w)?;
    f.lock_image=mask(take(raw,"lockImage"),canvas,false,images,w)?;
    f.link=link(take(raw,"link"),images,w)?;
    f.selected=text(raw,"selectedResultId","");
    if !f.candidates.iter().any(|c|c.id==f.selected){
        if !f.selected.is_empty(){w.warn(SELECTED);}
        f.selected=f.candidates.last().map(|c|c.id.clone()).unwrap_or_default();
    }
    f.result=!f.candidates.is_empty()&&(raw["previewMode"]!="original"||raw["originalRemoved"]==true);
    if raw["strengthOwn"].is_boolean()||raw["noiseOwn"].is_boolean(){
        let strength=raw["strengthOwn"].as_bool().unwrap_or(f.own);
        let noise=raw["noiseOwn"].as_bool().unwrap_or(f.own);
        raw["strengthOwn"]=json!(strength);raw["noiseOwn"]=json!(noise);
        f.own=strength||noise;
    }
    strip(raw,WORKSPACE_FIELDS);
    Ok(())
}
fn color_of(raw:&Value,n:usize,board:bool)->String{
    let value=raw["color"].as_str().unwrap_or("").trim();
    if color(value){return value.to_owned();}
    if board&&value.starts_with('#')&&value.len()==4&&value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit){
        let mut out=String::from("#");
        for ch in value[1..].chars(){out.push(ch);out.push(ch);}
        return out;
    }
    if board{["#48ff69","#81b4ff","#ff7070","#f7f4bd"][n%4].into()}else{"#b7172d".into()}
}
pub(super) fn ordinary_area(raw:&Value,canvas:[u32;2])->Result<Area>{
    // A box from a prior canvas size may extend over a cropped edge. Keep
    // the intersection and reject a genuinely empty rectangle.
    let mut edges=[0.;4];
    for (n,key) in edges.iter_mut().zip(AREA_KEYS){*n=num(&raw[key]).ok_or(SIZE)?;}
    let [x,y,width,height]=edges;
    if width<=0.||height<=0.{return Err(SIZE.into());}
    let a=x.round().max(0.)as i32;
    let b=y.round().max(0.)as i32;
    let z=(x+width).round().clamp(0.,canvas[0]as f64)as i32;
    let t=(y+height).round().clamp(0.,canvas[1]as f64)as i32;
    bounds([a,b,z-a,t-b],canvas)
}
pub(crate) fn frames(mut data:Value,canvas:[u32;2],settings:Option<&Value>,images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Vec<Frame>>{
    let independent=settings.is_some();
    guards::clean(&mut data,w)?;
    let mut frames=vec![];
    let mut ids=BTreeSet::new();
    let mut links=BTreeSet::new();
    let mut count=0usize;
    for (n,mut row) in list(data,MAX_BOXES)?.into_iter().enumerate(){
        w.claim(1200)?;
        object(&row)?;
        let area=if independent{rect(&row,canvas)?}else{ordinary_area(&row,canvas)?};
        let mut f=Frame::new(area);
        f.id=text(&row,"id",&format!("box-{}",n+1));
        if !valid_id(&f.id)||!ids.insert(f.id.clone()){return Err(BAD_ID.into());}
        f.name=text(&row,"name","");
        if f.name.trim().is_empty(){f.name=format!("区域 {}",n+1);}
        f.color=color_of(&row,n,independent);
        f.fill=number(&row,"fill",if independent{0.04}else{0.05})?;
        f.border=number(&row,"border",if independent{0.7}else{0.85})?;
        f.stroke=number(&row,"stroke",2.)?;
        f.prompt=text(&row,"prompt","");
        f.negative=text(&row,"negative","");
        f.seed=match &row["seed"]{
            Value::Number(v)=>v.as_u64().ok_or(BAD)?.to_string(),
            Value::String(v)=>v.clone(),
            Value::Null=>String::new(),_=>return Err(BAD.into())
        };
        f.seed_mode=text(&row,"seedMode",if f.seed.is_empty(){"global"}else{"fixed"});
        f.locked=row["locked"]==true;
        f.ratio_lock=row["ratioLock"]==true;
        f.enabled=row["enabled"]!=false;
        f.own=row["own"]==true;
        let default=|key:&str,otherwise:f64|settings.and_then(|v|num(&v[key])).unwrap_or(otherwise);
        f.overlap=number(&row,"overlap",default("gridOverlap",if independent{96.}else{32.}))?.round()as i32;
        f.feather=number(&row,"feather",if independent{32.}else{22.})?.round()as i32;
        f.strength=number(&row,"strength",default("defaultStrength",if independent{0.6}else{0.5}))?;
        f.noise=number(&row,"noise",default("defaultNoise",0.))?;
        strip(&mut row,FRAME_FIELDS);
        if independent{
            if let Some(items)=row.get("candidates").and_then(Value::as_array){
                count+=items.len();
                if count>MAX_TOTAL{return Err(BIG.into());}
            }
            details(&mut f,&mut row,canvas,images,w)?;
            if let Some(link)=&f.link&&!links.insert(link.layer_id.clone()){return Err(BAD_ID.into());}
        }
        f.extra=row;
        validate_frame(&f,canvas,independent)?;
        frames.push(f);
    }
    Ok(frames)
}
pub(crate) fn board(mut data:Value,images:&mut Reader<'_>,w:&mut Work<'_>)->Result<Option<Board>>{
    if data.is_null(){return Ok(None);}
    object(&data)?;
    guards::clean(&mut data,w)?;
    let mut b=Board::new(size(&data,["width","height"])?);
    b.scale=number(&data,"scale",1.)?;
    b.follow_drawing=data["followDrawing"]==true;
    b.upscale_mode=text(&data,"upscaleMode","detail");
    b.autosave=data["autosave"]!=false;
    b.settings=params(take(&mut data,"settings"))?;
    if !data["sourceWidth"].is_null()||!data["sourceHeight"].is_null(){
        b.source_size=Some(size(&data,["sourceWidth","sourceHeight"])?);
    }
    if !data["source"].is_null(){
        let (source,info)=images.fetch(&data["source"],w)?;
        if b.source_size.is_some_and(|s|s!=info.size){return Err(SIZE.into());}
        b.source_size=Some(info.size);
        b.source=Some(source);
    }
    if !data["matte"].is_null(){b.matte=Some(images.fetch(&data["matte"],w)?.0);}
    if !data["boxes"].is_array(){return Err(BAD.into());}
    b.boxes=frames(take(&mut data,"boxes"),b.size,Some(&b.settings),images,w)?;
    strip(&mut data,BOARD_FIELDS);
    b.extra=data;
    validate_board(&b)?;
    Ok(Some(b))
}
