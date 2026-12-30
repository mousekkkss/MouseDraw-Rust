use super::*;

fn caption(p:&Params,negative:bool)->Value{
    let chars:Vec<Value>=p.characters.iter().filter(|c|!c.prompt.trim().is_empty()).map(|c|json!({
        "char_caption":if negative{&c.negative}else{&c.prompt},"centers":[{"x":c.x,"y":c.y}]
    })).collect();
    let coordinates=p.use_coords&&!chars.is_empty();
    let base=if negative{&p.negative}else{&p.prompt};
    json!({"caption":{"base_caption":base,"char_captions":chars},"use_order":true,"use_coords":coordinates,"legacy_uc":false})
}
fn body(plan:&Plan,input:&Input)->Result<Value>{
    let p=&plan.params;
    let old=is_v3(&p.model);let latest=is_v5(&p.model);
    let mut args=json!({
        "width":p.width,"height":p.height,"steps":p.steps,"scale":p.scale,
        "params_version":if latest{4}else{3},
        "n_samples":1,"seed":plan.seed,"sampler":p.sampler,
        "noise_schedule":if latest{"karras"}else{&p.schedule},
        "cfg_rescale":p.rescale,"negative_prompt":p.negative,
        "qualityToggle":false,"ucPreset":0,"dynamic_thresholding":old&&p.decrisper,
        "legacy":false,"legacy_v3_extend":false,"add_original_image":true,
        "deliberate_euler_ancestral_bug":false,"prefer_brownian":true,"image_format":"png"
    });
    if old{
        args["sm"]=json!(p.smea);
        args["sm_dyn"]=json!(p.smea&&p.dynamic);
    }else{
        args["v4_prompt"]=caption(p,false);
        args["v4_negative_prompt"]=caption(p,true);
        if latest&&p.transparent{
            args["straight_alpha"]=json!(true);args["tag_hint_transparent_background"]=json!(true);
        }
    }
    if p.variety{args["skip_cfg_above_sigma"]=json!(19);}
    let mut model=p.model.clone();
    let action=match p.mode{Mode::Text=>"generate",Mode::Inpaint=>"infill",_=>"img2img"};
    if p.mode!=Mode::Text{
        let src=input.image.as_deref().ok_or("请先指定生成底图")?;
        args["image"]=Value::String(B64.encode(src));
        args["noise"]=json!(p.noise);
        args["strength"]=json!(p.strength);
        args["extra_noise_seed"]=json!(plan.noise_seed);
        args["color_correct"]=json!(p.color_correct);
        if p.mode==Mode::Inpaint{
            let mask=input.mask.as_deref().ok_or("请先添加蒙版")?;
            args["mask"]=Value::String(B64.encode(mask));
            args["add_original_image"]=json!(p.original);
            args["img2img"]=json!({"noise":p.noise,"strength":p.strength,
                "extra_noise_seed":plan.noise_seed,"color_correct":p.color_correct});
            model=format!("{}-inpainting",model.trim_end_matches("-preview"));
        }
    }
    let mut payload=json!({"input":p.prompt,"action":action,"model":model});
    payload["parameters"]=args;
    Ok(payload)
}
fn attach(args:&mut Value,p:&Params,refs:&[Reference],images:Vec<Value>){
    if refs.is_empty(){return;}
    let strengths=Value::Array(refs.iter().map(|r|json!(r.strength)).collect());
    if refs[0].vibe{
        args["reference_image_multiple"]=Value::Array(images);
        args["reference_information_extracted_multiple"]=Value::Array(refs.iter().map(|r|json!(r.fidelity)).collect());
        args["reference_strength_multiple"]=strengths;
        return;
    }
    let latest=is_v5(&p.model);
    args["director_reference_images"]=Value::Array(images);
    args["director_reference_strength_values"]=strengths;
    args["director_reference_descriptions"]=Value::Array(refs.iter().map(|r|json!({
        "caption":{"base_caption":r.kind,"char_captions":[]},"use_coords":false,"use_order":true
    })).collect());
    args["director_reference_information_extracted"]=Value::Array(vec![json!(1);refs.len()]);
    args["director_reference_secondary_strength_values"]=Value::Array(refs.iter()
        .map(|r|json!(if latest{0.}else{1.-r.fidelity})).collect());
}
fn transfer(v:&[u8])->Result<()>{
    if v.is_empty()||v.len()>4*MIB||v.iter().find(|c|!c.is_ascii_whitespace()).is_none_or(|c|matches!(c,b'{'|b'['|b'<')){
        return Err("参考图编码未成功，未提交生成任务".into());
    }
    Ok(())
}
pub(super) fn run(client:&mut dyn Exchange,plan:&Plan,input:&Input,refs:&[Reference],cache:&mut Encodings,
    progress:&Progress,budget:usize,ctx:&Context)->Result<Bytes>{
    progress.update(Step::Preparing);
    ctx.checkpoint()?;
    let p=&plan.params;
    preflight(p)?;
    input.check(p)?;
    check_references(p,refs)?;
    let reserved=input.image.as_ref().map_or(0,|v|v.len())+input.mask.as_ref().map_or(0,|v|v.len());
    let mut size=reserved.div_ceil(3)*4+16_384+p.prompt.len()*2+p.negative.len()*2;
    if size>MAX_BODY||size*3>budget{return Err(BUDGET.into());}
    let mut prepared=vec![];
    // Resolve *all* local files before performing a potentially chargeable
    // encoding. Failed local validation must not partially submit a job.
    let mut footprint=0usize;
    for r in refs{
        ctx.checkpoint()?;
        let vibe=r.vibe&&!is_v3(&p.model);
        let key=vibe.then(||r.fingerprint(&p.model));
        if let Some(hit)=key.as_ref().and_then(|k|cache.lookup(k)){
            size+=hit.len().div_ceil(3)*4;
            prepared.push((None,hit.clone()));continue;
        }
        let bytes=reference(&r.data,!r.vibe,budget.saturating_sub(footprint),ctx)?;
        footprint+=bytes.len();
        size+=(if vibe{4*MIB}else{bytes.len()}).div_ceil(3)*4;
        prepared.push((key,bytes));
    }
    if size>MAX_BODY||size*2+footprint>budget{return Err("参考内容过大，未上传图片，请减少参考图".into());}
    let mut images=Vec::with_capacity(prepared.len());
    for ((key,bytes),r)in prepared.into_iter().zip(refs){
        ctx.checkpoint()?;
        if let Some(key)=key{
            progress.update(Step::Encoding);
            let encoded=if let Some(cached)=cache.lookup(&key){cached.clone()}else{
                let payload=json!({"image":B64.encode(&bytes),"model":p.model,"information_extracted":r.fidelity});
                let data=client.exchange(Call::novel(NovelRoute::Encode,Some(payload))?,ctx)?;
                transfer(&data)?;
                let data:Bytes=data.into();
                cache.add(key,data.clone());
                data
            };
            images.push(Value::String(B64.encode(&encoded)));
        }else{images.push(Value::String(B64.encode(bytes)));}
    }
    let mut request=body(plan,input)?;
    attach(&mut request["parameters"],p,refs,images);
    let call=Call::novel(NovelRoute::Image,Some(request))?.bounded(budget/2);
    ctx.checkpoint()?;
    progress.update(Step::Submitting);
    let reply=client.exchange(call,ctx)?;
    progress.update(Step::Reading);
    response_image(reply,budget,ctx)
}
pub fn upscale(token:&Token,data:&[u8],model:&str,budget:usize,ctx:&Context)->Result<Bytes>{
    let info=mousedraw_refine::image_info_with_context(data,ctx)?;
    if estimate_upscale(info.size).is_none()||!MODELS.iter().any(|v|v.0==model){
        return Err("放大前请检查模型与输入像素范围".into());
    }
    let clean=verified(data,budget,ctx)?;
    if clean.len()>budget/4{return Err(BUDGET.into());}
    let mut client=Connector::novel(token)?;
    let request=Call::novel(NovelRoute::Upscale,Some(json!({"image":B64.encode(clean),"model":model})))?.bounded(budget/2);
    let result=client.exchange(request,ctx)?;
    response_image(result,budget,ctx)
}

