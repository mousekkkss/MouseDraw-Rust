use super::*;
use mousedraw_refine::{Board,Candidate};
use novel::Reference;

pub fn rat_mode(mode:Mode)->&'static str{if mode==Mode::Refine{"image"}else{mode.key()}}

pub fn rat_validate(p:&Params,refs:&[Reference])->Result<rat::Estimate>{
    let s=p.rat.as_ref().ok_or("请选择 Rat Image AI 工作流")?;
    let mode=rat_mode(p.mode);
    s.preflight(p.width,p.height,mode,&p.prompt)?;
    let flow=rat::flow(&s.flow).ok_or("请重新选择 Rat 工作流")?;
    if refs.len()>s.reference_limit(mode){return Err("本工作流无法使用全部参考图，请核对参考图数量".into());}
    if (flow.ip||flow.requires)&&mode=="text"&&refs.is_empty(){return Err("此工作流需要一张参考图".into());}
    if refs.iter().any(|r|r.data.is_empty()||r.data.len()>MAX_BODY)
        ||refs.iter().map(|r|r.data.len()).sum::<usize>()>MAX_BODY{return Err("请缩小参考图".into());}
    Ok(s.estimate())
}

/// Keep the service's current catalog token outside Params. A saved project
/// must not choose a server or supply an old authorization.
pub fn rat_job(plan:&Plan,input:&Input,refs:&[Reference],token:&str,budget:usize,ctx:&Context)->Result<rat::Job>{
    let p=&plan.params;
    ctx.checkpoint()?;
    rat_validate(p,refs)?;
    input.check(p)?;
    let settings=p.rat.clone().ok_or("请选择 Rat Image AI 工作流")?;
    if token.is_empty(){return Err("请先读取本机服务目录".into());}
    let mut left=budget.checked_sub(input.bytes()).ok_or(BUDGET)?;
    let mut prepared=Vec::with_capacity(refs.len());
    for r in refs{
        let data=reference(&r.data,false,left,ctx)?;
        left=left.checked_sub(data.len()).ok_or(BUDGET)?;
        if data.len()>left{return Err(BUDGET.into());}
        prepared.push(data.to_vec());
    }
    Ok(rat::Job{
        token:token.to_owned(),settings,prompt:p.prompt.clone(),negative:p.negative.clone(),
        mode:rat_mode(p.mode).into(),width:p.width,height:p.height,seed:plan.seed,strength:p.strength as f32,
        image:input.image.as_deref().map(<[u8]>::to_vec),
        mask:input.mask.as_deref().map(<[u8]>::to_vec),refs:prepared
    })
}

pub fn rat_pictures(plan:&mut Plan,output:rat::Output,budget:usize,ctx:&Context)->Result<Vec<Bytes>>{
    let set=plan.params.rat.as_ref().ok_or("收到与当前任务不符的响应")?;
    if output.settings.flow!=set.flow||output.pictures.is_empty()||output.pictures.len()>set.estimate().max_images as usize{
        return Err("Rat 返回的图片数或工作流与本次任务不符".into());
    }
    output.settings.check()?;
    let mut left=output.pictures.iter().try_fold(budget,|n,v|n.checked_sub(v.len())).ok_or(BUDGET)?;
    let mut clean=vec![];
    for part in output.pictures{
        let bytes=verified(&part,left,ctx)?;
        left=(left+part.len()).checked_sub(bytes.len()).ok_or(BUDGET)?;
        clean.push(bytes);
    }
    plan.params.rat=Some(output.settings);
    Ok(clean)
}

/// Add a new candidate to an independent, non-destructive board. Preserve
/// the selected variant if anything has changed since the original request.
pub fn keep_candidate(board:&mut Board,plan:&Plan,data:Bytes,late:bool,elapsed_ms:u64)->Result<String>{
    let key=plan.region.as_ref().ok_or("请选择一个目标精修框")?;
    if board.size!=plan.canvas||board.count()>=mousedraw_refine::MAX_TOTAL{return Err("工作台尺寸或容量已变化".into());}
    let frame=board.boxes.iter_mut().find(|f|f.id==*key).ok_or("原精修框已删除")?;
    let area=plan.target();
    if area!=padded(frame.area,board.size,if plan.params.mode==Mode::Text{0}else{frame.overlap})?{
        return Err("精修框已移动，请从历史中重新放置".into());
    }
    let mut c=Candidate::new(data,area);
    c.params=plan.snapshot()?;
    c.extra["elapsedMs"]=json!(elapsed_ms);
    c.source=if plan.params.rat.is_some(){"rat"}else{"novelai"}.into();
    let prev=frame.remembered().map(|v|v.id.clone());
    let visible=frame.result&&prev.is_some();
    let id=c.id.clone();
    frame.push(c)?;
    if late{
        frame.selected=prev.unwrap_or_default();
        frame.result=visible;
    }
    Ok(id)
}
