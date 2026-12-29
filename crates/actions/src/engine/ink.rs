use super::*;
use crate::MAX_SAMPLES;
use mousedraw_canvas::{Brush,InkPoint,StrokeSpec,Tool,EDGE};
use mousedraw_ink::{PaintMode,Symmetry,TipShape};

fn brush(v:&Value)->Result<StrokeSpec>{
    let mut spec=if !v["native"].is_null(){
        let brush=&v["native"]["brush"];
        if !brush["tip"].is_null()||!brush["texture"].is_null()||!brush["dual"]["tip"].is_null()||
            brush["sequence"]["tips"].as_array().is_some_and(|a|!a.is_empty()){
            return Err("动作中的笔画不接受外部笔尖和纹理".into());
        }
        serde_json::from_value::<StrokeSpec>(v["native"].clone()).map_err(|_|"笔画设置不兼容")?
    }else{
        let style=&v["style"];
        let b=&style["brush"];
        let number=|key:&str,default:f32|b[key].as_f64().map_or(default,|x|x as f32);
        let shape=match field(b,"tip"){
            "square"|"flat"=>TipShape::Rectangle,"pixel"=>TipShape::Pixel,
            "sample"=>return Err("采样笔尖需要在本机换成无图像的笔刷".into()),
            _=>TipShape::Round
        };
        let symmetry=match field(style,"symmetry"){
            "x"|"vertical"=>Symmetry::X,"y"|"horizontal"=>Symmetry::Y,"xy"|"both"=>Symmetry::XY,
            "radial"=>Symmetry::Radial(style["spokes"].as_u64().unwrap_or(4).clamp(2,24) as u8),_=>Symmetry::None,
        };
        let brush=Brush{
            size:num(b,"size",0.0625,4096.)? as f32,shape,symmetry,
            opacity:number("opacity",1.),flow:number("flow",1.),hardness:number("hardness",1.),
            spacing:number("spacing",0.1),ratio:number("ratio",1.),angle:number("angle",0.).to_radians(),
            stabilization:number("smoothing",0.),pressure_curve:number("curve",1.),minimum_size:number("minSize",0.),
            pressure_size:flag(b,"pressureSize",false),pressure_opacity:flag(b,"pressureOpacity",false),
            scatter:number("scatter",0.),count:number("count",1.) as u32,
            size_jitter:number("sizeJitter",0.),angle_jitter:number("angleJitter",0.).to_radians(),
            hue_jitter:number("hueJitter",0.).to_radians(),wetness:number("wet",0.),
            follow_direction:flag(b,"follow",false),tilt:flag(b,"tilt",false),paint_mode:PaintMode::Color(blend(style)?),
            classic_random:b["advanced"].is_null()&&b["painter"].is_null(),..Brush::default()
        };
        StrokeSpec{brush,color:color(style)?,tool:if flag(v,"erase",false){Tool::Eraser}else{Tool::Brush},seed:style["seed"].as_u64().unwrap_or(1)}
    };
    spec.brush=spec.brush.style_only().normalized();
    Ok(spec)
}

pub(super) fn paint(d:&mut Document,v:&Value,ctx:&Context,budget:usize)->Result<()>{
    let list=v["points"].as_array().filter(|l|!l.is_empty()&&l.len()<=MAX_SAMPLES).ok_or("采样点数量不正确")?;
    let [sx,sy]=if flag(v,"relative",false){
        [d.width as f32/num(v,"width",1.,65536.)? as f32,d.height as f32/num(v,"height",1.,65536.)? as f32]
    }else{[1.;2]};
    let mut spec=brush(v)?;
    spec.brush.size=(spec.brush.size*(sx*sy).sqrt()).clamp(0.0625,4096.);
    if let Some(c)=&mut spec.brush.symmetry_center{c[0]*=sx;c[1]*=sy;}
    let b=&spec.brush;
    let diameter=b.size as f64;
    let arms=b.symmetry.count()as f64*b.count as f64;
    let mut samples:Vec<InkPoint>=Vec::with_capacity(list.len());
    let mut path=0.;
    let base=list[0]["time"].as_f64().unwrap_or(0.);
    for (i,p) in list.iter().enumerate(){
        if i.is_multiple_of(128){ctx.checkpoint()?;}
        let tilt=|key:&str|(p[key].as_f64().unwrap_or(0.).clamp(-90.,90.)as f32).to_radians();
        let offset=p["time"].as_f64().unwrap_or(base+i as f64*5.)-base;
        let time_us=p["us"].as_u64().unwrap_or((offset*1000.).round()as u64);
        let mut point=InkPoint{
            x:num(p,"x",-131072.,131072.)? as f32*sx,y:num(p,"y",-131072.,131072.)? as f32*sy,
            pressure:p["p"].as_f64().unwrap_or(1.).clamp(0.,1.)as f32,
            tilt_x:tilt("tx"),tilt_y:tilt("ty"),azimuth:p["azimuth"].as_f64().unwrap_or(0.).clamp(-7.,7.)as f32,time_us,
        };
        if point.x.abs()>131072.||point.y.abs()>131072.||point.time_us>600_000_000{return Err("笔迹坐标或持续时间超出上限".into());}
        if let Some(prev)=samples.last(){
            let distance=(point.x-prev.x).hypot(point.y-prev.y);
            if distance>32768.{return Err("相邻笔迹采样点距离过大".into());}
            path+=distance as f64;
            point.time_us=point.time_us.max(prev.time_us);
        }
        samples.push(point);
    }
    let stamps=1.+path/(diameter*b.spacing as f64).max(0.2);
    let work=if b.continuous(spec.tool){diameter*(path+diameter)}else{stamps*diameter.powi(2)};
    if arms*work>512_000_000.||arms*stamps>2_000_000.{return Err("笔画的累计绘制量过大".into());}
    let max_pages=budget/(BYTES+128);
    let full=d.width.div_ceil(EDGE)as usize*d.height.div_ceil(EDGE)as usize;
    let spread=diameter*(1.+b.scatter as f64*2.);
    let estimate=(arms*(spread/EDGE as f64+2.)*((spread+path)/EDGE as f64+2.)).ceil() as usize;
    if full.min(estimate)>max_pages{return Err("笔画可能超出内存预算".into());}
    editor(d,|edit|{
        if !edit.begin(spec){return Err("当前图层不可绘制".into());}
        let mut dabs=Vec::new();
        let release=if flag(v,"release",false)&&samples.len()>1{samples.pop()}else{None};
        for point in samples{
            ctx.checkpoint()?;
            dabs.clear();
            edit.push_into(point,&mut dabs);
        }
        if let Some(raw)=release{edit.end_at(raw);}else{edit.end();}
        Ok(())
    })
}
