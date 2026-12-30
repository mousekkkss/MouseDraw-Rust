use super::*;

fn link(id:impl ToString)->Value{json!([id.to_string(),0])}
fn put(nodes:&mut Nodes,id:impl ToString,class:&str,inputs:Value)->Value{
    let name=id.to_string();
    nodes.insert(name.clone(),json!({"class_type":class,"inputs":inputs}));
    link(name)
}
fn edit<'a>(nodes:&'a mut Nodes,id:u32,class:&str)->Result<&'a mut Nodes>{
    let n=nodes.get_mut(&id.to_string()).ok_or(BAD)?;
    if n["class_type"]!=class{return Err(BAD.into())}
    n["inputs"].as_object_mut().ok_or_else(||BAD.into())
}
fn patch(nodes:&mut Nodes,id:u32,class:&str,value:Value)->Result<()>{
    let Value::Object(fields)=value else{return Err(BAD.into())};
    edit(nodes,id,class)?.extend(fields);
    Ok(())
}
fn sampler(s:&Settings,seed:u64,denoise:f32)->Value{
    json!({"steps":s.steps,"cfg":s.cfg,"sampler_name":s.sampler,"scheduler":s.scheduler,"seed":seed,"denoise":denoise})
}

pub(super) struct Sources<'a>{
    pub source:Option<&'a str>,
    pub reference:Option<&'a str>,
    pub mask:Option<&'a str>,
}
pub(super) fn diffusion(f:&Flow,nodes:&mut Nodes,s:&mut Settings,j:&Job,images:Sources<'_>)->Result<()>{
    let xl=f.group=="xl";
    let (empty,positive,negative,load,sample,mut model,mut clip)=if xl{
        patch(nodes,4,"CheckpointLoaderSimple",json!({"ckpt_name":s.model}))?;
        (5,6,7,13,3,link(4),link(10))
    }else{
        patch(nodes,1,"UNETLoader",json!({"unet_name":s.model}))?;
        patch(nodes,19,"CLIPLoader",json!({"clip_name":s.clip}))?;
        patch(nodes,24,"VAELoader",json!({"vae_name":s.vae}))?;
        (49,45,48,53,5,link(1),link(19))
    };
    for (i,l) in s.loras.iter().enumerate(){
        let key=format!("md_style_{i}");
        model=put(nodes,&key,"LoraLoader",json!({"model":model,"clip":clip,
            "lora_name":l.id,"strength_clip":l.weight,"strength_model":l.weight}));
        clip=json!([key,1]);
    }
    for (id,text) in [(positive,&j.prompt),(negative,&j.negative)]{
        patch(nodes,id,"CLIPTextEncode",json!({"clip":clip,"text":text}))?;
    }
    patch(nodes,empty,"EmptyLatentImage",json!({"width":j.width,"height":j.height,"batch_size":1}))?;
    if !xl{
        patch(nodes,52,"CFGZeroStar",json!({"model":model}))?;
        model=link(52);
    }
    if f.ip{
        patch(nodes,17,"IPAdapterAdvanced",json!({"model":model,"weight":s.ref_weight}))?;
        patch(nodes,18,"LoadImage",json!({"image":images.reference.or(images.source).ok_or(BAD)?}))?;
        model=link(17);
    }
    nodes.remove("noobai_vpred_sampling");
    let id=s.model.to_ascii_lowercase().replace(['.','_','-',' '],"");
    if xl && (id.contains("noob")||id.contains("naixl"))&&id.contains("vpred"){
        model=put(nodes,"md_prediction","ModelSamplingDiscrete",
            json!({"model":model,"sampling":"v_prediction","zsnr":true}));
        s.sampler="euler".into();
    }
    let mut latent=if let Some(src)=images.source{
        patch(nodes,load,"LoadImage",json!({"image":src}))?;
        input(nodes,load+1,"VAEEncode")?;
        link(load+1)
    }else{
        nodes.remove(&load.to_string());
        nodes.remove(&(load+1).to_string());
        link(empty)
    };
    if let Some(mask)=images.mask{
        let pixels=put(nodes,"md_mask_source","LoadImage",json!({"image":mask}));
        let channel=put(nodes,"md_mask_channel","ImageToMask",json!({"image":pixels,"channel":"red"}));
        latent=put(nodes,"md_masked","SetLatentNoiseMask",json!({"samples":latent,"mask":channel}));
    }
    let mut p=sampler(s,j.seed.into(),if images.source.is_some(){j.strength}else{1.});
    p["model"]=model;
    p["latent_image"]=latent;
    patch(nodes,sample,"KSampler",p)
}

pub(super) fn qwen(f:&Flow,nodes:&mut Nodes,s:&Settings,j:&Job,refs:&[String])->Result<()>{
    patch(nodes,1,"UNETLoader",json!({"unet_name":s.model}))?;
    patch(nodes,2,"CLIPLoader",json!({"clip_name":s.clip}))?;
    patch(nodes,3,"VAELoader",json!({"vae_name":s.vae}))?;
    let mut model=link(1);
    for (i,l) in s.loras.iter().enumerate(){
        model=put(nodes,70+i,"LoraLoaderModelOnly",json!({"model":model,"lora_name":l.id,"strength_model":l.weight}));
    }
    patch(nodes,4,"QwenImage21Cache",json!({"model":model}))?;
    for id in 100..=104{nodes.remove(&id.to_string());}
    let mut sources=Nodes::new();
    for (i,name) in refs.iter().enumerate(){
        let mut image=put(nodes,100+i,"LoadImage",json!({"image":name}));
        if !f.sheet&&i==0{
            image=put(nodes,104,"ImageScale",json!({"image":image,"upscale_method":"lanczos",
                "width":j.width,"height":j.height,"crop":"disabled"}));
        }
        sources.insert(format!("images.image_{}",i+1),image);
    }
    let fast=f.id=="qwen21-lonecats-fast";
    if fast{
        patch(nodes,5,"ModelSamplingFlux",json!({"width":j.width,"height":j.height}))?;
        patch(nodes,7,"RandomNoise",json!({"noise_seed":j.seed}))?;
        patch(nodes,8,"CFGGuider",json!({"cfg":s.cfg}))?;
        patch(nodes,9,"KSamplerSelect",json!({"sampler_name":s.sampler}))?;
        patch(nodes,16,"BasicScheduler",json!({"steps":s.steps,"scheduler":s.scheduler,"denoise":1}))?;
    }
    for branch in 0..if f.sheet{4}else{1}{
        let id=10*(branch+1);
        let text=edit(nodes,id,"TextEncodeQwenImage21")?;
        if branch==0{
            text.retain(|k,_|!k.starts_with("images."));
            text.append(&mut sources);
        }
        let template=text.get("prompt").and_then(Value::as_str).unwrap_or("");
        let prompt=if f.sheet{
            [j.prompt.as_str(),template].into_iter().filter(|p|!p.is_empty()).collect::<Vec<_>>().join(". ")
        }else if f.id=="qwen21-everything-character"&&j.prompt.is_empty(){
            template.to_owned()
        }else{j.prompt.clone()};
        text.insert("prompt".into(),prompt.into());
        text.insert("negative_prompt".into(),j.negative.clone().into());
        let height=if f.sheet&&branch==0{j.width}else{j.height};
        patch(nodes,id+1,"Qwen21EmptyLatent",json!({"width":j.width,"height":height,"batch_size":1}))?;
        if !fast{
            patch(nodes,id+2,"KSampler",sampler(s,u64::from(j.seed)+u64::from(branch),1.))?;
        }
    }
    Ok(())
}
