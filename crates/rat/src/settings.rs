use crate::Result;
use serde::{Deserialize,Serialize};
use std::collections::HashSet;

pub const SAMPLERS:&[&str]=&[
    "euler_ancestral","euler","er_sde","dpmpp_2m","dpmpp_sde","dpmpp_2m_sde_gpu"
];
pub const SCHEDULERS:&[&str]=&["simple","normal","karras","exponential","sgm_uniform","beta"];

#[derive(Clone,Copy,PartialEq)]
pub struct Flow{
    pub id:&'static str,
    pub name:&'static str,
    pub short:&'static str,
    pub group:&'static str,
    pub hint:&'static str,
    pub sampler:&'static str,
    pub scheduler:&'static str,
    pub steps:u32,
    pub cfg:f32,
    pub ip:bool,
    pub requires:bool,
    pub sheet:bool,
}

impl Flow{
    pub(crate) fn file(&self)->&'static str{
        match self.id{
            "easy-use"=>"Easy%20Use%20Workflow",
            "anima-basic-v5"=>"AnimaBasicV5",
            id=>id,
        }
    }
}
const XL:Flow=Flow{
    id:"easy-use",name:"SDXL · 插画",short:"SDXL",group:"xl",
    hint:"支持文字、图像和蒙版重绘。",sampler:"euler_ancestral",scheduler:"simple",
    steps:20,cfg:6.,ip:false,requires:false,sheet:false,
};
const QWEN:Flow=Flow{
    id:"qwen21-t2i-edit",name:"Qwen 2.1 · 生成与编辑",short:"Qwen 编辑",group:"qwen",
    hint:"可用自然语言说明改动，裁片和参考图共用四个图像槽。",sampler:"euler",cfg:1.,..XL
};
pub const FLOWS:&[Flow]=&[
    XL,
    Flow{id:"anima-basic-v5",name:"Anima Basic V5",short:"Anima",group:"anima",
        hint:"分别选择兼容的 Anima 模型、文本编码器和 VAE。",steps:30,cfg:4.,sampler:"er_sde",..XL},
    Flow{id:"illustrious-ipadapter",name:"Illustrious · IP-Adapter",short:"Illustrious IP",
        hint:"按一张图匹配风格。未指定参考图时使用裁片。",ip:true,..XL},
    Flow{id:"noobai-ipadapter",name:"NoobAI · IP-Adapter",short:"NoobAI IP",
        hint:"按一张图匹配风格。v-pred 模型自动切换为 Euler。",ip:true,steps:30,cfg:4.5,sampler:"euler",..XL},
    QWEN,
    Flow{id:"qwen21-lonecats-fast",name:"Qwen 2.1 · Lonecats 快速",short:"Qwen 快速",
        hint:"快速生成图片或根据参考图修改。",steps:25,scheduler:"normal",..QWEN},
    Flow{id:"qwen21-everything-character",name:"Qwen 2.1 · 角色全能",short:"Qwen 角色",
        hint:"请选择角色参考图或裁片，留空提示词可采用模板。",steps:25,requires:true,..QWEN},
    Flow{id:"qwen21-character-sheet",name:"Qwen 2.1 · 角色四视图",short:"Qwen 四视图",
        hint:"需提供角色图。四次采样生成不同视角，优先展示合成图。",sampler:"er_sde",requires:true,sheet:true,..QWEN},
];
pub fn flow(id:&str)->Option<&'static Flow>{
    FLOWS.iter().find(|v|v.id==id)
}

#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Lora{
    pub id:String,
    pub weight:f32,
    pub enabled:bool,
}
impl Default for Lora{
    fn default()->Self{Self{id:String::new(),weight:1.,enabled:true}}
}

#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(from="Imported",rename_all="camelCase")]
pub struct Settings{
    pub flow:String,
    pub model:String,
    pub clip:String,
    pub vae:String,
    pub sampler:String,
    pub scheduler:String,
    pub steps:u32,
    pub cfg:f32,
    pub ref_weight:f32,
    pub use_refs:bool,
    pub loras:Vec<Lora>,
}

// Earlier candidates often stored only deviations from a workflow preset.
// Fill omissions using that workflow, while keeping an unknown ID invalid.
#[derive(Deserialize,Default)]
#[serde(default,rename_all="camelCase")]
struct Imported{
    flow:Option<String>,
    model:String,
    clip:String,
    vae:String,
    sampler:Option<String>,
    scheduler:Option<String>,
    steps:Option<u32>,
    cfg:Option<f32>,
    ref_weight:Option<f32>,
    use_refs:Option<bool>,
    #[serde(deserialize_with="bounded_loras")]
    loras:Vec<Lora>,
}
fn bounded_loras<'de,D:serde::Deserializer<'de>>(d:D)->std::result::Result<Vec<Lora>,D::Error>{
    struct Rows;
    impl<'de> serde::de::Visitor<'de> for Rows{
        type Value=Vec<Lora>;
        fn expecting(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{f.write_str("最多 8 个 LoRA")}
        fn visit_seq<A:serde::de::SeqAccess<'de>>(self,mut seq:A)->std::result::Result<Self::Value,A::Error>{
            let mut rows=Vec::new();
            while let Some(item)=seq.next_element::<Lora>()?{
                if rows.len()==8{return Err(serde::de::Error::custom("LoRA 列表过长"))}
                rows.push(item);
            }
            Ok(rows)
        }
    }
    d.deserialize_seq(Rows)
}
impl From<Imported> for Settings{
    fn from(v:Imported)->Self{
        let id=v.flow.unwrap_or_else(||XL.id.into());
        let preset=Self::for_flow(&id);
        Self{
            flow:id,model:v.model,clip:v.clip,vae:v.vae,loras:v.loras,
            sampler:v.sampler.unwrap_or(preset.sampler),scheduler:v.scheduler.unwrap_or(preset.scheduler),
            steps:v.steps.unwrap_or(preset.steps),cfg:v.cfg.unwrap_or(preset.cfg),
            ref_weight:v.ref_weight.unwrap_or(preset.ref_weight),use_refs:v.use_refs.unwrap_or(preset.use_refs),
        }
    }
}

