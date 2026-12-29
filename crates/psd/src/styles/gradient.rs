//! Grdn objects are also shared by the GRD and ASL preset formats.
use super::*;
use fill::{Ramp,Method,Model,Type,Link,Ink,Opacity,Stop};

const ERROR:&str="渐变的颜色、色标或杂色设置不受支持";
pub(crate) const LOSS:&str="GRD 无法保留自定义混合曲线、HSL 杂色或额外杂色透明度标，请导出 JSON";
pub(crate) fn representable(r:&Ramp)->bool{
    !r.colors.iter().any(|c|!c.stop.curve.is_empty())&&!r.opacity.iter().any(|c|!c.stop.curve.is_empty())
        &&(r.style!=Type::Noise||r.noise.model!=Model::Hsl&&(!r.transparency||r.opacity.iter().all(|a|a.opacity==1.)))
}
pub(crate) fn method(name:&Fields)->Method{
    match get(name,"gradientsInterpolationMethod").or_else(||get(name,"gs99")){
        Some("Perc")=>Method::Perceptual,Some("Lnr ")=>Method::Linear,
        Some("Smoo")=>Method::Smooth,_=>Method::Classic,
    }
}
pub(crate) fn interpolation(method:Method)->Field{
    Field::choice("gradientInterpolationMethodType",match method{
        Method::Classic=>"Gcls",Method::Linear=>"Lnr ",Method::Smooth=>"Smoo",Method::Perceptual=>"Perc",
    })
}
fn mark(f:&Fields)->Stop{
    let mut stop=Stop::new(number(f,"Lctn",0.)/4096.);
    stop.mid=amount(f,"Mdpn",0.5);
    stop
}
pub(crate) fn parse(f:&Fields)->Res<Ramp>{
    let mut r=Ramp{name:clean(get(f,"Nm  ").unwrap_or("渐变")),method:method(f),..Ramp::default()};
    match get(f,"GrdF"){
        Some("ClNs")=>{
            r.style=Type::Noise;
            let noise=&mut r.noise;
            noise.model=match get(f,"ClrS"){
                Some("HSBl"|"HSBC")=>Model::Hsb,Some("LbCl")=>Model::Lab,
                None|Some("RGBC")=>Model::Rgb,_=>return Err(ERROR.into()),
            };
            noise.seed=number(f,"RndS",12851.)as i64;
            noise.roughness=number(f,"Smth",2048.)/4096.;
            noise.restrict=flag(f,"VctC",true);
            noise.alpha=flag(f,"ShTr",false);
            for (key,channels) in [("Mnm ",&mut noise.min),("Mxm ",&mut noise.max)]{
                if let Some(values)=list(f,key){
                    if values.len()<3{return Err(ERROR.into());}
                    for (dst,src) in channels.iter_mut().zip(values){
                        *dst=match src{Field::Int(i)=>f64::from(*i),Field::Real(v)=>*v,_=>return Err(ERROR.into())}/100.;
                    }
                }
            }
        }
        Some("CstS")|None=>{
            r.smoothness=number(f,"Intr",4096.)/4096.;
            let colors=list(f,"Clrs").filter(|v|(1..=256).contains(&v.len())).ok_or(ERROR)?;
            r.colors.clear();
            for v in colors{
                let m=record(v).ok_or(ERROR)?;
                let (link,default)=match get(m,"Type"){
                    Some("FrgC")=>(Some(Link::Fg),[0;3]),
                    Some("BckC")=>(Some(Link::Bg),[ONE;3]),
                    _=>(None,color(m,"Clr ").ok_or(ERROR)?),
                };
                let mut ink=Ink::new(0.,color(m,"Clr ").unwrap_or(default));
                ink.stop=mark(m);ink.link=link;r.colors.push(ink);
            }
            if let Some(alpha)=list(f,"Trns").filter(|a|!a.is_empty()){
                if alpha.len()>256{return Err(ERROR.into());}
                r.opacity.clear();
                for v in alpha{
                    let m=record(v).ok_or(ERROR)?;
                    r.opacity.push(Opacity{stop:mark(m),opacity:amount(m,"Opct",1.)});
                }
            }
        }
        _=>return Err(ERROR.into()),
    }
    r.validate()?;
    Ok(r)
}
fn marked(stop:&Stop)->Fields{
    Fields::from([
        ("Lctn".into(),Field::Int((stop.at*4096.).round()as i32)),
        ("Mdpn".into(),Field::Int((stop.mid*100.).round()as i32)),
    ])
}
pub(crate) fn native(r:&Ramp)->Field{
    let mut f=Fields::new();
    f.insert("Nm  ".into(),Field::Text(clean(&r.name)));
    if r.style==Type::Noise{
        let n=&r.noise;
        let model=match n.model{Model::Hsb=>"HSBl",Model::Lab=>"LbCl",_=>"RGBC"};
        f.insert("GrdF".into(),Field::choice("GrdF","ClNs"));
        f.insert("ClrS".into(),Field::choice("ClrS",model));
        f.insert("Smth".into(),Field::Int((n.roughness*4096.).round()as i32));
        f.insert("RndS".into(),Field::Int(n.seed as i32));
        f.insert("ShTr".into(),Field::Bool(n.alpha&&r.transparency));
        f.insert("VctC".into(),Field::Bool(n.restrict));
        for (k,c,last) in [("Mnm ",n.min,0.),("Mxm ",n.max,1.)]{
            f.insert(k.into(),Field::List(c.into_iter().chain([last]).map(|x|Field::Int((x*100.).round()as i32)).collect()));
        }
    }else{
        f.insert("GrdF".into(),Field::choice("GrdF","CstS"));
        f.insert("Intr".into(),Field::Real((r.smoothness*4096.).round()));
        f.insert("Clrs".into(),Field::List(r.colors.iter().map(|c|{
            let mut m=marked(&c.stop);
            let kind=match c.link{Some(Link::Fg)=>"FrgC",Some(Link::Bg)=>"BckC",None=>"UsrS"};
            m.insert("Type".into(),Field::choice("Clry",kind));
            if c.link.is_none(){m.insert("Clr ".into(),rgb(c.value()));}
            Field::Object("Clrt".into(),m)
        }).collect()));
        f.insert("Trns".into(),Field::List(r.opacity.iter().map(|a|{
            let mut m=marked(&a.stop);
            m.insert("Opct".into(),percent(if r.transparency{a.opacity}else{1.}));
            Field::Object("TrnS".into(),m)
        }).collect()));
    }
    Field::Object("Grdn".into(),f)
}
pub(crate) fn projection(r:&Ramp,reverse:bool)->Res<Ramp>{
    if !reverse&&representable(r){return Ok(r.clone());}
    let sampler=r.sampler()?;
    let mut out=Ramp{name:r.name.clone(),..Ramp::default()};
    out.colors.clear();out.opacity.clear();
    for i in 0..256{
        let at=(4096.*f64::from(i)/255.).round()/4096.;
        let [red,green,blue,alpha]=sampler.color(if reverse{1.-at}else{at});
        out.colors.push(Ink::new(at,[red,green,blue]));
        out.opacity.push(Opacity::new(at,f64::from(alpha)/65535.));
    }
    Ok(out)
}
