use super::*;

fn from_bounds(raw:&Value,canvas:[u32;2])->Result<Area>{
    let length=|key:&str,old:&str|if raw[key].is_null(){whole(&raw[old])}else{whole(&raw[key])};
    bounds([whole(&raw["x"])?,whole(&raw["y"])?,length("width","w")?,length("height","h")?],canvas)
}
fn geometry(row:&mut Value,canvas:[u32;2],w:&mut Work<'_>)->Result<Area>{
    let keys=["x","y","width","height"];
    let fraction=if keys.iter().all(|k|row[*k].is_null()){
        let area=from_bounds(&row["visibleBounds"],canvas)?;
        w.warn("已根据像素范围补回精修框的相对位置");
        relative(area,canvas)
    }else{
        let mut f=json!({});
        for key in keys{f[key]=json!(num(&row[key]).ok_or(SIZE)?);}
        f
    };
    let area=pixels(&fraction,canvas)?;
    row["fraction"]=fraction;
    strip(row,&["width","height"]);
    rect_into(row,area);
    Ok(area)
}
fn alias(row:&mut Value,from:&str,to:&str){
    let value=take(row,from);
    if !value.is_null(){row[to]=value;}
}
fn settings(row:&mut Value,n:usize,version:i32,global:&Value)->Result<()>{
    alias(row,"fillOpacity","fill");alias(row,"borderOpacity","border");
    alias(row,"promptAddon","prompt");alias(row,"negativeAddon","negative");
    alias(row,"seedValue","seed");
    let mut custom=take(row,"mouseDraw");
    for key in ["stroke","ratioLock","resultOpacity"]{
        let value=take(&mut custom,key);
        if !value.is_null(){row[key]=value;}
    }
    if custom.as_object().is_some_and(|o|!o.is_empty()){row["mouseDraw"]=custom;}
    if row["resultOpacity"].is_null(){alias(row,"opacity","resultOpacity");}
    let fixed=if let Some(value)=num(&row["seed"]).filter(|n|n.fract()==0.&&within(*n,0.,u32::MAX as f64)){
        row["seed"]=json!((value as u32).to_string());
        true
    }else{row["seed"]=json!("");false};
    let mode=row["seedMode"].as_str().unwrap_or_default();
    let increment=mode=="increment"&&fixed;
    let mode=match mode{"random"=>"random",""|"fixed"|"increment" if fixed=>"fixed",_=>"global"};
    row["seedMode"]=json!(mode);
    row["incrementSeed"]=json!(increment);
    let mut own=false;
    for (key,other,default) in [("strength","defaultStrength",0.6),("noise","defaultNoise",0.)]{
        let initial=number(global,other,default)?;
        let value=if present(&row[key]){Some(num(&row[key]).ok_or(BAD)?)}else{None};
        let local=value.is_some_and(|v|version>=3||row["seamFix"]==true||v!=initial);
        row[format!("{key}Own")]=json!(local);
        row[key]=json!(value.unwrap_or(initial).clamp(0.,1.));
        own|=local;
    }
    row["own"]=json!(own);
    row["featherSet"]=json!(row["featherSet"]==true);
    let pad=num(&global["gridOverlap"]).unwrap_or(96.);
    for (key,min,max,fallback) in [("fill",0.,1.,0.04),("border",0.,1.,0.7),("stroke",1.,8.,2.),
        ("resultOpacity",0.,1.,1.),("overlap",0.,16384.,pad),("feather",0.,16384.,32.)]{
        let v=num(&row[key]).unwrap_or(fallback).clamp(min,max);
        row[key]=if matches!(key,"overlap"|"feather"){json!(v.round()as i32)}else{json!(v)};
    }
    if !present(&row["label"]){row["label"]=json!(format!("seq{}",n+1));}
    if let Some(items)=row["detectedTags"].as_array(){
        let tags=items.iter().filter_map(Value::as_str).map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>();
        row["detectedTags"]=json!(tags.join(", "));
    }
    Ok(())
}
pub(super) fn prepare(
    row:&mut Value,n:usize,canvas:[u32;2],version:i32,global:&Value,w:&mut Work<'_>,
)->Result<Area>{
    let area=geometry(row,canvas,w)?;
    settings(row,n,version,global)?;
    let crop=expanded(area,whole(&row["overlap"])?,canvas)?;
    for (key,target) in [("visibleBounds",area),("cropBounds",crop)]{
        let v=take(row,key);
        if !v.is_null()&&from_bounds(&v,canvas.map(|n|n+1))?!=target{w.warn(CHANGED);}
    }
    let submit=take(row,"submitSize");
    if !submit.is_null(){size(&submit,["width","height"])?;}
    strip(row,&["status","error","order","link","lockArea","lockImage","mask"]);
    Ok(crop)
}
