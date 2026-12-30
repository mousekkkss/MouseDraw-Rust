//! Import only the known still-image parts of an installed template. Remote
//! clients select a template by ID and cannot send graph nodes or filenames.
use crate::{Catalog,Flow,Job,Result,Settings,Template,flow,media,settings::{valid_id,valid_prompt}};
use serde_json::{Map,Value,json};

mod build;
const BAD:&str="安装的 Rat 工作流结构与此版本不兼容，请刷新目录";
type Nodes=Map<String,Value>;
#[derive(PartialEq)]
pub(crate) struct Graph{
    pub template:Template,
    nodes:Nodes,
}
fn supported(class:&str)->bool{
    matches!(class,
        "KSampler"|"UNETLoader"|"CLIPLoader"|"VAELoader"|"SaveImage"|"CLIPTextEncode"
        |"EmptyLatentImage"|"VAEDecode"|"CFGZeroStar"|"LoadImage"|"VAEEncode"
        |"CheckpointLoaderSimple"|"CLIPSetLastLayer"|"LoraLoader"|"IPAdapterModelLoader"
        |"CLIPVisionLoader"|"IPAdapterAdvanced"|"ModelSamplingDiscrete"|"QwenImage21Cache"
        |"TextEncodeQwenImage21"|"Qwen21EmptyLatent"|"Qwen21CharacterSheet"|"ImageScale"
        |"ModelSamplingFlux"|"EasyCache"|"RandomNoise"|"CFGGuider"|"KSamplerSelect"
        |"DetailDaemonSamplerNode"|"BasicScheduler"|"SamplerCustomAdvanced")
}
fn allowed_key(key:&str)->bool{
    key=="noobai_vpred_sampling" || ((1..=4).contains(&key.len())&&key.bytes().all(|c|c.is_ascii_digit()))
}
fn valid_input(name:&str,val:&Value)->bool{
    if name.is_empty()||name.len()>96
        ||!name.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'.'|b'-'))
        ||["token","secret","password","cookie","authorization","api_key","apikey","url","endpoint","script","path"]
            .iter().any(|k|name.to_ascii_lowercase().contains(k)){
        return false
    }
    match val{
        Value::String(s) if matches!(name,"image"|"filename_prefix"|"ckpt_name"|"unet_name"|"clip_name"|"vae_name"|"lora_name"|"ipadapter_file"|"clip_vision_name")=>valid_id(s),
        Value::String(s)=>valid_prompt(s)&&!s.contains("://")&&!s.starts_with("//")&&!s.contains('\\')&&!s.contains("../"),
        Value::Number(n)=>match name{
            "width"|"height"=>n.as_u64().is_some_and(|v|v<=4096),
            "batch_size"=>n.as_u64()==Some(1),
            "steps"=>n.as_u64().is_some_and(|v|v<=100),
            _=>true,
        },
        Value::Bool(_)|Value::Null=>true,
        Value::Array(a)=>a.len()==2&&a[0].as_str().is_some_and(allowed_key)&&a[1].as_u64().is_some_and(|n|n<32),
        Value::Object(_)=>false,
    }
}
fn input<'a>(nodes:&'a Nodes,id:u32,class:&str)->Result<&'a Nodes>{
    let item=nodes.get(&id.to_string()).ok_or(BAD)?;
    if item["class_type"]!=class{return Err(BAD.into())}
    item["inputs"].as_object().ok_or_else(||BAD.into())
}
fn loader(nodes:&Nodes,id:u32,class:&str,key:&str)->Result<String>{
    let name=input(nodes,id,class)?.get(key).and_then(Value::as_str).filter(|s|valid_id(s)).ok_or(BAD)?;
    Ok(name.to_owned())
}

