use super::*;
use media::Import;

mod frame;
mod pictures;

const NO_BASE:&str="工程没有内嵌底图，请使用尺寸一致的画布作为底图";

fn source(
    root:&mut Value,version:i32,base:Option<[u32;2]>,images:&mut Import,w:&mut Work<'_>,
)->Result<[u32;2]>{
    let raw=take(root,"source");
    let mut src=if raw.is_string()||raw.is_null()&&version<3&&present(&root["width"])&&present(&root["height"]){
        let mut s=json!({});
        s["src"]=raw;
        for key in ["width","height","scale"]{s[key]=take(root,key);}
        s
    }else{object(&raw)?;raw};
    let mut data=take(&mut src,"src");
    if !present(&data){data=take(&mut src,"dataUrl");}
    strip(&mut src,&["dataUrl"]);
    if !present(&data){
        if ["url","uri","href","path","filePath"].iter().any(|k|present(&src[*k])){return Err(EMBED.into());}
        if src["scale"].is_null()&&root["settings"].is_null()&&root["upscaleMode"].is_null()&&
            root["boxes"].as_array().is_some_and(Vec::is_empty){return Err(CONTENT.into());}
        w.warn(NO_BASE);
    }
    let scale=number(&src,"scale",1.)?;
    if !within(scale,f64::MIN_POSITIVE,16384.){return Err(DIMENSIONS.into());}
    let mut source_size=if !src["width"].is_null()||!src["height"].is_null(){
        Some(size(&src,["width","height"])?)
    }else{None};
    if present(&data){
        let (id,info)=images.load(data,w)?;
        if source_size.is_some_and(|s|s!=info.size){return Err(DIMENSIONS.into());}
        source_size=Some(info.size);
        root["source"]=id;
    }
    let target=if !src["targetWidth"].is_null()||!src["targetHeight"].is_null(){
        Some(size(&src,["targetWidth","targetHeight"])?)
    }else{None};
    let native=if let Some(size)=source_size{size}else{
        dimension(scaled(target.or(base).ok_or(DIMENSIONS)?,1./scale))?
    };
    let canvas=dimension(scaled(native,scale))?;
    if target.is_some_and(|t|canvas!=t){return Err(DIMENSIONS.into());}
    root["width"]=json!(canvas[0]);root["height"]=json!(canvas[1]);
    root["sourceWidth"]=json!(native[0]);root["sourceHeight"]=json!(native[1]);
    root["scale"]=json!(scale);
    strip(&mut src,&["targetWidth","targetHeight","width","height","scale"]);
    if src.as_object().is_some_and(|m|!m.is_empty()){root["fitSource"]=src;}
    let mut matte=take(root,"matte");
    if !matte.is_null(){
        let bytes=if matte.is_string(){matte.take()}else{object(&matte)?;take(&mut matte,"dataUrl")};
        let (id,info)=images.load(bytes,w)?;
        if (!matte["width"].is_null()||!matte["height"].is_null())&&
            size(&matte,["width","height"])?!=info.size{return Err(DIMENSIONS.into());}
        proportions(native,info.size)?;
        strip(&mut matte,&["width","height"]);
        if matte.as_object().is_some_and(|m|!m.is_empty()){root["fitMatte"]=matte;}
        root["matte"]=id;
    }
    Ok(canvas)
}

fn resolve_id(row:&mut Value,role:&str,n:usize,used:&mut BTreeSet<String>,w:&mut Work<'_>)->String{
    if let Some(raw)=row["id"].as_str().filter(|s|valid_id(s))&&used.insert(raw.to_owned()){
        return raw.to_owned();
    }
    if !row["id"].is_null(){w.warn("已为重复或无效的区域、候选编号重新分配编号");}
    let mut k=n+1;
    loop{
        let id=format!("{role}-{k}");
        if used.insert(id.clone()){row["id"]=json!(id);return id;}
        k+=1;
    }
}

pub fn read(raw:&[u8],base:Option<[u32;2]>,budget:usize,ctx:&Context)->Result<(Board,Vec<String>)>{
    let mut w=Work::new(budget,ctx)?;
    if raw.len()>MAX_JSON{return Err(OVERSIZE.into());}
    let mut root=w.exchange(raw,MAX_JSON)?;
    if !root["format"].is_null()&&root["format"]!=FORMAT{return Err(CONTENT.into());}
    let version=if root["version"].is_null(){1}else{whole(&root["version"])?};
    if !(1..=4).contains(&version)||!root["boxes"].is_array(){return Err(CONTENT.into());}
    if root["boxes"].as_array().is_some_and(|v|v.len()>MAX_BOXES){return Err(BIG.into());}
    let mut images=Import::new()?;
    // File-local JSON has no authority to resolve a drawing layer, start
    // following a newly opened canvas, or refer to an existing slot.
    strip(&mut root,&["format","version","followDrawing","fitSource","fitMatte","sourceWidth","sourceHeight"]);
    let canvas=source(&mut root,version,base,&mut images,&mut w)?;
    let Value::Array(mut rows)=take(&mut root,"boxes")else{return Err(CONTENT.into());};
    let mut settings=take(&mut root,"settings");
    if settings.is_null(){settings=json!({});}
    object(&settings)?;
    if version<4{
        let (mut seams,mut main):(Vec<_>,Vec<_>)=rows.into_iter().partition(|row|row["seamFix"]==true);
        main.reverse();main.append(&mut seams);rows=main;
        w.warn("已转换旧版框的层叠顺序，接缝框保持原顺序");
    }
    if version<3{w.warn("与全局值相同的旧版强度或噪声将跟随全局");}
    if !matches!(root["upscaleMode"].as_str(),Some("detail"|"ai"|"canvas")){
        root["upscaleMode"]=json!("detail");
    }
    let mut ids=BTreeSet::new();
    let mut count=0usize;
    for (n,row) in rows.iter_mut().enumerate(){
        w.claim(3600)?;
        object(row)?;
        resolve_id(row,"box",n,&mut ids,&mut w);
        let crop=frame::prepare(row,n,canvas,version,&settings,&mut w)?;
        pictures::restore(row,crop,canvas,&mut images,&mut count,&mut w)?;
    }
    root["settings"]=settings;
    root["boxes"]=Value::Array(rows);
    let mut reader=album::Reader::new(&images.doc);
    let b=board(root,&mut reader,&mut w)?.ok_or(CONTENT)?;
    ctx.checkpoint()?;
    Ok((b,w.warnings))
}
