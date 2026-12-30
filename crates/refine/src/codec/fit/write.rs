use super::*;
use media::slot;
use std::time::{SystemTime,UNIX_EPOCH};

fn now()->String{
    let seconds=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let mut days=seconds/86400;
    let mut year=1970;
    let leap=|n:u32|n%4==0&&(n%100!=0||n%400==0);
    loop{
        let length=if leap(year){366}else{365};
        if days<length{break;}
        days-=length;year+=1;
        if year>9999{return String::new();}
    }
    let months=[31,if leap(year){29}else{28},31,30,31,30,31,31,30,31,30,31];
    let mut month=1;
    for len in months{if days<len{break;}days-=len;month+=1;}
    format!("{year:04}-{month:02}-{:02}T{:02}:{:02}:{:02}Z",days+1,seconds/3600%24,seconds/60%60,seconds%60)
}
fn target(native:[u32;2],canvas:[u32;2],scale:f64,embedded:bool)->Result<([u32;2],f64)>{
    if scaled(native,scale)==canvas{return Ok((native,scale));}
    let (a,b)=scale_range(native,canvas);
    let mid=(a+b)*0.5;
    if a<b&&mid<=16384.&&scaled(native,mid)==canvas{return Ok((native,mid));}
    if embedded{return Err("工程底图与画布比例不同，请先按当前尺寸重建底图或保存为 MDS".into());}
    Ok((canvas,1.))
}
fn obj(value:Value)->Value{if value.is_object(){value}else{json!({})}}
fn bounds_of([x,y,w,h]:Area)->Value{json!({"x":x,"y":y,"width":w,"height":h})}
fn fraction_of(row:&mut Value,canvas:[u32;2])->Result<Value>{
    let known=take(row,"fraction");
    let area=rect(&take(row,"rect"),canvas)?;
    if known.is_object()&&pixels(&known,canvas)?==area{return Ok(known);}
    Ok(relative(area,canvas))
}
fn selected(row:&mut Value,canvas:[u32;2],time:&str)->Result<()>{
    let Value::Array(mut entries)=take(row,"candidates")else{return Err(CONTENT.into());};
    let mut active=None;
    for (i,v) in entries.iter_mut().enumerate(){
        let location=fraction_of(v,canvas)?;
        let marker=slot(&take(v,"data"))?;
        v["rect"]=location;v["dataUrl"]=marker;
        normal(v,"label",json!(format!("v{}",i+1)));
        if !present(&v["createdAt"]){v["createdAt"]=json!(time);}
        if v["id"]==row["selectedResultId"]{active=Some(i);}
    }
    if let Some(i)=active{
        let c=&entries[i];
        row["resultDataUrl"]=c["dataUrl"].clone();
        row["resultAt"]=c["createdAt"].clone();
        row["resultSource"]=c["source"].clone();
        row["status"]=json!("completed");
    }else{
        row["resultDataUrl"]=json!("");
        row["resultAt"]=json!("");row["resultSource"]=json!("");
        row["previewMode"]=json!("original");row["status"]=json!("pending");
        strip(row,&["originalRemoved"]);
    }
    row["error"]=json!("");
    row["resultCandidates"]=Value::Array(entries);
    Ok(())
}
fn masks(row:&mut Value,canvas:[u32;2])->Result<()>{
    let mut mask=take(row,"mask");
    if !mask.is_null(){
        row["maskEnabled"]=json!(mask["enabled"]!=false);
        row["maskDataUrl"]=slot(&mask["data"])?;
        row["maskRect"]=if mask["stretch"]==true{Value::Null}else{fraction_of(&mut mask,canvas)?};
    }else{
        row["maskEnabled"]=json!(false);
        row["maskDataUrl"]=json!("");
        row["maskRect"]=Value::Null;
    }
    let mut display=take(row,"displayMask");
    if !display.is_null(){
        let location=fraction_of(&mut display,canvas)?;
        let marker=slot(&take(&mut display,"data"))?;
        display["rect"]=location;display["dataUrl"]=marker;
    }
    row["displayMask"]=display;
    let mut a=take(row,"lockArea");
    let image=take(row,"lockImage");
    let mut protect=obj(take(row,"fitProtection"));
    if !a.is_null(){
        if rect(&a["rect"],canvas)?!=rect(&image["rect"],canvas)?||a["enabled"]!=image["enabled"]{
            return Err("保护区域和保护图尺寸或开关不同，请使用 MDS 保存".into());
        }
        protect["mask"]=slot(&a["data"])?;
        protect["image"]=slot(&image["data"])?;
        protect["rect"]=fraction_of(&mut a,canvas)?;
        protect["enabled"]=json!(a["enabled"]!=false);
        row["protection"]=protect;
    }else{strip(row,&["protection"]);}
    Ok(())
}

