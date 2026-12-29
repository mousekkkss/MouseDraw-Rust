//! An RGB working profile and an independent proof profile. Only an
//! explicit conversion writes image samples. Display switches are transient.
use crate::{Job,Output,Proof};
use mousedraw_canvas::{Document,Color,Depth,Coord,Tiles,rgba8,rgba16,effect,sample_span};
use mousedraw_workset::Context;
use moxcms::{ColorProfile,DataColorSpace,Layout,RenderingIntent,TransformOptions,Transform16BitExecutor};
use serde::{Deserialize,Serialize};
use std::sync::Arc;
mod engine;
mod tiff;
pub use tiff::write_cmyk;
mod convert;
pub use convert::{convert,working_bytes,issue,preview,Image,Sample,PreviewColors};
pub use engine::{display_lut,lookup,Separation};
pub const ASSIGNED:&str="color.icc";
pub const TARGET:&str="color.proof.icc";
pub const SETTINGS:&str="mousedraw.color.v1";
pub const LEGACY:&str="mds1.root";
pub const MAX_BYTES:usize=8<<20;
pub const SIZES:[u32;7]=[1,3,5,11,31,51,101];
pub const SIDE:usize=33;
pub const INTENTS:[&str;4]=["可感知","相对比色","饱和度","绝对比色"];
pub type Lut=Arc<[[u16;4]]>;
const INVALID:&str="无法读取此 ICC 配置文件";
const RGB_ONLY:&str="请选择双向 RGB 工作空间配置文件";
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct View{pub proof:bool,pub gamut:bool}

