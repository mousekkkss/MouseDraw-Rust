//! Each dictionary uses its native effect class. Multi-effect lists are
//! separate fields, preserving the stack order within a class.
use super::*;
use fx::{Bevel,Side,Technique,Contour,Knot,Gradient,Paint,Source,Pattern};
use tileset::Pool;
mod parse;
pub(crate) use parse::decode;
const BAD_FX:&str="样式中含有不能识别的效果或图案";
const UNSUPPORTED:&str="该样式的效果、颗粒或叠加数量无法写入 Photoshop，请用 .mdstyle 保存";
const KEYS:[(Kind,&str,&str);10]=[
    (Kind::Bevel,"ebbl",""),(Kind::Stroke,"FrFX","frameFXMulti"),
    (Kind::InnerShadow,"IrSh","innerShadowMulti"),(Kind::InnerGlow,"IrGl",""),
    (Kind::Satin,"ChFX",""),(Kind::ColorOverlay,"SoFi","solidFillMulti"),
    (Kind::GradientOverlay,"GrFl","gradientFillMulti"),(Kind::PatternOverlay,"patternFill",""),
    (Kind::OuterGlow,"OrGl",""),(Kind::DropShadow,"DrSh","dropShadowMulti"),
];
pub(crate) fn multi(f:&Fields)->bool{KEYS.iter().any(|(_,_,key)|!key.is_empty()&&f.contains_key(*key))}
pub(crate) fn encode(style:&Style,pool:&mut Pool,b:&mut Budget<'_>)->Res<Fields>{
    style.validate()?;
    if style.items.iter().any(|v|!KEYS.iter().any(|(k,_,_)|v.kind==*k)||v.kind==Kind::Bevel&&v.texture!=0.){
        return Err(UNSUPPORTED.into());
    }
    let mut f=Fields::from([
        ("Scl ".into(),percent(style.effect_scale)),("masterFXSwitch".into(),Field::Bool(style.enabled)),
    ]);
    for (kind,key,plural) in KEYS{
        let mut rows=Vec::new();
        for step in style.items.iter().filter(|v|v.kind==kind){
            b.ctx.checkpoint()?;
            if rows.len()>=10||!rows.is_empty()&&plural.is_empty(){return Err(UNSUPPORTED.into());}
            let row=write_row(style,step,pool,b)?;
            rows.push(Field::Object(key.into(),row));
        }
        if rows.len()>1{f.insert(plural.into(),Field::List(rows));}
        else if let Some(item)=rows.pop(){f.insert(key.into(),item);}
    }
    if multi(&f){f.insert("numModifyingFX".into(),Field::Int(style.items.iter().filter(|x|x.enabled).count()as i32));}
    Ok(f)
}
fn curve(kind:Contour,knots:Option<&[Knot]>)->Field{
    let encode=|p:&Knot|Field::Object("CrPt".into(),Fields::from([
        ("Hrzn".into(),Field::Real(255.*p.x)),("Vrtc".into(),Field::Real(255.*p.y)),
        ("Cnty".into(),Field::Bool(p.curved)),
    ]));
    let points=if let Some(knots)=knots{knots.iter().map(encode).collect()}else{
        let n=if kind==Contour::Linear{1}else{24};
        (0..=n).map(|i|{
            let x=f64::from(i)/f64::from(n);
            encode(&Knot{x,y:fx::evaluate(kind,None,x),curved:!matches!(kind,Contour::Steps|Contour::Cone)})
        }).collect()
    };
    Field::Object("ShpC".into(),Fields::from([
        ("Nm  ".into(),Field::Text("Custom".into())),("Crv ".into(),Field::List(points)),
    ]))
}
fn paint_pattern(s:&Step,f:&mut Fields,pool:&mut Pool,b:&mut Budget<'_>)->Res<()>{
    if b.free<2<<20{return Err(LIMIT.into());}
    let tile=fx::pattern_tile(s)?;
    let width=f64::from(tile.width);
    let pitch=if s.pattern==Pattern::Custom||s.kind==Kind::Bevel&&s.relief{
        s.pattern_size.unwrap_or(width)
    }else{s.pattern_size.unwrap_or(s.size).max(0.05)*if s.pattern==Pattern::Check{2.}else{1.}};
    f.insert("Ptrn".into(),pool.swatch(&tile,b)?);
    f.insert("Scl ".into(),percent(s.scale*pitch/width));
    f.insert("Algn".into(),Field::Bool(s.align));
    if s.kind!=Kind::Bevel{f.insert("Angl".into(),degrees(s.angle));}
    if let Some(phase)=s.phase{
        f.insert("phase".into(),point(Field::Real(phase.x),Field::Real(phase.y)));
    }
    Ok(())
}
fn model(s:&Step)->Res<fill::Ramp>{
    let mut r=if let Some(value)=&s.ramp{
        serde_json::from_value::<fill::Ramp>((**value).clone()).map_err(|_|BAD_FX)?
    }else if let Some(stops)=&s.stops{
        let mut r=fill::Ramp::default();
        r.colors.clear();r.opacity.clear();
        for stop in stops{
            r.colors.push(fill::Ink::new(stop.at,fill::words(&stop.color,stop.rgb16)?));
            r.opacity.push(fill::Opacity::new(stop.at,stop.opacity));
        }
        r
    }else{fill::Ramp::pair(s.color_words(false),s.color_words(true))};
    r.validate()?;Ok(r)
}
fn paint_gradient(s:&Step,f:&mut Fields,glow:bool,b:&mut Budget<'_>)->Res<()>{
    let model=model(s)?;
    if !gradient::representable(&model)||s.invert&&glow{b.warn("特殊曲线已采样为 Photoshop 可编辑的颜色和透明度标");}
    let r=gradient::projection(&model,s.invert&&glow)?;
    f.insert("Grad".into(),gradient::native(&r));
    f.insert(if s.kind==Kind::GradientOverlay{"gs99"}else{"gradientsInterpolationMethod"}.into(),gradient::interpolation(r.method));
    if !glow{
        let key=match s.gradient{
            Gradient::Linear=>"Lnr ",Gradient::Radial=>"Rdl ",Gradient::Reflected=>"Rflc",
            Gradient::Angle=>"Angl",Gradient::Diamond=>"Dmnd",
        };
        f.extend(Fields::from([
            ("Type".into(),Field::choice("GrdT",key)),("Angl".into(),degrees(s.angle)),
            ("Rvrs".into(),Field::Bool(s.invert)),("Algn".into(),Field::Bool(s.align)),
            ("Scl ".into(),percent(s.scale)),("Dthr".into(),Field::Bool(s.dither)),
            ("Ofst".into(),point(percent(s.x),percent(s.y))),
        ]));
    }
    Ok(())
}
fn write_row(style:&Style,s:&Step,pool:&mut Pool,b:&mut Budget<'_>)->Res<Fields>{
    use Kind::*;
    let mut f=Fields::from([
        ("enab".into(),Field::Bool(s.enabled)),("present".into(),Field::Bool(true)),("showInDialog".into(),Field::Bool(true)),
    ]);
    let glow=matches!(s.kind,InnerGlow|OuterGlow);
    let angle=if s.global{style.angle}else{s.angle};
    if s.kind!=Kind::Bevel{
        f.insert("Opct".into(),percent(s.opacity));
        f.insert("Md  ".into(),mode(s.blend));
        let paint=match s.kind{
            PatternOverlay=>Paint::Pattern,GradientOverlay=>Paint::Gradient,
            Stroke=>s.paint,OuterGlow|InnerGlow if s.paint==Paint::Gradient=>Paint::Gradient,_=>Paint::Solid,
        };
        match paint{
            Paint::Solid=>{f.insert("Clr ".into(),rgb(s.color_words(false)));}
            Paint::Pattern=>paint_pattern(s,&mut f,pool,b)?,
            Paint::Gradient=>paint_gradient(s,&mut f,glow,b)?,
        }
        if s.kind==Stroke{
            let side=match s.side{Side::Inside=>"InsF",Side::Center=>"CtrF",Side::Outside=>"OutF"};
            let code=match paint{Paint::Pattern=>"Ptrn",Paint::Gradient=>"GrFl",Paint::Solid=>"SClr"};
            f.insert("Styl".into(),Field::choice("FStl",side));
            f.insert("Sz  ".into(),pixels(s.size));
            f.insert("PntT".into(),Field::choice("FrFl",code));
        }
    }
    if matches!(s.kind,DropShadow|InnerShadow|Satin|Kind::Bevel|OuterGlow|InnerGlow){
        f.insert("blur".into(),pixels(s.size));
        f.insert("AntA".into(),Field::Bool(s.antialias));
        f.insert(if s.kind==Satin{"MpgS"}else{"TrnS"}.into(),curve(s.contour,s.curve.as_deref()));
        if !glow&&s.kind!=Satin{
            f.insert("lagl".into(),degrees(angle));
            f.insert("uglg".into(),Field::Bool(s.global));
        }
        if matches!(s.kind,DropShadow|InnerShadow|Satin){f.insert("Dstn".into(),pixels(s.distance));}
        if glow||matches!(s.kind,DropShadow|InnerShadow){
            f.insert("Nose".into(),percent(s.noise));
            f.insert("Ckmt".into(),pixels(s.spread*100.));
        }
    }
    match s.kind{
        DropShadow=>{f.insert("layerConceals".into(),Field::Bool(s.knockout));}
        Satin=>{f.insert("Angl".into(),degrees(angle));f.insert("Invr".into(),Field::Bool(s.invert));}
        InnerGlow|OuterGlow=>{
            f.insert("Inpr".into(),percent(s.range));
            f.insert("ShdN".into(),percent(s.jitter));
            f.insert("GlwT".into(),Field::choice("BETE",if s.precise{"PrBL"}else{"SfBL"}));
            if s.kind==InnerGlow{f.insert("glwS".into(),Field::choice("IGSr",if s.source==Source::Center{"SrcC"}else{"SrcE"}));}
        }
        Kind::Bevel=>bevel(style,s,&mut f,pool,b)?,
        _=>{}
    }
    Ok(f)
}
fn bevel(style:&Style,s:&Step,f:&mut Fields,pool:&mut Pool,b:&mut Budget<'_>)->Res<()>{
    let shape=match s.bevel{Bevel::Inner=>"InrB",Bevel::Outer=>"OtrB",Bevel::Emboss=>"Embs",Bevel::Pillow=>"PlEb",Bevel::Stroke=>"strokeEmboss"};
    let technique=match s.technique{Technique::Smooth=>"SfBL",Technique::Hard=>"PrBL",Technique::Soft=>"Slmt"};
    f.extend(Fields::from([
        ("bvlS".into(),Field::choice("BESl",shape)),("bvlT".into(),Field::choice("bvlT",technique)),
        ("bvlD".into(),Field::choice("BESs",if s.invert{"Out "}else{"In  "})),
        ("hglM".into(),mode(s.light_blend)),("hglC".into(),rgb(s.color_words(true))),("hglO".into(),percent(s.highlight)),
        ("sdwM".into(),mode(s.blend)),("sdwC".into(),rgb(s.color_words(false))),("sdwO".into(),percent(s.opacity)),
        ("Lald".into(),degrees(if s.global{style.altitude}else{s.altitude})),
        ("Sftn".into(),pixels(s.soften)),("srgR".into(),percent(s.depth)),
        ("useShape".into(),Field::Bool(s.shape_enabled)),("AntA".into(),Field::Bool(s.shape_antialias)),
        ("antialiasGloss".into(),Field::Bool(s.antialias)),("Inpr".into(),percent(s.range)),
        ("useTexture".into(),Field::Bool(s.relief)),
    ]));
    if s.shape_enabled{f.insert("MpgS".into(),curve(s.profile,s.shape_curve.as_deref()));}
    if s.relief||s.swatch.is_some(){
        f.insert("InvT".into(),Field::Bool(s.texture_invert));
        f.insert("textureDepth".into(),percent(s.texture_depth));
        paint_pattern(s,f,pool,b)?;
    }
    Ok(())
}
