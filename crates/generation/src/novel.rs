//! NovelAI still-image API. A request cannot be deserialized from a project.
//! Validate locally before encoding or submitting any reference.
use super::*;
use crate::transport::{Call,Connector,NovelRoute,Exchange};
use base64::{Engine as _,engine::general_purpose::STANDARD as B64};
use mousedraw_vault::Token;
use sha2::{Sha256,Digest};
use std::collections::VecDeque;
mod credits;
mod payload;
pub use credits::{Account,Estimate,estimate,estimate_upscale,credits};
pub use payload::upscale;

pub const MODELS:[(&str,&str);8]=[
    ("nai-diffusion-4-5-full","V4.5 Full"),("nai-diffusion-4-5-curated","V4.5 Curated"),
    ("nai-diffusion-5-full","V5 Full"),("nai-diffusion-5-curated","V5 Curated"),
    ("nai-diffusion-4-full","V4 Full"),("nai-diffusion-4-curated-preview","V4 Curated"),
    ("nai-diffusion-3","V3"),("nai-diffusion-furry-3","Furry V3"),
];
pub const SAMPLERS:[(&str,&str);7]=[
    ("k_euler_ancestral","Euler Ancestral"),("k_euler","Euler"),("k_dpmpp_2m","DPM++ 2M"),
    ("k_dpmpp_2s_ancestral","DPM++ 2S Ancestral"),("k_dpmpp_sde","DPM++ SDE"),
    ("k_dpmpp_2m_sde","DPM++ 2M SDE"),("ddim_v3","DDIM"),
];
pub const SCHEDULES:[(&str,&str);4]=[
    ("karras","Karras"),("exponential","Exponential"),("native","Native"),("polyexponential","Polyexponential"),
];
pub const REF_TYPES:[(&str,&str);5]=[
    ("character","角色"),("style","风格"),("character&style","角色与风格"),
    ("costume","服装"),("character_mainoutfit","角色 · 优先同款服装")
];
pub fn is_v5(s:&str)->bool{s.starts_with("nai-diffusion-5-")}
pub fn is_v3(s:&str)->bool{matches!(s,"nai-diffusion-3"|"nai-diffusion-furry-3")}
pub fn precise_limit(model:&str)->usize{
    if is_v5(model){8}else if model.starts_with("nai-diffusion-4-5-"){4}else{0}
}
pub fn preflight(p:&Params)->Result<()>{
    p.check_bounds()?;
    if p.rat.is_some()||!MODELS.iter().any(|m|m.0==p.model){return Err("请选择支持的 NovelAI 模型".into());}
    if p.prompt.trim().is_empty(){return Err("请填写提示词".into());}
    if p.size().iter().any(|&n|!(64..=MAX_SIDE).contains(&n)||n%64!=0){return Err("宽高需为 64 的整数倍，最长边不超过 16384".into());}
    let px=p.width*p.height;
    if px>MAX_PIXELS||p.width.max(p.height)>4096&&px>FIT_LIMIT{return Err("图像过大，请按 Fit 适配分辨率".into());}
    if !(1..=50).contains(&p.steps)||!(1.0..=20.0).contains(&p.scale){return Err("步数需为 1 至 50，引导强度需为 1 至 20".into());}
    if !SAMPLERS.iter().any(|m|m.0==p.sampler)||!SCHEDULES.iter().any(|m|m.0==p.schedule){return Err("采样器或噪声计划不兼容".into());}
    if is_v5(&p.model)&&p.sampler=="ddim_v3"{return Err("V5 不支持 DDIM，请选择 Euler 或 DPM++".into());}
    if p.mode==Mode::Inpaint&&p.model=="nai-diffusion-5-curated"{return Err("重绘请选择 V5 Full 或 V4.5".into());}
    if is_v3(&p.model)&&p.characters.iter().any(|v|!v.prompt.trim().is_empty()){return Err("V3 不支持独立角色提示词".into());}
    seed(&p.seed)?;
    if p.mode!=Mode::Text{seed(&p.noise_seed)?;}
    Ok(())
}

/// Local reference. Never interpret untrusted URLs or paths from a project.
#[derive(Clone)]
pub struct Reference{
    pub id:String,pub data:Bytes,pub kind:String,pub strength:f64,pub fidelity:f64,pub vibe:bool,
}
impl Reference{
    pub fn new(id:String,data:Bytes)->Self{
        Self{id,data,kind:"character&style".into(),strength:0.6,fidelity:1.,vibe:false}
    }
    fn fingerprint(&self,model:&str)->[u8;32]{
        let mut h=Sha256::new();
        h.update(model.as_bytes());h.update([0]);h.update(self.fidelity.to_bits().to_le_bytes());h.update(&self.data);
        h.finalize().into()
    }
}
pub fn check_references(p:&Params,refs:&[Reference])->Result<()>{
    if refs.is_empty(){return Ok(());}
    let v3=is_v3(&p.model);
    let vibe=refs[0].vibe;
    if refs.iter().any(|r|r.vibe!=vibe){return Err("请分开使用精准参考和 Vibe Transfer".into());}
    if v3&&!vibe{return Err("V3 请使用 Vibe Transfer".into());}
    if !vibe&&p.mode==Mode::Inpaint{return Err("局部重绘请先移除精准参考".into());}
    let count=if vibe{if v3{4}else{16}}else{precise_limit(&p.model)};
    if refs.len()>count{return Err(format!("当前模型与参考类型最多允许 {count} 张图"));}
    let mut bytes=0usize;
    for r in refs{
        bytes=bytes.saturating_add(r.data.len());
        if bytes>MAX_BODY||r.data.is_empty(){return Err("参考图为空或总大小超过 64 MiB".into());}
        if !vibe&&!REF_TYPES.iter().take(if is_v5(&p.model){5}else{3}).any(|v|v.0==r.kind){
            return Err("当前模型不支持此类参考图".into());
        }
        if !unit(r.fidelity)||!(0.0..=if !vibe&&is_v5(&p.model){5.}else{1.}).contains(&r.strength){
            return Err("参考图强度或保真度超出范围".into());
        }
        mousedraw_refine::image_info(&r.data)?;
    }
    Ok(())
}
/// Reuse successful Vibe encodings in this session only. The account owner
/// can discard these when switching accounts or responding to memory pressure.
#[derive(Clone,Default)]
pub struct Encodings{
    entries:VecDeque<([u8;32],Bytes)>,
}
impl Encodings{
    pub fn clear(&mut self){self.entries.clear();}
    pub fn contains(&self,model:&str,r:&Reference)->bool{
        self.lookup(&r.fingerprint(model)).is_some()
    }
    fn lookup(&self,key:&[u8;32])->Option<&Bytes>{
        self.entries.iter().find(|e|&e.0==key).map(|e|&e.1)
    }
    fn add(&mut self,key:[u8;32],data:Bytes){
        self.entries.retain(|(k,_)|*k!=key);
        self.entries.push_back((key,data));
        let mut cost:usize=self.entries.iter().map(|(_,v)|v.len()).sum();
        while self.entries.len()>32||cost>16*MIB{
            if let Some((_,p))=self.entries.pop_front(){cost-=p.len();}else{break;}
        }
    }
}

/// Call only for a single job after the user has confirmed the data and
/// estimated charges. Neither a connection failure nor a 429 resubmits it.
pub fn generate(token:&Token,plan:&Plan,input:&Input,refs:&[Reference],cache:&mut Encodings,
    progress:&Progress,budget:usize,ctx:&Context)->Result<Bytes>{
    let mut client=Connector::novel(token)?;
    payload::run(&mut client,plan,input,refs,cache,progress,budget,ctx)
}
