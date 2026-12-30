use super::*;
use mousedraw_canvas::Tool;

pub(super) fn stroke(mut s:ActionInk,relative:bool,ctx:&Work)->Result<Step>{
    let label=match s.spec.tool{Tool::Brush=>"画笔",Tool::Eraser=>"橡皮擦",Tool::Smudge=>"涂抹"};
    let time=s.points.first().ok_or("没有可用笔迹")?.time_us;
    let mut points=Vec::with_capacity(s.points.len());
    for (i,p) in s.points.iter().enumerate(){
        if i.is_multiple_of(256){ctx.checkpoint()?;}
        let micros=p.time_us.saturating_sub(time);
        points.push(json!({"x":p.x,"y":p.y,"p":p.pressure,"tx":p.tilt_x.to_degrees(),"ty":p.tilt_y.to_degrees(),
            "time":micros as f64/1000.,"us":micros,"azimuth":p.azimuth,
            "tiltRad":[p.tilt_x,p.tilt_y]}));
    }
    for i in s.gaps{
        let p=points.get_mut(i).ok_or("动作笔迹分段位置无效")?;
        p["startSegment"]=true.into();
    }
    let [r,g,b,_]=mousedraw_canvas::rgba8(s.spec.color);
    let local=act::references(&s.spec.brush,ctx)?;
    s.spec.brush=s.spec.brush.style_only();
    let brush=&s.spec.brush;
    let style=json!({"color":format!("#{r:02x}{g:02x}{b:02x}"),"seed":s.spec.seed,
        "brush":{"name":"动作笔迹","tip":"round","size":brush.size,"opacity":brush.opacity,"flow":brush.flow,
            "hardness":brush.hardness,"spacing":brush.spacing,"ratio":brush.ratio,"angle":brush.angle.to_degrees(),
            "pressureSize":brush.pressure_size,"pressureOpacity":brush.pressure_opacity,"smoothing":brush.stabilization}});
    let mut op=json!({"kind":"paint","style":style,"native":s.spec,"width":s.size[0],"height":s.size[1],
        "relative":relative,"erase":s.spec.tool==Tool::Eraser,"release":s.release,
        "timeOriginKnown":time!=0});
    if let Some(images)=local {
        op["kind"]="paintLocal".into();
        op["localImages"]=images;
    }
    op["points"]=Value::Array(points);
    Ok(Step::new(label,op))
}

fn mask(v:&fx::Mask,size:[u32;2],ctx:&Work,bytes:usize)->Result<Value>{
    let temp=v.pages().saturating_mul(mousedraw_canvas::tiles::BYTES).saturating_mul(2);
    if temp>bytes{
        return Err("滤镜蒙版过大，未录入此步骤".into());
    }
    act::store_mask(&v.selection(size)?,bytes-temp,ctx)
}
fn same_mask(a:&Option<fx::Mask>,b:&Option<fx::Mask>)->bool{
    use fx::Mask::*;
    match (a,b){
        (None,None)=>true,
        (Some(Coverage(a)),Some(Coverage(b)))=>a.same(b),
        (Some(Luma(a)),Some(Luma(b)))=>a.same(b),
        (Some(Plane(a,x)),Some(Plane(b,y)))=>x==y&&a.same(b),
        _=>false,
    }
}
fn same_step(a:&fx::Step,b:&fx::Step)->bool{
    a.focus==b.focus&&a.enabled==b.enabled&&a.opacity==b.opacity&&a.blend==b.blend&&a.mask_enabled==b.mask_enabled&&
        same_mask(&a.mask,&b.mask)&&same_mask(&a.depth,&b.depth)&&a.op==b.op
}
pub(super) fn filter(job:fx::Job,label:&str,before:&Document,ctx:&Work,bytes:usize)->Result<Step>{
    let mut output=match job.output{
        fx::Output::Replace=>"pixels",fx::Output::New=>"layer",fx::Output::NewStack=>"newStack",fx::Output::Stack=>"stack"
    };
    // Only a strict prefix proves this is an append. Editing, rearranging or
    // deleting any existing step requires replacing the whole stack on replay.
    let mut chain=vec![];
    let mut steps=job.steps;
    if job.output.editable()&&!job.visible&&let Some(previous)=fx::Stack::read(before,job.layer)?{
        if steps.len()>previous.steps.len()&&steps.iter().zip(&previous.steps).all(|(a,b)|same_step(a,b)){
            steps.drain(..previous.steps.len());
        }else{
            output=if job.output==fx::Output::Stack{"replace"}else{"newStackReplace"};
        }
    }
    let mut remaining=bytes.min(act::MAX_FILE);
    for step in steps{
        ctx.checkpoint()?;
        let mut data=match &step.op{
            fx::Op::Filter(f)=>{
                let Some(def)=fx::definition(f.code)else{return Err("未知滤镜".into());};
                let hex=|[r,g,b]:[u8;3]|format!("#{r:02x}{g:02x}{b:02x}");
                json!({"id":def.key,"values":f.values,"fg":hex(f.fg),"bg":hex(f.bg)})
            }
            _=>json!({"native":step.op}),
        };
        data["opacity"]=json!(f64::from(step.opacity)/65535.);
        data["blend"]=step.blend.code().into();
        data["enabled"]=step.enabled.into();
        data["maskEnabled"]=step.mask_enabled.into();
        if let Some(f)=step.focus{data["focus"]=json!(f);}
        if let Some(ref coverage)=step.mask{
            data["mask"]=match coverage{
                fx::Mask::Coverage(s) if before.selection.as_ref().is_some_and(|old|old.same(s))=>"selection".into(),
                _=>mask(coverage,before.dimensions(),ctx,bytes-(bytes.min(act::MAX_FILE)-remaining))?,
            };
        }
        if let Some(ref coverage)=step.depth{
            data["depthMap"]=mask(coverage,before.dimensions(),ctx,bytes-(bytes.min(act::MAX_FILE)-remaining))?;
        }
        let len=serde_json::to_vec(&data).map_err(|_|"无法记录滤镜参数")?.len();
        remaining=remaining.checked_sub(len).ok_or("滤镜参数和蒙版过大，已跳过本步")?;
        chain.push(data);
    }
    if chain.is_empty()&&output!="replace"{return Err("没有滤镜步骤".into());}
    let mut op=json!({"kind":"filter","output":output,"visible":job.visible,"targetMask":job.target_mask});
    op["chain"]=Value::Array(chain);
    Ok(Step::new(label,op))
}
