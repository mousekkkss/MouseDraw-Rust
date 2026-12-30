use super::*;
use edits::{geometry::{self,Kernel},crop,transform::{self as tr,Matrix,Field}};
use mousedraw_canvas::{Coord,Depth,MAX_SIDE,rgba8};
use mousedraw_filters as f;
use serde::Deserialize;

fn sampler(v:&Value)->Kernel{
    match field(v,"method"){
        "pixel"|"nearest"=>Kernel::Nearest,"linear"=>Kernel::Linear,"cubic"=>Kernel::Cubic,"area"=>Kernel::Area,_=>Kernel::Lanczos
    }
}
fn dimensions(width:f64,height:f64)->Result<Coord>{
    if [width,height].iter().any(|n|!n.is_finite()||*n<=0.||n.round()>MAX_SIDE as f64){return Err("输出尺寸超出范围".into());}
    Ok([width,height].map(|v|v.round().max(1.) as u32))
}
fn resize(d:&mut Document,v:&Value,w:&mut Work<'_>)->Result<()>{
    let (sw,sh)=(d.width as f64,d.height as f64);
    let (mut width,mut height)=(num(v,"width",-65536.,6_553_600.)?,num(v,"height",-65536.,6_553_600.)?);
    let mode=field(v,"mode");
    match mode{
        "scale"|"crop"=>{},
        "percent"=>{width*=sw/100.;height*=sh/100.;}
        "fit"=>{let k=(width/sw).min(height/sh).min(1.);width=sw*k;height=sh*k;}
        "canvas"=>if flag(v,"relative",false){width+=sw;height+=sh;},
        _=>return Err("缩放模式无效".into())
    }
    match field(v,"axis"){
        "width"=>height=sh*width/sw,
        "height"=>width=sw*height/sh,
        _=>{}
    }
    let size=dimensions(width,height)?;
    if flag(v,"frame",false)&&matches!(mode,"scale"|"percent"|"fit"){
        let dpi=if flag(v,"preserveDpi",false)||v["dpi"].is_null(){d.dpi}else{num(v,"dpi",1.,2400.)? as f32};
        return crop::Frame{source:tr::rectangle(tr::canvas(d.dimensions())),output:size,dpi,kernel:sampler(v),
            retain:!flag(v,"erase",true),extension:None,flatten_text:false}.apply(d,w);
    }
    if matches!(mode,"canvas"|"crop"){
        let offset=if v["offset"].is_object(){
            [num(&v["offset"],"x",-65536.,65536.)? as i32,num(&v["offset"],"y",-65536.,65536.)? as i32]
        }else{[(size[0]as i32-d.width as i32)/2,(size[1]as i32-d.height as i32)/2]};
        crop::reframe(d,size,offset,false,w)?;
    }else{geometry::resize(d,size,sampler(v),w)?;}
    if !flag(v,"preserveDpi",false)&&mode!="percent"&&!v["dpi"].is_null(){
        d.dpi=num(v,"dpi",1.,65536.)? as f32;
    }
    Ok(())
}
fn crop_image(d:&mut Document,v:&Value,colors:Colors,w:&mut Work<'_>)->Result<()>{
    let mut scale=[1.,1.];
    if flag(v,"percent",false){scale=[d.width as f64/100.,d.height as f64/100.];}
    let r=&v["rect"];
    let (mut x,mut y,mut width,mut height)=(
        num(r,"x",-262144.,262144.)?*scale[0],num(r,"y",-262144.,262144.)?*scale[1],
        num(r,"w",-65536.,65536.)?*scale[0],num(r,"h",-65536.,65536.)?*scale[1],
    );
    if flag(v,"selection",false){
        let [l,t,r,b]=d.selection.as_ref().and_then(Selection::bounds).ok_or("请先建立选区")?;
        (x,y,width,height)=(l as f64,t as f64,(r-l)as f64,(b-t)as f64);
    }else if field(v,"mode")=="canvas"&&!v["anchor"].is_null(){
        if flag(v,"relative",false){width+=d.width as f64;height+=d.height as f64;}
        let anchor=num(v,"anchor",0.,8.)? as u8;
        x=((d.width as f64-width)*(anchor%3)as f64/2.).round();
        y=((d.height as f64-height)*(anchor/3)as f64/2.).round();
    }
    let output=if v["size"].is_null(){dimensions(width,height)?}
        else{dimensions(v["size"][0].as_f64().ok_or("缺少输出宽度")?,v["size"][1].as_f64().ok_or("缺少输出高度")?)?};
    let angle=v["angle"].as_f64().unwrap_or(0.).to_radians();
    let rot=Matrix::rotation(angle).about([x+width*0.5,y+height*0.5]);
    let mut source=tr::rectangle([x,y,x+width,y+height]).map(|p|rot.map(p));
    if field(v,"mode")=="perspective"{
        let q=v["quad"].as_array().filter(|a|a.len()==4).ok_or("透视裁剪需要四个点")?;
        for (p,item) in source.iter_mut().zip(q){
            *p=[num(item,"x",-262144.,262144.)?*scale[0],num(item,"y",-262144.,262144.)?*scale[1]];
        }
    }
    let extension=match field(v,"background"){
        "white"=>Some([65535;4]),"black"=>Some([0,0,0,65535]),"fg"=>Some(colors.fg),"bg"=>Some(colors.bg),
        "custom"=>Some(color(v)?),"transparent"|""=>None,_=>return Err("裁剪扩展色无效".into())
    };
    let dpi=if v["dpi"].is_null(){d.dpi}else{num(v,"dpi",1.,65536.)? as f32};
    crop::Frame{source,output,dpi,kernel:sampler(v),retain:!flag(v,"erase",true),extension,
        flatten_text:flag(v,"flattenText",false)}.apply(d,w)
}
fn warp(v:&Value,rect:tr::Bounds,w:&mut Work<'_>)->Result<Field>{
    let original:tr::Bounds=serde_json::from_value(v["bounds"].clone()).map_err(|_|"变形原始范围无效")?;
    let [x,y,r,b]=original;
    if original.iter().any(|v|!v.is_finite()||v.abs()>1e7)||r<=x||b<=y{return Err("变形范围无效".into());}
    // With the same bounds use the original coordinates verbatim. On another
    // layer carry the deformation in normalized layer coordinates.
    let remap=|p:tr::Pt|{
        if original==rect{p}else{[rect[0]+(p[0]-x)*(rect[2]-rect[0])/(r-x),rect[1]+(p[1]-y)*(rect[3]-rect[1])/(b-y)]}
    };
    if !v["quad"].is_null(){
        let q:tr::Quad=serde_json::from_value(v["quad"].clone()).map_err(|_|"透视角点无效")?;
        return Field::projection(tr::rectangle(rect),q.map(remap));
    }
    let m=&v["mesh"];
    let columns=num(m,"columns",1.,128.)? as usize;
    let rows=num(m,"rows",1.,128.)? as usize;
    let n=(columns+1)*(rows+1);
    let list=m["points"].as_array().filter(|a|a.len()==n).ok_or("变形网格节点数无效")?;
    w.reserve(n.saturating_mul(768))?;
    let mut mesh=tr::Mesh::uniform(rect,columns,rows)?;
    for (dst,item) in mesh.destination.iter_mut().zip(list){
        let pt:tr::Pt=serde_json::from_value(item.clone()).map_err(|_|"变形节点格式错误")?;
        *dst=remap(pt);
    }
    Field::mesh(&mesh)
}
fn transform(d:&mut Document,v:&Value,selected:&[u64],w:&mut Work<'_>)->Result<()>{
    let scope=if flag(v,"selectionOnly",false){tr::Scope::Selection}else if d.edit_mask{tr::Scope::Mask}else{tr::Scope::Layers};
    if scope!=tr::Scope::Selection&&v["targetMask"].as_bool().is_some_and(|mask|mask!=d.edit_mask){
        return Err("变换目标与录制时不同，请先选中相应图层或蒙版".into());
    }
    let opts=tr::Options{scope,kernel:sampler(v),copy:flag(v,"copy",false)};
    let rect=tr::range(d,selected,opts,w)?;
    if field(v,"kind")=="matrix"&&(!v["mesh"].is_null()||!v["quad"].is_null()){
        let field=warp(v,rect,w)?;
        return tr::apply(d,selected,&field,opts,w);
    }
    let m=if field(v,"kind")=="matrix"{
        let [a,b,c,e,x,y]:[f64;6]=serde_json::from_value(v["matrix"].clone()).map_err(|_|"需要 6 个仿射矩阵参数")?;
        Matrix([a,c,x,b,e,y,0.,0.,1.])
    }else{
        let p=&v["params"];
        let [x0,y0,x1,y1]=rect;
        let pivot=[x0+(x1-x0)*p["pivotX"].as_f64().unwrap_or(0.5),y0+(y1-y0)*p["pivotY"].as_f64().unwrap_or(0.5)];
        let shift=[num(p,"x",-262144.,262144.)?,num(p,"y",-262144.,262144.)?];
        let scale=[num(p,"sx",-320.,320.)?,num(p,"sy",-320.,320.)?];
        let angle=num(p,"angle",-36000.,36000.)?.to_radians();
        let shear=p["shear"].as_f64().unwrap_or(0.).clamp(-89.5,89.5).to_radians().tan();
        Matrix::scale(scale).then(Matrix([1.,shear,0.,0.,1.,0.,0.,0.,1.])).then(Matrix::rotation(angle)).about(pivot).then(Matrix::translation(shift))
    };
    if m.0.iter().any(|x|!x.is_finite()||x.abs()>1e7){return Err("变换范围过大".into());}
    let field=Field::mapped(rect,m)?;
    tr::apply(d,selected,&field,opts,w)
}