impl Graph{
    pub fn import(f:&Flow,raw:Value)->Result<Self>{
        let src=raw["input"]["workflow"].as_object().filter(|g|g.len()<=80).ok_or(BAD)?;
        let mut nodes=Nodes::new();
        let mut samples=0;
        for (id,n) in src{
            let class=n["class_type"].as_str().filter(|v|supported(v)).ok_or(BAD)?;
            let fields=n["inputs"].as_object().ok_or(BAD)?;
            if !allowed_key(id)||fields.len()>64||fields.iter().any(|(k,v)|!valid_input(k,v)){
                return Err(BAD.into())
            }
            if class=="SaveImage"&&!n["inputs"]["filename_prefix"].as_str().is_some_and(valid_id){
                return Err(BAD.into())
            }
            if matches!(class,"KSampler"|"SamplerCustomAdvanced"){samples+=1;}
            nodes.insert(id.clone(),json!({"class_type":class,"inputs":fields}));
        }
        let xl=f.group=="xl";
        let q=f.group=="qwen";
        if samples>if f.sheet{4}else{1}{return Err(BAD.into())}
        let mut template=Template{id:f.id.into(),..Default::default()};
        if xl{
            template.model=loader(&nodes,4,"CheckpointLoaderSimple","ckpt_name")?;
        }else{
            template.model=loader(&nodes,1,"UNETLoader","unet_name")?;
            template.clip=loader(&nodes,if q{2}else{19},"CLIPLoader","clip_name")?;
            template.vae=loader(&nodes,if q{3}else{24},"VAELoader","vae_name")?;
        }
        input(&nodes,if xl{9}else if q{14}else{13},"SaveImage")?;
        if f.ip{input(&nodes,17,"IPAdapterAdvanced")?;}
        if f.sheet{input(&nodes,60,"Qwen21CharacterSheet")?;}
        Ok(Self{template,nodes})
    }

    pub fn validate(&self,catalog:&Catalog,job:&Job)->Result<Settings>{
        let s=&job.settings;
        let f=flow(&s.flow).ok_or(BAD)?;
        if self.template.id!=f.id||catalog.template(f.id)!=Some(&self.template){return Err(BAD.into())}
        s.preflight(job.width,job.height,&job.mode,&job.prompt)?;
        if !valid_prompt(&job.negative)||!(0.0..=1.).contains(&job.strength){
            return Err("请检查负面提示词长度和重绘强度".into())
        }
        if (job.mode=="text")==job.image.is_some()||job.refs.len()>s.reference_limit(&job.mode)
            ||(job.mode!="inpaint"&&job.mask.is_some()){
            return Err("当前工作流的裁片、蒙版或参考图数量不匹配".into())
        }
        if job.mode=="inpaint"&&job.mask.is_none(){return Err("请选择重绘蒙版".into())}
        if (f.requires||f.ip)&&job.image.is_none()&&job.refs.is_empty(){return Err("请选择裁片或参考图".into())}
        catalog.resolve(s)
    }
    pub fn prepare(&self,catalog:&Catalog,job:&Job)->Result<(Settings,Value)>{
        let mut settings=self.validate(catalog,job)?;
        let f=flow(&settings.flow).ok_or(BAD)?;
        let mut assets=media::Assets::default();
        let source=job.image.as_ref().map(|data|assets.push("image",data)).transpose()?;
        let mut references=Vec::new();
        for (i,data) in job.refs.iter().enumerate(){
            references.push(assets.push(&format!("reference-{}",i+1),data)?);
        }
        let mut nodes=self.nodes.clone();
        nodes.retain(|_,node|node["class_type"]!="LoraLoader");
        if f.group=="qwen"{
            let refs=source.into_iter().chain(references).collect::<Vec<_>>();
            build::qwen(f,&mut nodes,&settings,job,&refs)?;
            // The local compositor applies a Qwen edit mask. Never attach it to
            // an unrelated Qwen reference slot.
        }else{
            let mask=job.mask.as_ref().map(|v|assets.push("mask",v)).transpose()?;
            build::diffusion(f,&mut nodes,&mut settings,job,build::Sources{
                source:source.as_deref(),reference:references.first().map(String::as_str),mask:mask.as_deref(),
            })?
        }
        // Even an otherwise valid installed graph may not select unrelated
        // server-side files through a dangling image loader.
        for n in nodes.values(){
            if n["class_type"]=="LoadImage"&&!assets.contains(&n["inputs"]["image"]){
                return Err(BAD.into())
            }
        }
        let mut request=Map::new();
        request.insert("workflow".into(),Value::Object(nodes));
        assets.attach(&mut request);
        Ok((settings,Value::Object(request)))
    }
}