fn export_row(row:&mut Value,n:usize,canvas:[u32;2],time:&str,w:&mut Work<'_>)->Result<()>{
    w.claim(5600)?;
    let area=rect(row,canvas)?;
    let crop=expanded(area,whole(&row["overlap"])?,canvas)?;
    let [sw,sh]=submit_size([crop[2]as u32,crop[3]as u32]);
    row["visibleBounds"]=bounds_of(area);row["cropBounds"]=bounds_of(crop);
    row["submitSize"]=json!({"width":sw,"height":sh});
    row["order"]=json!(n+1);
    normal(row,"label",json!(format!("seq{}",n+1)));
    strip(row,&["w","h","link"]);
    let mut f=take(row,"fraction");
    if !f.is_object(){f=relative(area,canvas);}
    for key in ["x","y","width","height"]{
        row[key]=json!(num(&f[key]).ok_or(SIZE)?);
    }
    for (src,dst) in [("fill","fillOpacity"),("border","borderOpacity"),("prompt","promptAddon"),
        ("negative","negativeAddon"),("seed","seedValue")]{
        let field=take(row,src);
        row[dst]=field;
    }
    let mut custom=obj(take(row,"mouseDraw"));
    for name in ["stroke","ratioLock","resultOpacity"]{custom[name]=take(row,name);}
    normal(&mut custom,"resultOpacity",json!(1));
    row["mouseDraw"]=custom;
    let fixed=row["seedMode"]=="fixed";
    let increment=take(row,"incrementSeed")==true;
    row["seedMode"]=json!(if row["seedMode"]=="random"{"random"}else if fixed&&increment{"increment"}else if fixed{"fixed"}else{"keep"});
    let own=take(row,"own")==true;
    for (key,override_key) in [("strength","strengthOwn"),("noise","noiseOwn")]{
        if !take(row,override_key).as_bool().unwrap_or(own){row[key]=json!("");}
    }
    normal(row,"featherSet",json!(true));
    if let Some(tags)=row["detectedTags"].as_str(){
        w.claim(tags.len()+tags.matches(',').count()*64)?;
        let names=tags.split(',').map(str::trim).filter(|v|!v.is_empty()).map(|v|json!(v)).collect();
        row["detectedTags"]=Value::Array(names);
    }
    selected(row,canvas,time)?;
    masks(row,canvas)
}

pub fn write(board:&Board,base:Option<&Bytes>,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let mut w=Work::new(budget,ctx)?;
    let mut doc=Document::new(1,1,mousedraw_canvas::Depth::Eight)?;
    let mut images=album::Writer::new(&doc,Some(board),&album::Index::default(),&mut w)?;
    let mut root=write_board(board,&mut images,&mut w)?;
    let mut source=take(&mut root,"source");
    let native=if source.is_null()&&let Some(data)=base{
        let (id,info)=images.add(data,&mut w)?;
        if info.size!=board.size{return Err(DIMENSIONS.into());}
        source=json!(id);
        (info.size,1.)
    }else{
        let native=if !root["sourceWidth"].is_null(){
            size(&root,["sourceWidth","sourceHeight"])?
        }else{dimension(scaled(board.size,1./board.scale)).unwrap_or(board.size)};
        target(native,board.size,board.scale,!source.is_null())?
    };
    images.finish(&mut doc,&mut w)?;
    let ([width,height],scale)=native;
    let mut src=obj(take(&mut root,"fitSource"));
    src["width"]=json!(width);src["height"]=json!(height);src["scale"]=json!(scale);
    src["targetWidth"]=json!(board.size[0]);src["targetHeight"]=json!(board.size[1]);
    src["src"]=if source.is_null(){json!("")}else{slot(&source)?};
    root["source"]=src;
    strip(&mut root,&["width","height","sourceWidth","sourceHeight","scale","followDrawing"]);
    let mut matte=obj(take(&mut root,"fitMatte"));
    if !root["matte"].is_null(){
        let bytes=board.matte.as_ref().ok_or(MISSING)?;
        let info=image_info_with_context(bytes,ctx)?;
        proportions(native.0,info.size)?;
        matte["width"]=json!(info.size[0]);matte["height"]=json!(info.size[1]);
        matte["dataUrl"]=slot(&root["matte"])?;
        root["matte"]=matte;
    }else{root["matte"]=Value::Null;}
    root["version"]=json!(4);
    root["format"]=json!(FORMAT);
    let time=now();
    if !present(&root["createdAt"]){root["createdAt"]=json!(time);}
    root["updatedAt"]=json!(time);
    for (n,row) in root["boxes"].as_array_mut().ok_or(CONTENT)?.iter_mut().enumerate(){
        export_row(row,n,board.size,&time,&mut w)?;
    }
    media::encode(&doc,&root,&mut w)
}
