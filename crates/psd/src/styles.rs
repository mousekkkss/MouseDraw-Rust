//! Shared Photoshop action dictionaries for the preset and layer formats.
use super::*;
use descriptor::{Field,Fields,get};
use std::sync::Arc;
use mousedraw_fill as fill;
use mousedraw_style::{self as fx,Style,Step,Kind};
pub(crate) mod tileset;
pub(crate) mod gradient;
pub(crate) mod options;
pub(crate) mod effect;
pub(crate) mod exact;
mod material;
pub(crate) mod composition;
mod surface;
mod legacy;
mod layers;
#[cfg(test)]mod tests;
type Blocks=std::collections::BTreeMap<[u8;4],Arc<[u8]>>;
pub(crate) use layers::{Plan,Row,import,read_ranges};

pub(crate) fn record(f:&Field)->Option<&Fields>{if let Field::Object(_,v)=f{Some(v)}else{None}}
pub(crate) fn object<'a>(f:&'a Fields,key:&str)->Option<&'a Fields>{record(f.get(key)?)}
fn list<'a>(f:&'a Fields,key:&str)->Option<&'a [Field]>{if let Field::List(v)=f.get(key)?{Some(v)}else{None}}
fn flag(f:&Fields,key:&str,default:bool)->bool{if let Some(Field::Bool(v))=f.get(key){*v}else{default}}
fn number(f:&Fields,key:&str,default:f64)->f64{descriptor::number(f,key,default).unwrap_or(default)}
fn amount(f:&Fields,key:&str,default:f64)->f64{number(f,key,default*100.)/100.}
fn percent(v:f64)->Field{Field::Unit(*b"#Prc",v*100.)}
fn degrees(v:f64)->Field{Field::Unit(*b"#Ang",v)}
fn pixels(v:f64)->Field{Field::Unit(*b"#Pxl",v)}
fn mode(blend:Blend)->Field{Field::choice("BlnM",comps::name(blend.code()))}
fn read_mode(f:&Fields,key:&str,default:Blend)->Blend{
    get(f,key).and_then(comps::mode).and_then(Blend::from_code).unwrap_or(default)
}
pub(super) fn rgb(value:[u16;3])->Field{
    let mut f=Fields::new();
    for (key,v) in ["Rd  ","Grn ","Bl  "].into_iter().zip(value){f.insert(key.into(),Field::Real(f64::from(v)/257.));}
    Field::Object("RGBC".into(),f)
}
pub(super) fn color(f:&Fields,key:&str)->Option<[u16;3]>{
    let Field::Object(class,c)=f.get(key)? else{return None};
    let channel=|k:&str|descriptor::number(c,k,f64::NAN).filter(|v|v.is_finite());
    let word=|n:f64|(n.clamp(0.,1.)*65535.).round()as u16;
    Some(match class.as_str(){
        "Grsc"=>[word(channel("Gry ")?/100.);3],
        "CMYC"=>{
            let factor=(1.-channel("Blck")?/100.).clamp(0.,1.);
            [channel("Cyn ")?,channel("Mgnt")?,channel("Ylw ")?].map(|n|word((1.-n/100.)*factor))
        }
        "HSBC"|"HSBl"=>hsb(channel("H   ")?/360.,channel("Strt")?/100.,channel("Brgh")?/100.).map(word),
        "LbCl"|"LABC"=>lab(channel("Lmnc")?,channel("A   ")?,channel("B   ")?).map(word),
        _ if c.contains_key("redFloat")=>[channel("redFloat")?,channel("greenFloat")?,channel("blueFloat")?].map(word),
        _=>[channel("Rd  ")?,channel("Grn ")?,channel("Bl  ")?].map(|n|word(n/255.)),
    })
}
fn hsb(h:f64,s:f64,v:f64)->[f64;3]{
    let hue=h.rem_euclid(1.)*6.;
    let s=s.clamp(0.,1.);let v=v.clamp(0.,1.);
    [5.,3.,1.].map(|k|v*(1.-s*(2.-((hue+k)%6.-2.).abs()).clamp(0.,1.)))
}
// Lab descriptors use a D50 reference white. Bradford adaptation is
// performed before the D65 sRGB transfer curve and final gamut clipping.
fn lab(l:f64,a:f64,b:f64)->[f64;3]{
    let f=(l.clamp(0.,100.)+16.)/116.;
    let linear=|v:f64|if v>6./29.{v*v*v}else{(108./841.)*(v-4./29.)};
    let x=linear(f+a.clamp(-128.,127.)/500.)*(0.3457/0.3585);
    let y=linear(f);
    let z=linear(f-b.clamp(-128.,127.)/200.)*(0.2958/0.3585);
    let u=0.955473421488075*x-0.023098454948765*y+0.063259243200571*z;
    let v=-0.028369709333864*x+1.009995398081304*y+0.021041441191917*z;
    let w=0.012314014864482*x-0.020507649298899*y+1.330365926242124*z;
    [
        (12831.*u-1974.*w)/3959.-329.*v/214.,
        (-851781.*u+1648619.*v+36519.*w)/878810.,
        (705.*u-2585.*v)/12673.+705.*w/667.,
    ].map(|value|if value<=0.0031308{value*12.92}else{1.055*value.powf(1./2.4)-0.055})
}
fn point(x:Field,y:Field)->Field{
    Field::Object("Pnt ".into(),Fields::from([("Hrzn".into(),x),("Vrtc".into(),y)]))
}
fn coords(f:&Fields,key:&str)->[f64;2]{
    object(f,key).map_or([0.;2],|p|[number(p,"Hrzn",0.),number(p,"Vrtc",0.)])
}
pub(super) fn clean(text:&str)->String{text.trim().chars().filter(|c|!c.is_control()).take(96).collect()}
