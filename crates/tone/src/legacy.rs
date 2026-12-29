//! Conservative adapters for the older adjustment rows. A payload we cannot
//! interpret is left in its original metadata, never replaced by a default.
use super::*;
use serde_json::Value;
use base64::{Engine,engine::general_purpose::STANDARD};
use std::sync::Arc;
const INVALID:&str="旧调整图层的参数不完整或超出范围";
fn read_rgb(v:&Value)->Option<Rgb>{
    let h=v.as_str()?.strip_prefix('#')?;
    if h.len()!=6||!h.is_ascii(){return None}
    let n=u32::from_str_radix(h,16).ok()?;
    Some([n>>16,(n>>8)&255,n&255].map(|v|v as u16*257))
}
fn triple(v:&Value)->Option<[f64;3]>{
    Some([v[0].as_f64()?,v[1].as_f64()?,v[2].as_f64()?])
}
fn statistics(v:&Value)->Option<Statistics>{
    Some(Statistics{mean:triple(&v["mean"])?,spread:triple(&v["spread"])?})
}
fn lookup(v:&Value)->Result<Cube,String>{
    let n=v["size"].as_u64().ok_or(INVALID)? as usize;
    if !(2..=33).contains(&n){return Err(INVALID.into())}
    let name=v["name"].as_str().unwrap_or("颜色查找").chars().take(128).collect();
    let deep=v["pixels16"].is_string();
    let s=v[if deep{"pixels16"}else{"pixels"}].as_str().ok_or(INVALID)?;
    if s.len()!=n.pow(3)*if deep{8}else{4}{return Err(INVALID.into())}
    let bytes=STANDARD.decode(s).map_err(|_|INVALID)?;
    let stride=if deep{6}else{3};
    if bytes.len()!=n.pow(3)*stride{return Err(INVALID.into())}
    let pixels=bytes.chunks_exact(stride).map(|p|std::array::from_fn(|k|if deep{
        u16::from_le_bytes([p[2*k],p[2*k+1]])
    }else{p[k] as u16*257})).collect();
    Ok(Cube{name,size:n,pixels})
}
fn native(v:&Value)->Option<Rgb>{
    let a=triple(v)?;
    a.iter().all(|n|(0.0..=MAX).contains(n)&&n.fract()==0.).then(||a.map(|v|v as u16))
}
pub fn legacy(v:&Value)->Result<Adjustment,String>{
    let d=DEFINITIONS.iter().find(|d|v["id"]==d.key).ok_or("不支持此旧调整图层")?;
    let mut a=Adjustment::new(d.command,[0;3],[255;3])?;
    if let Some(rgb)=read_rgb(&v["fg"]){a.fg=rgb}
    if let Some(rgb)=read_rgb(&v["bg"]){a.bg=rgb}
    for (i,value) in a.values.iter_mut().enumerate(){*value=v["values"][i].as_f64().ok_or(INVALID)?}
    if d.command==79{
        for i in 0..4{
            let list=v["curves"][i].as_array().ok_or(INVALID)?;
            if !(2..=256).contains(&list.len()){return Err(INVALID.into())}
            let mut knots=Vec::with_capacity(list.len());
            for pair in list{
                knots.push(Knot{input:word(pair["input"].as_f64().ok_or(INVALID)?*257.),
                    output:word(pair["output"].as_f64().ok_or(INVALID)?*257.)})
            }
            a.curves[i]=knots;
        }
    }
    if d.command==89&&!v["lut"].is_null(){a.cube=Some(Arc::new(lookup(&v["lut"])?))}
    if d.command==92{
        let gradient=&v["ramp"];
        a.stops=vec![Stop::new(0,a.fg),Stop::new(65535,a.bg)];
        if let Some(colors)=gradient["colors"].as_array(){
            if !(2..=256).contains(&colors.len())||gradient["type"]=="noise"{
                return Err("该渐变映射需要旧版专用插值".into())
            }
            let mut stops=Vec::new();
            for c in colors{
                let color=match c["link"].as_str(){
                    Some("fg")=>a.fg,Some("bg")=>a.bg,
                    _=>native(&c["rgb16"]).or_else(||read_rgb(&c["color"])).ok_or(INVALID)?,
                };
                let mut s=Stop::new(word(c["at"].as_f64().ok_or(INVALID)?*MAX),color);
                s.mid=word(c["mid"].as_f64().unwrap_or(0.5)*MAX);
                if gradient["transparency"]!=false&&let Some(alpha)=gradient["opacity"].as_array(){
                    if alpha.len()>256{return Err(INVALID.into())}
                    let t=s.at as f64/MAX;let mut lower=(0.,1.);let mut upper=(1.,1.);
                    for a in alpha{
                        let x=a["at"].as_f64().ok_or(INVALID)?;
                        let y=a["opacity"].as_f64().ok_or(INVALID)?;
                        if x<=t{lower=(x,y)}
                        if x>=t{upper=(x,y);break}
                    }
                    let f=((t-lower.0)/(upper.0-lower.0).max(1e-9)).clamp(0.,1.);
                    s.opacity=word((lower.1+(upper.1-lower.1)*f)*MAX)
                }
                stops.push(s)
            }
            a.stops=stops
        }
    }
    if let Some(samples)=v["samples"].as_array(){
        if samples.len()>32{return Err(INVALID.into())}
        for s in samples{
            let color=native(&s["native"]).or_else(||read_rgb(&s["color"])).ok_or(INVALID)?;
            a.samples.push(Sample{color,exclude:s["exclude"]==true})
        }
    }
    for (i,b) in a.bands.iter_mut().enumerate(){
        if let Some(row)=v["bands"].get(i){
            b.angles=["a","b","c","d"].map(|k|row[k].as_f64().unwrap_or(0.));
            b.shift=["hue","saturation","lightness"].map(|k|row[k].as_f64().unwrap_or(0.));
        }
    }
    for (k,value) in a.gray.iter_mut().enumerate(){
        if let Some(n)=v["gray"][k].as_f64(){*value=n}
    }
    a.toning=triple(&v["toning"]).unwrap_or(a.toning);
    a.source=statistics(&v["match"]["source"]);a.target=statistics(&v["match"]["target"]);
    a.neutralize=v["neutralize"]==true;a.tint=v["tint"]==true;a.colorize=v["colorize"]==true;
    a.monochrome=v["monochrome"]==true;a.relative=v["relative"]==true;a.preserve=v["preserve"]==true;
    a.reverse=v["reverse"]==true;a.dither=v["dither"]==true;a.replace=v["replaceColor"]==true;
    a.validate()?;Ok(a)
}