pub(crate) fn valid_id(s:&str)->bool{
    !s.is_empty() && s.len()<=1680 && s.encode_utf16().count()<=420
        && !s.chars().any(|c|c.is_control()||matches!(c,'\\'|':'|'#'|'?'|'%'|'*'|'"'|'<'|'>'|'|'))
        && s.split('/').all(|part|!part.is_empty() && part==part.trim() && !part.ends_with('.'))
}
pub(crate) fn valid_prompt(s:&str)->bool{
    s.len()<=64_000 && s.encode_utf16().count()<=16_000 && !s.contains('\0')
}

impl Default for Settings{
    fn default()->Self{Self::for_flow(XL.id)}
}

#[derive(Clone,Copy,PartialEq,Eq)]
pub struct Estimate{
    pub samples:u32,
    /// Total steps for all sampling branches.
    pub steps:u32,
    pub max_images:u32,
    pub warning:&'static str,
}
impl Settings{
    pub fn for_flow(id:&str)->Self{
        let f=flow(id).unwrap_or(&XL);
        Self{flow:f.id.into(),model:String::new(),clip:String::new(),vae:String::new(),
            steps:f.steps,cfg:f.cfg,sampler:f.sampler.into(),scheduler:f.scheduler.into(),
            ref_weight:0.7,use_refs:f.ip,loras:Vec::new()}
    }
    pub fn check(&self)->Result<()>{
        let f=flow(&self.flow).ok_or("静态图片工作流不可用")?;
        if !(1..=100).contains(&self.steps)||!(0.0..=30.).contains(&self.cfg)
            ||!(0.0..=2.).contains(&self.ref_weight)||!SAMPLERS.contains(&self.sampler.as_str())
            ||!SCHEDULERS.contains(&self.scheduler.as_str()){
            return Err("请检查采样器、调度、步数和引导参数".into())
        }
        if [&self.model,&self.clip,&self.vae].into_iter().any(|id|!id.is_empty()&&!valid_id(id)){
            return Err("模型、编码器或 VAE 标识有误".into())
        }
        if self.loras.len()>8{return Err("同一次生成最多使用 8 个 LoRA".into())}
        let range=if f.group=="qwen"{-4.0..=4.0}else{0.0..=2.0};
        let mut seen=HashSet::new();
        if self.loras.iter().any(|l|!valid_id(&l.id)||!range.contains(&l.weight)||!seen.insert(l.id.to_lowercase())){
            return Err("请检查 LoRA 名称、重复项和权重范围".into())
        }
        Ok(())
    }

    pub fn preflight(&self,width:u32,height:u32,mode:&str,prompt:&str)->Result<()>{
        self.check()?;
        let f=flow(&self.flow).ok_or("请选择工作流")?;
        if !matches!(mode,"text"|"image"|"inpaint")||!valid_prompt(prompt){
            return Err("请检查生成模式和提示词长度".into())
        }
        if [width,height].into_iter().any(|v|!(64..=4096).contains(&v)||!v.is_multiple_of(8)){
            return Err("Rat 图像宽高需在 64 到 4096 之间且为 8 的倍数".into())
        }
        if f.group=="qwen"&&[width,height].into_iter().any(|v|v<256||!v.is_multiple_of(32)){
            return Err("Qwen 2.1 的宽高至少 256，且为 32 的倍数".into())
        }
        if f.sheet&&width.max(height)>2048{return Err("四视图单幅长边最多 2048 像素".into())}
        if (f.ip||f.requires)&&mode=="text"&&!self.use_refs{
            return Err("此工作流需要裁片或参考图，请开启参考图或切换模式".into())
        }
        Ok(())
    }
    pub fn reference_limit(&self,mode:&str)->usize{
        let Some(f)=flow(&self.flow) else{return 0};
        if !self.use_refs||!matches!(mode,"text"|"image"|"inpaint"){0}
        else if f.ip{1}
        else if f.group=="qwen"{if mode=="text"{4}else{3}}
        else{0}
    }
    pub fn estimate(&self)->Estimate{
        let sheet=flow(&self.flow).is_some_and(|f|f.sheet);
        let samples=if sheet{4}else{1};
        Estimate{samples,steps:self.steps.saturating_mul(samples),max_images:if sheet{5}else{1},
            warning:if sheet{"含四次采样，RunPod 可能按实际用量计费"}else{"RunPod 可能按实际用量计费"}}
    }
}