fn filter_op(step:&Value,colors:Colors)->Result<f::Op>{
    if !step["native"].is_null(){
        let op:f::Op=serde_json::from_value(step["native"].clone()).map_err(|_|"滤镜参数版本不兼容")?;
        op.validate()?;
        return Ok(op)
    }
    let def=f::from_key(field(step,"id")).ok_or("未识别的滤镜")?;
    let rgb=|name:&str,fallback|->Result<[u8;3]>{
        let color=if step[name].is_null(){fallback}else{hex(field(step,name))?};
        let [r,g,b,_]=rgba8(color);Ok([r,g,b])
    };
    let mut item=def.defaults(rgb("fg",colors.fg)?,rgb("bg",colors.bg)?);
    if !step["values"].is_null(){
        item.values=serde_json::from_value(step["values"].clone()).map_err(|_|"滤镜参数格式错误")?;
    }
    item.validate()?;
    Ok(f::Op::Filter(item))
}
fn scale_content(doc:&mut Document,v:&Value,w:&mut Work<'_>)->Result<()>{
    use edits::seams::{self,Guard,State};
    let marks=v["settings"]["guard"]["marks"].as_array().filter(|a|a.len()<=1024).ok_or("保护笔迹列表无效")?;
    let mut count=0usize;
    for mark in marks{
        count=count.saturating_add(mark["points"].as_array().ok_or("保护点格式错误")?.len());
        if count>131072{return Err("保护点过多".into());}
    }
    w.reserve(marks.len()*128+count*64)?;
    let mut q=State::deserialize(&v["settings"]).map_err(|_|"缩放参数版本不兼容")?;
    let setup=seams::inspect(doc,w)?;
    if v["targetMask"].as_bool()!=Some(setup.mask){return Err("缩放目标与录制时不同".into());}
    if matches!(q.guard.source,Guard::Channel(_)){
        let name=field(v,"channel");
        let mut matching=setup.choices.iter().filter(|(guard,title)|matches!(guard,Guard::Channel(_))&&title==name);
        q.guard.source=matching.next().ok_or("未找到录制时的保护通道")?.0;
        if matching.next().is_some(){return Err("有多个同名保护通道，请先重命名".into());}
    }
    let area=setup.area(q.scope)?;
    let src=q.source;
    if src!=area{
        if !(1.0..=seams::SIDE_LIMIT).contains(&src.w)||!(1.0..=seams::SIDE_LIMIT).contains(&src.h){
            return Err("录制时的缩放范围无效".into());
        }
        let (sx,sy)=(area.w/src.w,area.h/src.h);
        let [x,y]=area.at(src.uv([q.target.x,q.target.y]));
        q.target=seams::Rect{x,y,w:q.target.w*sx,h:q.target.h*sy};
        q.source=area;
        for line in &mut q.guard.marks{
            let line=Arc::make_mut(line);
            line.size=(f64::from(line.size)*(sx*sy).sqrt()).clamp(1.,4096.) as f32;
            for point in &mut line.points{point.point=area.at(src.uv(point.point));}
        }
    }
    seams::apply(doc,&setup,&q,w,|_|{})
}
fn filters(d:&mut Document,v:&Value,colors:Colors,ctx:&Context,budget:usize)->Result<()>{
    let output=field(v,"output");
    let how=match output{
        ""|"pixels"=>f::Output::Replace,"stack"|"replace"=>f::Output::Stack,
        "layer"=>f::Output::New,"newStack"|"newStackReplace"=>f::Output::NewStack,_=>return Err("滤镜输出方式无效".into())
    };
    let list=v["chain"].as_array().filter(|a|a.len()<=f::STEPS).ok_or("滤镜链超过步数限制")?;
    let Some(first)=list.first()else{
        if output!="replace"{return Err("滤镜链为空".into());}
        if let Some(stack)=f::Stack::read(d,d.active)?{
            let base=stack.source(d.active_layer());
            mousedraw_filters::bake(d)?;
            d.active_mut().pixels=base;
        }
        return Ok(())
    };
    let visible=flag(v,"visible",false);
    let target_mask=d.edit_mask&&!matches!(filter_op(first,colors)?,f::Op::Matting(_));
    if v["targetMask"].as_bool().is_some_and(|expected|expected!=target_mask){
        return Err("滤镜目标与录制时不同，请先选中相应图层或蒙版".into());
    }
    let row=d.active_layer();
    let stack=if how.editable()&&!visible{f::Stack::read(d,row.id)?}else{None};
    let source=if target_mask{row.mask.clone().ok_or("活动图层没有蒙版")?}
        else{stack.as_ref().map_or_else(||row.pixels.clone(),|s|s.source(row))};
    let steps=if matches!(output,"replace"|"newStackReplace"){Vec::new()}else{stack.map(|s|s.steps).unwrap_or_default()};
    let mut job=f::Job{layer:row.id,target_mask,visible,output:how,steps,source};
    if job.steps.len()+list.len()>f::STEPS{return Err("加入后滤镜数量达到上限".into());}
    let mut w=mousedraw_selection::Work::new(ctx,budget);
    for step in list{
        w.check()?;
        let mut item=f::Step::new(filter_op(step,colors)?,None);
        item.enabled=flag(step,"enabled",true);
        item.blend=blend(step)?;
        item.opacity=unit(step,"opacity")?;
        item.mask_enabled=flag(step,"maskEnabled",true);
        if !step["focus"].is_null(){
            item.focus=Some(serde_json::from_value(step["focus"].clone()).map_err(|_|"动作中的焦点范围无效")?);
        }
        for (key,dst) in [("mask",&mut item.mask),("depthMap",&mut item.depth)]{
            if step[key]=="selection"{*dst=d.selection.clone().map(f::Mask::Coverage);}
            else if !step[key].is_null(){
                let mask=masks::decode(&step[key],d.dimensions(),w)?;
                w=w.reserve(mask.bytes())?;
                *dst=Some(f::Mask::Coverage(mask));
            }
        }
        job.steps.push(item);
    }
    job.validate(d)?;
    f::render(d,&job,w.budget,ctx)?.apply(d)
}

