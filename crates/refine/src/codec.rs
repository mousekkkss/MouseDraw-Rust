//! The compact drawing boxes and the independent workspace deliberately
//! use different coordinate systems and limits. Only the latter has images.
use super::*;
use guards::{bounds,dimension,object,valid_id,Work};

mod decode;
mod encode;
pub(crate) mod repair;
pub mod regions;
pub mod fit;
pub(crate) use decode::{board,frames};
pub(crate) use encode::{write_board,write_frames};
const FRAME_FIELDS:&[&str]=&["x","y","w","h","id","name","color","fill","border","stroke",
    "prompt","negative","seed","seedMode","locked","ratioLock","enabled","own","overlap","feather","strength","noise"];
const WORKSPACE_FIELDS:&[&str]=&["selectedResultId","previewMode","mask","displayMask","lockArea","lockImage","link","candidates"];
const BOARD_FIELDS:&[&str]=&["width","height","sourceWidth","sourceHeight","scale","settings","boxes","source",
    "matte","followDrawing","autosave","upscaleMode"];
const BAD_ID:&str="精修框、候选或链接的编号重复或无效";
const SELECTED:&str="候选选择已失效，已保留同一精修框的最后一张候选";
const AREA_KEYS:[&str;4]=["x","y","w","h"];
fn strip(v:&mut Value,names:&[&str]){
    if let Some(map)=v.as_object_mut(){
        for &field in names{map.remove(field);}
    }
}
fn take(v:&mut Value,key:&str)->Value{
    v.as_object_mut().and_then(|m|m.remove(key)).unwrap_or_default()
}
fn num(v:&Value)->Option<f64>{
    v.as_f64().or_else(||v.as_str().filter(|s|s.len()<=48)?.trim().parse().ok()).filter(|n|n.is_finite())
}
fn number(v:&Value,key:&str,default:f64)->Result<f64>{
    if v[key].is_null(){Ok(default)}else{num(&v[key]).ok_or_else(||BAD.into())}
}
fn whole(v:&Value)->Result<i32>{
    num(v).filter(|n|n.fract()==0.&&n.abs()<=i32::MAX as f64).map(|n|n as i32).ok_or_else(||SIZE.into())
}
fn size(v:&Value,fields:[&str;2])->Result<[u32;2]>{
    dimension([whole(&v[fields[0]])?as u32,whole(&v[fields[1]])?as u32])
}
fn rect(v:&Value,canvas:[u32;2])->Result<Area>{
    let mut values=[0;4];
    for (n,k) in values.iter_mut().zip(AREA_KEYS){*n=whole(&v[k])?;}
    bounds(values,canvas)
}
fn rect_into(v:&mut Value,area:Area){
    if !v.is_object(){*v=json!({});}
    for (k,n) in AREA_KEYS.into_iter().zip(area){v[k]=json!(n);}
}
fn keep_rect(v:&mut Value){
    for (field,keys) in [("rect",AREA_KEYS.as_slice()),("size",["width","height"].as_slice())]{
        if let Some(view)=v.get_mut(field){
            strip(view,keys);
            if view.as_object().is_none_or(|o|o.is_empty()){strip(v,&[field]);}
        }
    }
}
/// Keep a precise fractional placement if it still yields the stored pixel
/// rectangle. Moving the box recomputes that placement on the new canvas.
fn pixels(f:&Value,canvas:[u32;2])->Result<Area>{
    let keys=["x","y","width","height"];
    let mut a=[0.;4];
    for (n,k) in a.iter_mut().zip(keys){*n=num(&f[k]).ok_or(SIZE)?;}
    let [x,y,width,height]=a;
    if x< -1e-6||y< -1e-6||width<=0.||height<=0.||x>=1.||y>=1.||x+width>1.000001||y+height>1.000001{
        return Err(SIZE.into());
    }
    let [w,h]=canvas.map(f64::from);
    let ix=(x*w).round().clamp(0.,w-1.);
    let iy=(y*h).round().clamp(0.,h-1.);
    Ok([ix,iy,(width*w).round().clamp(1.,w-ix),(height*h).round().clamp(1.,h-iy)].map(|n|n as i32))
}
fn fraction(extra:&mut Value,area:Area,canvas:[u32;2])->Result<()>{
    let Some(f)=extra.get_mut("fraction").filter(|f|!f.is_null())else{return Ok(());};
    if pixels(f,canvas)?!=area{
        let keys=["x","y","width","height"];
        let [w,h]=canvas.map(f64::from);
        for (i,key) in keys.iter().enumerate(){f[*key]=json!(area[i]as f64/[w,h][i%2]);}
    }
    Ok(())
}
fn within(n:f64,min:f64,max:f64)->bool{n.is_finite()&&(min..=max).contains(&n)}
fn length(s:&str,max:usize)->bool{s.chars().take(max+1).count()<=max}
fn color(s:&str)->bool{s.len()==7&&s.starts_with('#')&&s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)}
fn validate_frame(f:&Frame,canvas:[u32;2],independent:bool)->Result<()>{
    bounds(f.area,canvas)?;
    if !valid_id(&f.id){return Err(BAD_ID.into());}
    if !color(&f.color)||!length(&f.name,96)||!length(&f.prompt,16000)||!length(&f.negative,16000)||
        !matches!(f.seed_mode.as_str(),"global"|"fixed"|"random")||
        !f.seed.is_empty()&&(!f.seed.bytes().all(|n|n.is_ascii_digit())||f.seed.len()>10||f.seed.parse::<u32>().is_err())||
        !within(f.fill,0.,1.)||!within(f.border,0.,1.)||!within(f.stroke,1.,8.)||
        !within(f.strength,if independent{0.}else{0.01},1.)||!within(f.noise,0.,1.)||
        f.overlap<0||f.feather<0||f.overlap>(if independent{16384}else{256})||f.feather>(if independent{16384}else{200}){
        return Err(BAD.into());
    }
    if independent{
        if f.lock_area.is_some()!=f.lock_image.is_some(){return Err("精修保护区域与原图须成对保存".into());}
        if f.candidates.len()>MAX_CANDIDATES{return Err(BIG.into());}
        let mut ids=BTreeSet::new();
        for candidate in &f.candidates{
            if !valid_id(&candidate.id)||!ids.insert(candidate.id.as_str()){return Err(BAD_ID.into());}
            bounds(candidate.area,canvas)?;
            if !length(&candidate.source,96)||!length(&candidate.created_at,40){return Err(BAD.into());}
            parameters(&candidate.params)?;
        }
        if !f.selected.is_empty()&&!ids.contains(f.selected.as_str())||f.result&&f.candidates.is_empty(){
            return Err("当前精修框找不到选中的候选".into());
        }
    }else if !f.candidates.is_empty()||!f.selected.is_empty()||f.result||f.mask.is_some()||f.display_mask.is_some()||
        f.lock_area.is_some()||f.lock_image.is_some()||f.link.is_some(){
        return Err("画布上的精修框不能直接存放工作台图片".into());
    }
    object(&f.extra)
}
fn limits(v:&Value,fields:&[(&str,f64,f64,bool)])->Result<()>{
    for &(key,lo,hi,integer) in fields{
        if !v[key].is_null(){
            let n=num(&v[key]).ok_or(BAD)?;
            if !within(n,lo,hi)||integer&&n.fract()!=0.{return Err(BAD.into());}
        }
    }
    Ok(())
}
fn parameters(v:&Value)->Result<()>{
    if v.is_null(){return Ok(());}
    object(v)?;
    limits(v,&[("seed",0.,u32::MAX as f64,true),("steps",0.,500.,true),("scale",0.,100.,false),
        ("strength",0.,1.,false),("noise",0.,1.,false),("rescale",0.,1.,false)])?;
    if !v["width"].is_null()||!v["height"].is_null(){size(v,["width","height"])?;}
    for k in ["crop","submit"]{if !v[k].is_null(){size(&v[k],["width","height"])?;}}
    if let Some(chars)=v.get("characters").and_then(Value::as_array)&&chars.len()>6{return Err(BIG.into());}
    Ok(())
}
fn validate_board(b:&Board)->Result<()>{
    dimension(b.size)?;
    if let Some(size)=b.source_size{dimension(size)?;}
    if !within(b.scale,f64::MIN_POSITIVE,16384.)||!matches!(b.upscale_mode.as_str(),"canvas"|"detail"|"ai"){
        return Err(BAD.into());
    }
    object(&b.settings)?;
    object(&b.extra)?;
    limits(&b.settings,&[("rows",1.,128.,true),("cols",1.,128.,true),("gridOverlap",0.,16384.,true),
        ("defaultStrength",0.,1.,false),("defaultNoise",0.,1.,false),("hdTileSize",64.,16384.,true),
        ("maskBrushHardness",0.,1.,false),("maskBrushSize",4.,256.,true),("queueDelayMin",0.,3600.,false),
        ("queueDelayMax",0.,3600.,false),("queueLongBreakEvery",0.,10000.,true),("queueLongBreakSec",0.,86400.,false)])?;
    if b.boxes.len()>MAX_BOXES||b.count()>MAX_TOTAL{return Err(BIG.into());}
    Ok(())
}
