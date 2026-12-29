use super::*;
use edits::{geometry::{self,Kernel},crop,transform::{self as tr,Matrix,Field}};
use mousedraw_canvas::{Coord,Depth,MAX_SIDE,rgba8};
use mousedraw_filters as f;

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
    let (mut width,mut height)=(num(v,"width",-65536.,65536.)?,num(v,"height",-65536.,65536.)?);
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
        num(r,"x",-65536.,65536.)?*scale[0],num(r,"y",-65536.,65536.)?*scale[1],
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
            *p=[num(item,"x",-65536.,65536.)?*scale[0],num(item,"y",-65536.,65536.)?*scale[1]];
        }
    }
    let extension=match field(v,"background"){
        "white"=>Some([65535;4]),"black"=>Some([0,0,0,65535]),"fg"=>Some(colors.fg),"bg"=>Some(colors.bg),
        "custom"=>Some(color(v)?),"transparent"|""=>None,_=>return Err("裁剪扩展色无效".into())
    };
    let dpi=if v["dpi"].is_null(){d.dpi}else{num(v,"dpi",1.,65536.)? as f32};
    crop::Frame{source,output,dpi,kernel:sampler(v),retain:!flag(v,"erase",true),extension,flatten_text:false}.apply(d,w)
}
fn transform(d:&mut Document,v:&Value,selected:&[u64],w:&mut Work<'_>)->Result<()>{
    let scope=if flag(v,"selectionOnly",false){tr::Scope::Selection}else if d.edit_mask{tr::Scope::Mask}else{tr::Scope::Layers};
    let opts=tr::Options{scope,kernel:sampler(v),copy:flag(v,"copy",false)};
    let rect=tr::range(d,selected,opts,w)?;
    let m=if field(v,"kind")=="matrix"{
        let [a,b,c,e,x,y]:[f64;6]=serde_json::from_value(v["matrix"].clone()).map_err(|_|"需要 6 个仿射矩阵参数")?;
        Matrix([a,c,x,b,e,y,0.,0.,1.])
    }else{
        let p=&v["params"];
        let [x0,y0,x1,y1]=rect;
        let pivot=[x0+(x1-x0)*p["pivotX"].as_f64().unwrap_or(0.5),y0+(y1-y0)*p["pivotY"].as_f64().unwrap_or(0.5)];
        let shift=[num(p,"x",-65536.,65536.)?,num(p,"y",-65536.,65536.)?];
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
fn filters(d:&mut Document,v:&Value,colors:Colors,ctx:&Context,budget:usize)->Result<()>{
    let output=field(v,"output");
    let how=match output{
        ""|"pixels"=>f::Output::Replace,"stack"|"replace"=>f::Output::Stack,
        "layer"=>f::Output::New,"newStack"=>f::Output::NewStack,_=>return Err("滤镜输出方式无效".into())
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
    let mut job=f::Job::single(d,filter_op(first,colors)?,how,flag(v,"visible",false))?;
    if output=="replace"{job.steps.clear();}else{job.steps.pop();}
    if job.steps.len()+list.len()>f::STEPS{return Err("加入后滤镜数量达到上限".into());}
    let mut w=mousedraw_selection::Work::new(ctx,budget);
    for step in list{
        w.check()?;
        let mut item=f::Step::new(filter_op(step,colors)?,None);
        item.enabled=flag(step,"enabled",true);
        item.blend=blend(step)?;
        item.opacity=unit(step,"opacity")?;
        item.mask_enabled=flag(step,"maskEnabled",true);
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
                let mut layer=Layer::empty(0,op.name());
                let f::Op::Tone(a)=op else{return Err("不支持的调整图层".into());};
                mousedraw_canvas::effect::set_adjustment(&mut layer,&a)?;
                layer.opacity=opacity;
                layer.clip=flag(v,"clip",false);
                if flag(v,"selection",true)&&let Some(mask)=&d.selection{
                    w.reserve(mask.bytes().saturating_mul(4))?;
                    mask.install_mask(&mut layer);
                }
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