pub(super) fn apply(d:&mut Document,v:&Value,colors:Colors,selected:&[u64],ctx:&Context,budget:usize)->Result<()>{
    let w=&mut Work::new(ctx,budget);
    match field(v,"kind"){
        "auto"|"tone"=>{
            let op=if field(v,"kind")=="auto"{
                f::Op::Automatic(match field(v,"id"){
                    "contrast"=>f::Automatic::Contrast,"tone"=>f::Automatic::Tone,"color"=>f::Automatic::Color,
                    "desaturate"=>f::Automatic::Desaturate,_=>return Err("未知自动调整".into())
                })
            }else{
                let adjustment=if v["native"].is_null(){mousedraw_tone::legacy(&v["tone"])?}
                    else{serde_json::from_value(v["native"].clone()).map_err(|_|"调整参数错误")?};
                f::Op::Tone(Arc::new(adjustment))
            };
            op.validate()?;
            let opacity=unit(v,"opacity")?;
            if field(v,"output")=="adjustment"{
                let name=if field(v,"name").is_empty(){op.name()}else{field(v,"name")};
                let f::Op::Tone(a)=op else{return Err("不支持的调整图层".into());};
                let edit=flag(v,"edit",false);
                let mut layer=if edit{
                    if !d.editable(d.active)||!mousedraw_canvas::effect::adjustment(d.active_layer()){
                        return Err("请先选中可编辑的调整图层".into());
                    }
                    d.active_layer().clone()
                }else{Layer::empty(0,crate::clean(name,a.name(),120))};
                mousedraw_canvas::effect::set_adjustment(&mut layer,&a)?;
                layer.opacity=opacity;
                layer.clip=flag(v,"clip",false);
                if edit{*d.active_mut()=layer;return Ok(());}
                if flag(v,"selection",true)&&let Some(mask)=&d.selection{
                    w.reserve(mask.bytes().saturating_mul(4))?;
                    mask.install_mask(&mut layer);
                }else{Selection::new(d.dimensions(),65535).install_mask(&mut layer);}
                edits::insert_layer(d,layer)?;Ok(())
            }else{
                let mut job=f::Job::single(d,op,f::Output::Replace,false)?;
                let step=job.steps.last_mut().ok_or("未建立调整步骤")?;
                step.opacity=opacity;
                if !flag(v,"selection",true){step.mask=None;}
                f::render(d,&job,budget,ctx)?.apply(d)
            }
        }
        "filter"=>filters(d,v,colors,ctx,budget),
        "resize"=>resize(d,v,w),
        "scaleContent"=>scale_content(d,v,w),
        "depth"=>geometry::change_depth(d,match v["bits"].as_u64(){Some(8)=>Depth::Eight,Some(16)=>Depth::Sixteen,_=>return Err("位深无效".into())},w),
        "trim"=>{
            let p=&v["options"];
            let reference=match field(p,"base"){
                "transparent"=>crop::Reference::Transparent,"topLeft"=>crop::Reference::First,"bottomRight"=>crop::Reference::Last,
                _=>return Err("裁切参考色无效".into())
            };
            let sides=serde_json::from_value(p["sides"].clone()).map_err(|_|"裁切方向无效")?;
            let trim=crop::Trim{reference,sides,current:flag(p,"current",false),threshold:num(p,"threshold",0.,255.)? as u8,
                padding:num(p,"padding",0.,65536.)? as u32};
            let [x,y,x1,y1]=trim.detect(d,w)?;
            let size=dimensions(x1 as f64-x as f64,y1 as f64-y as f64)?;
            crop::reframe(d,size,[-(x as i32),-(y as i32)],!flag(v,"erase",true),w)
        }
        "crop"=>crop_image(d,v,colors,w),
        "transform"|"matrix"=>transform(d,v,selected,w),
        _=>Err("图像处理方式无效".into()),
    }
}
