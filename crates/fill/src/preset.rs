//! Bounded interchange for gradients and compressed patterns. A preset is
//! self-contained, never a reference to a local file or an external URL.
use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
pub const LIMIT:usize=1024;
const MAX:usize=8<<20;
fn validate(mut items:Vec<Ramp>)->Result<Vec<Ramp>>{
    if items.is_empty()||items.len()>LIMIT{return Err(format!("每组应包含 1 到 {LIMIT} 个渐变预设"));}
    for r in &mut items{r.validate()?;}
    Ok(items)
}
pub fn decode(data:&[u8])->Result<Vec<Ramp>>{
    if data.len()>MAX{return Err("渐变预设文件超过 8 MB".into());}
    let mut payload:Value=serde_json::from_slice(data.strip_prefix(&[239,187,191]).unwrap_or(data)).map_err(|_|"渐变预设格式无效")?;
    if payload.get("ramps").is_some(){payload=payload["ramps"].take();}
    if !payload.is_array(){payload=Value::Array(vec![payload]);}
    if payload.as_array().is_none_or(|v|v.len()>LIMIT){return Err("渐变预设数量超出上限".into());}
    validate(serde_json::from_value(payload).map_err(|_|"渐变色标、范围或参数有误")?)
}
pub fn encode(ramps:&[Ramp])->Result<Vec<u8>>{
    #[derive(Serialize)]
    struct File{r#type:&'static str,version:u8,ramps:Vec<Ramp>}
    let file=File{r#type:"MouseDraw.Gradients",version:1,ramps:validate(ramps.to_vec())?};
    let bytes=serde_json::to_vec(&file).map_err(|e|e.to_string())?;
    if bytes.len()>MAX{return Err("渐变预设文件超过 8 MB，请分组导出".into());}
    Ok(bytes)
}
pub fn import(dest:&mut Vec<Ramp>,items:Vec<Ramp>)->Result<()>{
    let mut items=validate(items)?;
    if dest.len()+items.len()>LIMIT{return Err("渐变预设数量已达上限，请先导出部分预设".into());}
    let mut used:std::collections::BTreeSet<_>=dest.iter().map(|s|s.name.clone()).collect();
    for v in &mut items{
        let prefix:String=v.name.chars().take(90).collect();
        let mut i=1;
        while !used.insert(v.name.clone()){i+=1;v.name=format!("{prefix} {i}");}
    }
    dest.extend(items);
    Ok(())
}
pub fn encode_texture(tile:&Swatch,t:&Tiles,w:&mut Work<'_>)->Result<Vec<u8>>{
    let bytes=layer::encode(tile,t,w)?;
    let encoded=bytes.len().div_ceil(3)*4;
    w.reserve(encoded+65536)?;
    // Only the small header needs JSON escaping. Encode base64 directly
    // into the final buffer rather than retaining a second copy.
    let mut p=Swatch::new(tile.name.chars().take(150).collect(),tile.size());
    p.id=tile.id.chars().take(96).collect();
    let mut result=serde_json::to_vec(&p).map_err(|e|e.to_string())?;
    if result.pop()!=Some(b'}'){return Err("图案头部无法写出".into());}
    result.try_reserve_exact(encoded+16).map_err(|_|"图案预设内存不足")?;
    result.extend_from_slice(b",\"data\":\"");
    let start=result.len();
    result.resize(start+encoded,0);
    STANDARD.encode_slice(&bytes,&mut result[start..]).map_err(|_|"图案预设无法编码")?;
    result.extend_from_slice(b"\"}");
    Ok(result)
}
pub fn decode_texture(raw:&[u8],w:&mut Work<'_>)->Result<(Swatch,Tiles)>{
    if raw.len()>archive::MAX_JSON{return Err("图案预设文件过大".into());}
    w.reserve(raw.len())?;
    let tile:Swatch=serde_json::from_slice(raw).map_err(|_|"图案预设文件无效")?;
    tile.area()?;
    if tile.attachment.is_some()||tile.data.is_none(){return Err("图案预设缺少原始像素".into());}
    let mut spec=Spec::swatch(tile);spec.validate()?;
    let doc=Document::new(1,1,Depth::Sixteen)?;
    let pattern=pattern_tile(&doc,&spec,w)?.ok_or("图案无法解码")?;
    let Some(Material::Pattern(p))=spec.fill else{return Err("缺少图案".into());};
    let mut tile=p.tile;tile.data=None;
    Ok((tile,pattern))
}
/// Neutral built-ins are generated independently of the user's assets.
pub fn builtins()->Vec<Ramp>{
    let reverse=Ramp{name:"白到黑".into(),..Ramp::pair([FULL;3],[0;3])};
    let mut list=vec![Ramp::linked(false),Ramp::linked(true),Ramp::default(),reverse];
    for (name,colors) in [
        ("彩虹",&[0xf74a4e,0xffad3b,0xffec55,0x6cce76,0x26b3db,0x7851cb,0xcf356e][..]),
        ("透明彩虹",&[0xff3e64,0xfca949,0xffec55,0x6cce76,0x26b3db,0x7851cb,0xcf356e]),
        ("清晨",&[0x5177a8,0x85b2d5,0xc0dce1,0xffead7,0xffab88]),
        ("云隙",&[0x254376,0x387db0,0x7fc8de,0xf8f0d8]),
        ("晚霞",&[0x2f285c,0x834979,0xe07188,0xa82535,0xff995d,0xffdc9b]),
        ("日落余晖",&[0x381e44,0x92344b,0xe97758,0xffcb87,0xffefd5]),
        ("暮色",&[0x1d283f,0x595f8b,0xbfa1b7,0xfbe4c7]),
        ("极夜",&[0x0c213c,0x154c76,0x046477,0x56bea5,0xc2fbdd]),
        ("冷暖对比",&[0x273a6e,0x97bcea,0xf5cc90,0xab4639]),
        ("青蓝",&[0x023846,0x0099ba,0x91f5eb]),
        ("黄昏",&[0x241635,0x904671,0xf48256,0xffebc0]),
        ("晨光",&[0x8bb1df,0xf7decb,0xfff8dd]),
        ("灰阶金属",&[0x1e1e1e,0xc4c4c4,0x565656,0xffffff,0x393939]),
        ("铜色",&[0x321b19,0xc47f55,0xffdfbe,0x7e3d24]),
        ("渐变光谱",&[0xff2020,0xffef0b,0x2eff30,0x21dddd,0x3030ff,0xfe1bff,0xff2020]),
        ("森林",&[0x102b28,0x1c635d,0x6ea67a,0xf6edaf]),
        ("紫丁香",&[0x3b2648,0xad89c8,0xffecef]),
        ("暮云",&[0x2f3948,0xa9b9cf,0xf4c8b7,0xfbefe2]),
    ]{
        let colors=colors.iter().enumerate().map(|(i,&value)|{
            let rgb=[value>>16,value>>8,value].map(|c|(c&255)as u16*257);
            Ink::new(i as f64/(colors.len()-1)as f64,rgb)
        }).collect();
        let mut ramp=Ramp{name:name.into(),colors,method:Method::Perceptual,..Default::default()};
        if name=="透明彩虹"{ramp.opacity=vec![Opacity::new(0.,0.),Opacity::new(0.24,1.),Opacity::new(0.76,1.),Opacity::new(1.,0.)];}
        if name=="晚霞"{
            for (ink,at)in ramp.colors.iter_mut().zip([0.,0.35,0.58,0.68,0.78,1.]){ink.stop.at=at;}
            ramp.opacity=vec![Opacity::new(0.,1.),Opacity::new(0.32,0.5),Opacity::new(0.66,0.5),Opacity::new(1.,1.)];
        }
        list.push(ramp);
    }
    for (name,model,roughness,seed) in [("水纹",Model::Hsb,0.6,509),("细砂",Model::Lab,0.87,31),("杂色",Model::Rgb,0.52,2093)]{
        let mut noise=Noise{model,roughness,seed,..Default::default()};
        if model==Model::Hsb{noise.min=[0.48,0.3,0.3];noise.max=[0.65,0.9,1.];}
        if model==Model::Lab{noise.min=[0.12,0.48,0.44];noise.max=[0.95,0.55,0.6];}
        list.push(Ramp{name:name.into(),style:Type::Noise,noise,..Default::default()});
    }
    list
}
