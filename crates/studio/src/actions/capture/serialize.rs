use super::*;
use mousedraw_canvas::Tool;

pub(super) fn stroke(s:ActionInk,relative:bool,ctx:&Work)->Result<Step>{
    let label=match s.spec.tool{Tool::Brush=>"画笔",Tool::Eraser=>"橡皮擦",Tool::Smudge=>"涂抹"};
    let time=s.points.first().ok_or("没有可用笔迹")?.time_us;
    let mut points=Vec::with_capacity(s.points.len());
    for (i,p) in s.points.iter().enumerate(){
        if i.is_multiple_of(256){ctx.checkpoint()?;}
        let micros=p.time_us.saturating_sub(time);
        points.push(json!({"x":p.x,"y":p.y,"p":p.pressure,"tx":p.tilt_x.to_degrees(),"ty":p.tilt_y.to_degrees(),
            "time":micros as f64/1000.,"us":micros,"azimuth":p.azimuth}));
    }
    let [r,g,b,_]=mousedraw_canvas::rgba8(s.spec.color);
    let brush=&s.spec.brush;
    let style=json!({"color":format!("#{r:02x}{g:02x}{b:02x}"),"seed":s.spec.seed,
        "brush":{"name":"动作笔迹","tip":"round","size":brush.size,"opacity":brush.opacity,"flow":brush.flow,
            "hardness":brush.hardness,"spacing":brush.spacing,"ratio":brush.ratio,"angle":brush.angle.to_degrees(),
            "pressureSize":brush.pressure_size,"pressureOpacity":brush.pressure_opacity,"smoothing":brush.stabilization}});
    let mut op=json!({"kind":"paint","style":style,"native":s.spec,"width":s.size[0],"height":s.size[1],
        "relative":relative,"erase":s.spec.tool==Tool::Eraser,"release":s.release});
    op["points"]=Value::Array(points);
    Ok(Step::new(label,op))
}

fn mask(v:&fx::Mask,size:[u32;2],ctx:&Work,bytes:usize)->Result<Value>{
    if v.pages().saturating_mul(mousedraw_canvas::tiles::BYTES)>bytes{
        return Err("滤镜蒙版过大，未录入此步骤".into());
    }
    act::store_mask(&v.selection(size)?,bytes,ctx)
}
pub(super) fn filter(job:fx::Job,label:&str,ctx:&Work,bytes:usize)->Result<Step>{
    let output=match job.output{
        fx::Output::Replace=>"pixels",fx::Output::New=>"layer",fx::Output::NewStack=>"newStack",fx::Output::Stack=>"stack"
    };
    // A normal stack submission already includes all previous filters. Record
    // only the suffix that was added to avoid applying existing filters twice.
    let mut chain=vec![];
    let mut steps=job.steps;
    if job.output.editable()&&steps.len()>1{steps.drain(..steps.len()-1);}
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
        if let Some(ref coverage)=step.mask{
            data["mask"]=match coverage{
                fx::Mask::Coverage(_)=>"selection".into(),
                _=>return Err("滤镜使用了独立蒙版，请通过滤镜组保留".into()),
            };
        }
        if let Some(ref coverage)=step.depth{
            if let fx::Mask::Coverage(m)=coverage{
                data["depthMap"]=mask(coverage,m.size(),ctx,bytes)?;
            }else{return Err("暂不录制外部深度图".into());}
        }
        chain.push(data);
    }
    if chain.is_empty(){return Err("没有滤镜步骤".into());}
    Ok(Step::new(label,json!({"kind":"filter","chain":chain,"output":output,"visible":job.visible})))
}
