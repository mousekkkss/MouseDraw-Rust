use crate::{Flow,Result,STALE,Settings,flow};
use serde::{Deserialize,Serialize};
mod scan;
pub(crate) use scan::{Names,collect};

/// Contains only bounded picker fields. Paths for local previews and workflow
/// nodes belong to the private snapshot and never cross the public API.
#[derive(Clone,PartialEq,Eq,Serialize,Deserialize,Default)]
#[serde(rename_all="camelCase",default)]
pub struct Entry{
    pub id:String,
    pub kind:String,
    pub name:String,
    pub alias:String,
    #[serde(rename="type")]
    pub group:String,
    pub family:String,
    pub reason:String,
    pub slot:String,
    pub source:String,
    pub model_name:String,
    pub version:String,
    pub author:String,
    pub base:String,
    pub branch:String,
    pub model_type:String,
    pub words:Vec<String>,
    pub supported:Vec<String>,
    pub bytes:u64,
    pub added:u64,
    pub preview:bool,
    pub on_demand:bool,
}
#[derive(Clone,PartialEq,Eq,Serialize,Deserialize,Default)]
pub struct Template{
    pub id:String,
    pub model:String,
    pub clip:String,
    pub vae:String,
}
#[derive(Clone,PartialEq,Eq,Serialize,Deserialize,Default)]
pub struct Catalog{
    pub token:String,
    pub port:u16,
    pub current:bool,
    pub items:Vec<Entry>,
    pub flows:Vec<Template>,
}
fn fits(f:&Flow,item:&Entry)->bool{
    if !item.reason.is_empty()||f.group!=item.group{return false}
    match item.kind.as_str(){
        "model"|"lora"=>{
            !f.ip || (item.kind=="lora"&&item.family=="SDXL")
                || item.family==if f.id=="noobai-ipadapter"{"NoobAI"}else{"Illustrious"}
        }
        "clip"|"vae"=>f.group!="xl",
        _=>false,
    }
}
pub fn compatible(id:&str,item:&Entry)->bool{
    flow(id).is_some_and(|f|fits(f,item))
}

impl Catalog{
    pub fn template(&self,id:&str)->Option<&Template>{
        self.flows.iter().find(|f|f.id==id)
    }
    pub fn check(&self,s:&Settings)->Result<()>{
        self.resolve(s).map(drop)
    }
    pub(crate) fn resolve(&self,s:&Settings)->Result<Settings>{
        s.check()?;
        let f=flow(&s.flow).ok_or(STALE)?;
        let t=self.template(f.id).ok_or(STALE)?;
        // Some installed encoder/decoder defaults have no architecture tags.
        // They are usable in their own template, never as arbitrary overrides.
        let pick=|kind:&str,id:&str,default:&str|->Result<String>{
            let name=if id.is_empty(){default}else{id};
            if !crate::settings::valid_id(name){return Err(STALE.into())}
            match self.items.iter().find(|e|e.kind==kind&&e.id==name){
                Some(e) if fits(f,e)=>Ok(name.into()),
                Some(e) if name==default&&matches!(kind,"clip"|"vae")
                    &&e.group=="other"&&(e.base.is_empty()||e.base.eq_ignore_ascii_case("unknown"))=>Ok(name.into()),
                None if name==default&&kind!="lora"=>Ok(name.into()),
                _=>Err("选择的模型或 LoRA 不可用，请刷新目录并检查兼容性".into()),
            }
        };
        let mut resolved=s.clone();
        resolved.model=pick("model",&s.model,&t.model)?;
        resolved.loras.retain(|l|l.enabled&&l.weight!=0.);
        for l in &resolved.loras{pick("lora",&l.id,"")?;}
        if f.group=="xl"{
            resolved.clip.clear();
            resolved.vae.clear();
        }else{
            let mut clip=s.clip.as_str();
            if f.group=="qwen"&&clip.is_empty()
                &&resolved.loras.iter().any(|l|l.id.to_ascii_lowercase().contains("fusal-qwen-image-2.1-"))
                &&let Some(e)=self.items.iter().find(|e|e.kind=="clip"&&fits(f,e)&&e.id.to_ascii_lowercase().contains("heretic-1.3")){
                clip=&e.id;
            }
            resolved.clip=pick("clip",clip,&t.clip)?;
            resolved.vae=pick("vae",&s.vae,&t.vae)?;
        }
        Ok(resolved)
    }
}