#[derive(Debug,Clone,Copy,Serialize,Deserialize,Default,PartialEq,Eq)]
pub enum Kind{
    #[default] None,Srgb,P3,Adobe,Rec709,Rec2020,ColorMatch,Custom,Print,Coated,
}
impl Kind{
    pub const RGB:[Self;6]=[Self::Srgb,Self::P3,Self::Adobe,Self::Rec709,Self::Rec2020,Self::ColorMatch];
    pub fn name(self)->&'static str{
        match self{
            Self::None=>"未指定 · 以 sRGB 显示",Self::Srgb=>"sRGB",Self::P3=>"Display P3",
            Self::Adobe=>"Adobe RGB 兼容",Self::Rec709=>"Rec. 709",Self::Rec2020=>"Rec. 2020",
            Self::ColorMatch=>"ColorMatch RGB 兼容",Self::Custom=>"自定 RGB",Self::Print=>"自定 CMYK",
            Self::Coated=>"涂布纸 · 合成预估",
        }
    }
    pub fn print(self)->bool{matches!(self,Self::Print|Self::Coated)}
    fn external(self)->bool{matches!(self,Self::Print|Self::Custom)}
}
#[derive(Clone,Debug,Default,Serialize,Deserialize)]
pub struct Profile{
    pub kind:Kind,
    pub name:String,
    #[serde(skip)]
    data:Option<Arc<[u8]>>,
}
impl PartialEq for Profile{
    fn eq(&self,other:&Self)->bool{
        self.kind==other.kind&&self.name==other.name&&match (&self.data,&other.data){
            (None,None)=>true,(Some(a),Some(b))=>Arc::ptr_eq(a,b),_=>false
        }
    }
}
fn title(text:&str)->String{
    text.chars().filter(|c|!c.is_control()).take(96).collect::<String>().trim().to_owned()
}
fn tag_u32(bytes:&[u8],offset:usize)->usize{
    u32::from_be_bytes(bytes[offset..offset+4].try_into().unwrap()) as usize
}
// Bounds checks precede parsing. No path or profile name from the ICC data
// is used as a filesystem target.
fn inspect(bytes:&[u8])->Result<Kind,String>{
    if !(132..=MAX_BYTES).contains(&bytes.len()){return Err("ICC 文件尺寸应为 132 字节至 8 MiB".into())}
    let size=tag_u32(bytes,0);
    if size<132||size>bytes.len()||bytes.len()-size>3||!matches!(bytes[8],2|4)||&bytes[36..40]!=b"acsp"{
        return Err("需要完整的 ICC v2 或 v4 配置文件".into())
    }
    if !matches!(&bytes[12..16],b"scnr"|b"mntr"|b"prtr"|b"spac")||!matches!(&bytes[20..24],b"XYZ "|b"Lab "){return Err("ICC 设备类型或连接空间不受支持".into())}
    let kind=match &bytes[16..20]{b"RGB "=>Kind::Custom,b"CMYK"=>Kind::Print,_=>return Err("仅支持 RGB、CMYK 工作或校样配置文件".into())};
    let count=tag_u32(bytes,128);
    if !(1..=1024).contains(&count)||132+count*12>size{return Err(INVALID.into())}
    let mut input=false;let mut output=false;
    let mut total=0usize;
    for i in 0..count{
        let at=132+12*i;
        let start=tag_u32(bytes,at+4);let len=tag_u32(bytes,at+8);
        if start<132+count*12||start%4!=0||len<8||start>size||len>size-start{return Err(format!("ICC 目录第 {} 项的起始位置或长度无效",i+1))}
        total=total.saturating_add(len);
        if total>MAX_BYTES*8{return Err("ICC 标签展开体积过大".into())}
        match &bytes[at..at+4]{b"A2B0"|b"A2B1"=>input=true,b"B2A0"|b"B2A1"=>output=true,_=>{}}
    }
    if kind==Kind::Print&&!(input&&output){return Err("CMYK 校样需要同时包含输入和输出变换的配置文件".into())}
    Ok(kind)
}
/// moxcms 0.8.2 may emit a UTF-16 description or a short transfer
/// curve whose length is 2 mod 4, followed immediately by the next tag.
/// Align only our own newly encoded profiles. Incoming files stay strict.
fn align_builtin(raw:&[u8])->Result<Arc<[u8]>,String>{
    if !(132..=MAX_BYTES).contains(&raw.len()){return Err(INVALID.into())}
    let count=tag_u32(raw,128);
    if !(1..=1024).contains(&count)||132+12*count>raw.len(){return Err(INVALID.into())}
    let prefix=132+12*count;
    let mut normalized=raw[..prefix].to_vec();
    for n in 0..count{
        let at=136+12*n;
        let start=tag_u32(raw,at);let len=tag_u32(raw,at+4);
        if start<prefix||start>raw.len()||len>raw.len()-start||normalized.len()+len>MAX_BYTES{return Err(INVALID.into())}
        let offset=(normalized.len() as u32).to_be_bytes();
        normalized[at..at+4].copy_from_slice(&offset);
        normalized.extend_from_slice(&raw[start..start+len]);
        normalized.resize((normalized.len()+3)&!3,0);
    }
    let size=(normalized.len() as u32).to_be_bytes();
    normalized[..4].copy_from_slice(&size);
    inspect(&normalized)?;
    Ok(normalized.into())
}
impl Profile{
    pub fn builtin(kind:Kind)->Self{Self{kind,name:kind.name().into(),data:None}}
    pub fn label(&self)->&str{if self.name.is_empty(){self.kind.name()}else{&self.name}}
    pub fn import(bytes:Arc<[u8]>,name:&str)->Result<Self,String>{
        let p=Self{kind:inspect(&bytes)?,name:title(name),data:Some(bytes)};
        p.decode()?;
        Ok(p)
    }
    pub fn bytes(&self)->Result<Arc<[u8]>,String>{
        if self.kind==Kind::Coated||self.kind==Kind::None{return Err("没有可导出的 ICC 数据".into())}
        if let Some(data)=&self.data{
            if inspect(data)?!=self.kind{return Err(INVALID.into())}
            return Ok(data.clone())
        }
        let data=self.decode()?.encode().map_err(|e|e.to_string())?;
        align_builtin(&data)
    }
    fn decode(&self)->Result<ColorProfile,String>{
        use moxcms::{LocalizableString,ProfileText,Xyzd};
        let tagged=|p:&mut ColorProfile,name:&str|{
            p.cicp=None;
            p.description=Some(ProfileText::Localizable(vec![LocalizableString::new("en".into(),"US".into(),name.into())]));
        };
        match self.kind{
            Kind::None|Kind::Srgb=>Ok(ColorProfile::new_srgb()),
            Kind::P3=>Ok(ColorProfile::new_display_p3()),
            Kind::Adobe=>Ok(ColorProfile::new_adobe_rgb()),
            Kind::Rec2020=>Ok(ColorProfile::new_bt2020()),
            Kind::Rec709=>{
                let mut p=ColorProfile::new_srgb();
                let trc=ColorProfile::new_bt2020();
                p.red_trc=trc.red_trc;p.green_trc=trc.green_trc;p.blue_trc=trc.blue_trc;
                tagged(&mut p,"Rec.709");Ok(p)
            }
            Kind::ColorMatch=>{
                // D50 XYZ colorants, encodings use gamma 1.8.
                let mut p=ColorProfile::new_pro_photo_rgb();
                p.red_colorant=Xyzd::new(0.5093439,0.2748840,0.0242545);
                p.green_colorant=Xyzd::new(0.3209071,0.6581315,0.1087821);
                p.blue_colorant=Xyzd::new(0.1339691,0.0669845,0.6921735);
                tagged(&mut p,"ColorMatch compatible RGB");Ok(p)
            }
            Kind::Custom|Kind::Print=>{
                let data=self.data.as_deref().ok_or(INVALID)?;
                if inspect(data)?!=self.kind{return Err(INVALID.into())}
                let p=ColorProfile::new_from_slice(data).map_err(|e|format!("{INVALID}（{e}）"))?;
                if p.color_space!=if self.kind==Kind::Print{DataColorSpace::Cmyk}else{DataColorSpace::Rgb}{return Err(INVALID.into())}
                Ok(p)
            }
            Kind::Coated=>Err("合成预估不包含印刷设备的 ICC 数据".into()),
        }
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub struct Spot{pub x:u32,pub y:u32,pub size:u32}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings{
    pub version:u8,
    pub assigned:Profile,
    pub embed:bool,
    pub target:Profile,
    pub intent:u8,
    pub compensate:bool,
    pub paper:bool,
    pub ink:bool,
    pub warning:[u8;3],
    pub strength:u8,
    pub samples:Vec<Spot>,
}
impl Default for Settings{
    fn default()->Self{
        Self{version:1,assigned:Profile::builtin(Kind::None),embed:true,target:Profile::builtin(Kind::Coated),intent:1,
            compensate:true,paper:false,ink:false,warning:[228,38,120],strength:82,samples:vec![]}
    }
}
fn old_choice(doc:&Document,v:&serde_json::Value)->Result<Option<Profile>,String>{
    let Some(id)=v["id"].as_str()else{return Ok(None)};
    let k=match id{
        "sRGB-v4"=>Kind::Srgb,"DisplayP3-v4"=>Kind::P3,"AdobeCompat-v4"=>Kind::Adobe,
        "Rec709-v4"=>Kind::Rec709,"Rec2020-v4"=>Kind::Rec2020,"ColorMatchCompat-v4"=>Kind::ColorMatch,
        "icc"=>{
            let id=v["attachment"].as_u64().ok_or(INVALID)?;
            let data=doc.assets.get(&format!("mds1.asset.{id}")).ok_or(INVALID)?;
            return Profile::import(data.clone(),v["name"].as_str().unwrap_or("原稿 ICC")).map(Some)
        }
        _=>return Ok(None),
    };
    Ok(Some(Profile::builtin(k)))
}
impl Settings{
    pub fn read(doc:&Document)->Result<Self,String>{
        let mut s=if let Some(t)=doc.metadata.get(SETTINGS){
            if t.len()>64<<10{return Err(INVALID.into())}
            let mut cfg:Self=serde_json::from_str(t).map_err(|_|INVALID)?;
            for (p,key) in [(&mut cfg.assigned,ASSIGNED),(&mut cfg.target,TARGET)]{
                if p.kind.external(){
                    let raw=doc.assets.get(key).cloned().ok_or(INVALID)?;
                    if inspect(&raw)?!=p.kind{return Err(INVALID.into())}
                    p.data=Some(raw)
                }
            }
            cfg
        }else{
            let mut cfg=Self::default();
            if let Some(t)=doc.metadata.get(LEGACY)&&t.len()<=8<<20&&t.contains("colorManagement")
                &&let Ok(v)=serde_json::from_str::<serde_json::Value>(t)&&let Some(opts)=v.pointer("/extra/colorManagement"){
                if let Some(p)=old_choice(doc,&opts["assigned"])?{cfg.assigned=p}
                cfg.embed=opts["embed"].as_bool().unwrap_or(true);
                let proof=&opts["proof"];
                if let Some(p)=old_choice(doc,&proof["target"])?{cfg.target=p}
                cfg.intent=proof["intent"].as_u64().filter(|n|*n<4).unwrap_or(1) as u8;
                cfg.compensate=proof["bpc"].as_bool().unwrap_or(true);
                cfg.paper=proof["paper"].as_bool().unwrap_or(false);
                cfg.ink=proof["blackInk"].as_bool().unwrap_or(false);
                cfg.strength=proof["strength"].as_u64().unwrap_or(82).min(100) as u8;
                if let Some(s)=proof["warning"].as_str().and_then(|s|s.strip_prefix('#')).filter(|s|s.len()==6)
                    &&let Ok(n)=u32::from_str_radix(s,16){cfg.warning=[(n>>16) as u8,(n>>8) as u8,n as u8]}
                if let Some(points)=opts["samples"].as_array(){
                    for p in points.iter().take(10){
                        let (Some(x),Some(y))=(p["x"].as_f64(),p["y"].as_f64())else{continue};
                        let size=p["size"].as_u64().unwrap_or(1).min(101) as u32;
                        let pixel=|u:f64,n:u32|((u.clamp(0.,1.)*n as f64).floor() as u32).min(n.saturating_sub(1));
                        cfg.samples.push(Spot{x:pixel(x,doc.width),y:pixel(y,doc.height),size:if SIZES.contains(&size){size}else{1}})
                    }
                }
            }
            if let Some(b)=doc.assets.get(ASSIGNED){cfg.assigned=Profile::import(b.clone(),"原稿 ICC")?}
            if let Some(b)=doc.assets.get(TARGET){cfg.target=Profile::import(b.clone(),"校样 ICC")?}
            cfg
        };
        s.validate()?;
        s.samples.retain(|p|p.x<doc.width&&p.y<doc.height);
        Ok(s)
    }
    pub fn validate(&self)->Result<(),String>{
        if self.version!=1||self.assigned.kind.print()||self.target.kind==Kind::None||self.intent>3||self.strength>100||self.samples.len()>10
          ||self.samples.iter().any(|s|!SIZES.contains(&s.size))||[&self.assigned,&self.target].iter().any(|p|p.name.len()>4096||p.kind.external()&&p.data.is_none()){
            return Err(INVALID.into())
        }
        Ok(())
    }
    pub fn apply(&self,d:&mut Document)->Result<(),String>{
        self.validate()?;
        let packed=serde_json::to_string(self).map_err(|e|e.to_string())?;
        let source=if self.assigned.kind==Kind::None{None}else{Some(self.assigned.bytes()?)};
        let proof=if self.target.kind==Kind::Coated{None}else{Some(self.target.bytes()?)};
        for (key,bytes) in [(ASSIGNED,source),(TARGET,proof)]{
            if let Some(v)=bytes{d.assets.insert(key.into(),v);}else{d.assets.remove(key);}
        }
        d.metadata.insert(SETTINGS.into(),packed.into());
        Ok(())
    }
}
#[cfg(test)]
mod tests;