#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::{Depth,Document,Selection};
    use std::sync::mpsc;
    use mousedraw_workset::{Scheduler,Priority};

    const LIMIT:usize=96*MIB;
    #[derive(Default)]
    struct Fake{
        calls:Vec<(NovelRoute,Value)>,reply:Vec<u8>,busy:bool,bad_vibe:bool,
    }
    impl Exchange for Fake{
        fn exchange(&mut self,call:Call,_:&Context)->Result<Vec<u8>>{
            let data=serde_json::from_slice(call.body.as_ref().unwrap()).unwrap();
            self.calls.push((call.route,data));
            if self.busy{return Err("429".into());}
            match call.route{
                NovelRoute::Encode=>Ok(if self.bad_vibe{b"{\"error\":true}".to_vec()}else{vec![7,8,9]}),
                NovelRoute::Image=>Ok(self.reply.clone()),
                _=>panic!("unexpected request")
            }
        }
    }
    fn prepare_test(mode:Mode,model:&str)->(Plan,Input,Fake){
        let mut d=Document::new(64,64,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(9,7,64)[0]=[1234,65535,32767,65535];
        d.selection=Some(Selection::rectangle([64;2],[8,7],[32,39]));
        let p=Params{mode,width:64,height:64,seed:"77".into(),prompt:"harbour".into(),
            model:model.into(),negative:"fog".into(),..Params::default()};
        let plan=Plan::build(&p,[64;2],selection_bounds(&d),None,0).unwrap();
        let ctx=Context::standalone();
        let img=snapshot(&d,&p,LIMIT,&ctx).unwrap().png(Depth::Eight,LIMIT,&ctx).unwrap();
        let input=prepare(&plan,&d,LIMIT,&ctx).unwrap();
        (plan,input,Fake{reply:img.to_vec(),..Default::default()})
    }
    #[test]
    fn confirmed_mode_sets_a_single_explicit_action_and_never_carries_account_fields(){
        let ctx=Context::standalone();
        let mut stored=Encodings::default();
        let progress=Progress::default();
        for model in ["nai-diffusion-3","nai-diffusion-4-5-full","nai-diffusion-5-full"]{
            for (mode,action) in [(Mode::Text,"generate"),(Mode::Image,"img2img"),(Mode::Inpaint,"infill")]{
                let (mut plan,input,mut mock)=prepare_test(mode,model);
                if !is_v3(model){
                    plan.params.characters.push(Character{prompt:"blue".into(),negative:"yellow".into(),x:0.3,y:0.7});
                    plan.params.use_coords=true;
                }
                let result=run(&mut mock,&plan,&input,&[],&mut stored,&progress,LIMIT,&ctx).unwrap();
                assert_eq!(mousedraw_refine::image_info(&result).unwrap().size,[64;2]);
                assert_eq!(progress.step(),Step::Reading);
                assert_eq!(mock.calls.len(),1);
                let (route,v)=&mock.calls[0];assert_eq!(*route,NovelRoute::Image);
                assert_eq!(v["action"],action);
                assert_eq!(v["input"],"harbour");
                let args=&v["parameters"];
                assert_eq!(args["n_samples"],1);assert_eq!(args["seed"],77);
                assert_eq!(args["image"].is_string(),mode!=Mode::Text);
                assert_eq!(args["mask"].is_string(),mode==Mode::Inpaint);
                if !is_v3(model){
                    assert_eq!(args["v4_prompt"]["use_coords"],true);
                    assert_eq!(args["v4_negative_prompt"]["caption"]["char_captions"][0]["char_caption"],"yellow");
                }else{assert!(args.get("v4_prompt").is_none());}
                for field in ["token","authorization","accessToken","rat","history","sourceIds","queue"]{
                    assert!(args.get(field).is_none()&&v.get(field).is_none());
                }
            }
        }
    }
    #[test]
    fn invalid_local_preparation_never_submits_and_a_busy_service_gets_no_retry(){
        let ctx=Context::standalone();let mut stored=Encodings::default();
        let progress=Progress::default();
        let (plan,input,mut mock)=prepare_test(Mode::Image,MODELS[0].0);
        let mut r=Reference::new("a".into(),mock.reply.clone().into());r.vibe=true;
        let mut invalid=r.clone();invalid.data=Arc::from(&b"broken"[..]);
        assert!(run(&mut mock,&plan,&input,&[r.clone(),invalid],&mut stored,&progress,LIMIT,&ctx).is_err());
        assert!(run(&mut mock,&plan,&Input::default(),&[],&mut stored,&progress,LIMIT,&ctx).is_err());
        assert!(run(&mut mock,&plan,&input,&[],&mut stored,&progress,48,&ctx).is_err());
        assert!(mock.calls.is_empty());
        mock.busy=true;
        assert_eq!(run(&mut mock,&plan,&input,&[],&mut stored,&progress,LIMIT,&ctx).unwrap_err(),"429");
        assert_eq!(mock.calls.len(),1);
        mock.busy=false;mock.bad_vibe=true;
        assert!(run(&mut mock,&plan,&input,&[r],&mut stored,&progress,LIMIT,&ctx).is_err());
        assert_eq!(mock.calls.len(),2);
        assert_eq!(mock.calls.last().unwrap().0,NovelRoute::Encode);
    }
    #[test]
    fn reference_cache_is_scoped_to_model_pixels_and_extraction_accuracy(){
        let ctx=Context::standalone();let mut stored=Encodings::default();
        let progress=Progress::default();let (plan,input,mut mock)=prepare_test(Mode::Text,MODELS[0].0);
        let mut r=Reference::new("a".into(),mock.reply.clone().into());r.vibe=true;
        let refs=[r.clone(),r.clone()];
        assert_eq!(estimate([(&plan,&refs[..])],None,&stored).unwrap().encodings,2);
        run(&mut mock,&plan,&input,&refs,&mut stored,&progress,LIMIT,&ctx).unwrap();
        assert_eq!(mock.calls.len(),2);
        assert!(stored.contains(&plan.params.model,&r));
        assert!(!stored.contains(MODELS[1].0,&r));
        assert_eq!(estimate([(&plan,&refs[..])],None,&stored).unwrap().encodings,0);
        r.strength=0.2;
        run(&mut mock,&plan,&input,std::slice::from_ref(&r),&mut stored,&progress,LIMIT,&ctx).unwrap();
        assert_eq!(mock.calls.len(),3);
        r.fidelity=0.3;
        assert!(!stored.contains(&plan.params.model,&r));
        stored.clear();
        assert!(!stored.contains(&plan.params.model,&refs[0]));
    }
    #[test]
    fn cancelling_a_preparation_does_not_submit_a_late_job(){
        let pool=Scheduler::new(1,4,LIMIT).unwrap();
        let (started,ready)=mpsc::channel();
        let (resume,go)=mpsc::channel();
        let (return_count,count)=mpsc::channel();
        let (plan,input,mut mock)=prepare_test(Mode::Text,MODELS[0].0);
        let ticket=pool.submit(Priority::Background,LIMIT,move|ctx|{
            started.send(()).unwrap();go.recv().unwrap();
            let out=run(&mut mock,&plan,&input,&[],&mut Encodings::default(),&Progress::default(),LIMIT,ctx);
            return_count.send(mock.calls.len()).unwrap();
            out
        }).unwrap();
        ready.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        ticket.cancel();resume.send(()).unwrap();
        assert!(ticket.join().is_err());
        assert_eq!(count.recv_timeout(std::time::Duration::from_secs(5)).unwrap(),0);
    }
}
