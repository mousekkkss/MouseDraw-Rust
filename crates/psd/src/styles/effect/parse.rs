use super::*;
pub(crate) fn decode(f:&Fields,pool:&Pool,b:&mut Budget<'_>)->Res<Style>{
    let mut style=Style{
        enabled:flag(f,"masterFXSwitch",true),
        effect_scale:amount(f,"Scl ",1.).clamp(0.01,10.),
        ..Style::default()
    };
    for (kind,key,plural) in KEYS{
        let rows=if !plural.is_empty()&&f.contains_key(plural){list(f,plural).ok_or(BAD_FX)?}
            else if let Some(v)=f.get(key){std::slice::from_ref(v)}else{continue};
        if rows.len()>10||rows.len()+style.items.len()>fx::MAX_EFFECTS{return Err(BAD_FX.into());}
        for item in rows{
            b.ctx.checkpoint()?;
            let m=record(item).ok_or(BAD_FX)?;
            if !flag(m,"present",true){continue;}
            let mut s=parse_row(kind,m,pool,b)?;
            s.id=style.free_id();
            if s.global{style.angle=s.angle;if s.kind==Kind::Bevel{style.altitude=s.altitude;}}
            style.items.push(s);
        }
    }
    let unknown=f.keys().any(|key|!matches!(key.as_str(),"masterFXSwitch"|"Scl "|"numModifyingFX")&&
        !KEYS.iter().any(|(_,one,many)|key==one||key==many));
    if unknown{
        if style.items.is_empty(){return Err(BAD_FX.into());}
        b.warn("跳过了尚未支持的 Photoshop 专有样式字段");
    }
    style.validate()?;
    Ok(style)
}
fn curve_points(f:&Fields,key:&str)->Option<Vec<Knot>>{
    let m=object(f,key)?;
    let points=list(m,"Crv ")?;
    if !(2..=32).contains(&points.len()){return None;}
    let mut knots=Vec::with_capacity(points.len());
    for p in points{
        let c=record(p)?;
        let x=(number(c,"Hrzn",0.)/255.).clamp(0.,1.);
        let y=(number(c,"Vrtc",0.)/255.).clamp(0.,1.);
        knots.push(Knot{x,y,curved:flag(c,"Cnty",true)});
    }
    if knots.windows(2).any(|p|p[0].x>=p[1].x){return None;}
    Some(knots)
}
fn parse_row(kind:Kind,f:&Fields,pool:&Pool,b:&mut Budget<'_>)->Res<Step>{
    let mut s=Step::new(kind);
    let bevel=kind==Kind::Bevel;
    let inner=kind==Kind::InnerGlow;
    let shade=matches!(kind,Kind::DropShadow|Kind::InnerShadow);
    let glow=inner||kind==Kind::OuterGlow;
    s.enabled=flag(f,"enab",true);
    s.opacity=amount(f,if bevel{"sdwO"}else{"Opct"},s.opacity).clamp(0.,1.);
    s.blend=read_mode(f,if bevel{"sdwM"}else{"Md  "},s.blend);
    let color_key=if bevel{"sdwC"}else{"Clr "};
    if f.contains_key(color_key){
        s.set_color(false,color(f,color_key).ok_or(BAD_FX)?);
        if !matches!(f.get(color_key),Some(Field::Object(class,_))if class=="RGBC"||class=="RGBColor"){
            b.warn("已将非 RGB 效果色近似转换成 RGB");
        }
    }
    s.global=(shade||bevel)&&flag(f,"uglg",s.global);
    s.angle=number(f,if shade||bevel{"lagl"}else{"Angl"},s.angle).clamp(-360.,360.);
    s.size=number(f,if kind==Kind::Stroke{"Sz  "}else{"blur"},s.size).clamp(0.,512.);
    s.distance=number(f,"Dstn",s.distance).clamp(0.,2048.);
    s.antialias=flag(f,if bevel{"antialiasGloss"}else{"AntA"},s.antialias);
    s.noise=amount(f,"Nose",s.noise).clamp(0.,1.);
    s.spread=amount(f,"Ckmt",s.spread).clamp(0.,1.);
    s.range=amount(f,"Inpr",s.range).clamp(0.01,1.);
    s.curve=curve_points(f,if kind==Kind::Satin{"MpgS"}else{"TrnS"});
    s.invert=flag(f,"Invr",false);
    s.knockout=flag(f,"layerConceals",true);
    if kind==Kind::Stroke{
        s.side=match get(f,"Styl"){Some("InsF")=>Side::Inside,Some("CtrF")=>Side::Center,_=>Side::Outside};
    }
    if glow{
        s.precise=get(f,"GlwT")==Some("PrBL");
        s.source=if get(f,"glwS")==Some("SrcC"){Source::Center}else{Source::Edge};
        s.jitter=amount(f,"ShdN",0.).clamp(0.,1.);
    }
    if bevel{
        s.bevel=match get(f,"bvlS"){
            Some("OtrB")=>Bevel::Outer,Some("Embs")=>Bevel::Emboss,Some("PlEb")=>Bevel::Pillow,
            Some("strokeEmboss")=>Bevel::Stroke,_=>Bevel::Inner,
        };
        s.technique=match get(f,"bvlT"){Some("PrBL")=>Technique::Hard,Some("Slmt")=>Technique::Soft,_=>Technique::Smooth};
        s.invert=get(f,"bvlD")==Some("Out ");
        s.light_blend=read_mode(f,"hglM",s.light_blend);
        s.highlight=amount(f,"hglO",s.highlight).clamp(0.,1.);
        if f.contains_key("hglC"){s.set_color(true,color(f,"hglC").ok_or(BAD_FX)?);}
        s.altitude=number(f,"Lald",s.altitude).clamp(0.,90.);
        s.depth=amount(f,"srgR",s.depth).clamp(0.01,10.);
        s.soften=number(f,"Sftn",0.).clamp(0.,64.);
        s.shape_enabled=flag(f,"useShape",false);
        s.shape_antialias=flag(f,"AntA",true);
        s.shape_curve=curve_points(f,"MpgS");
        s.relief=flag(f,"useTexture",f.contains_key("Ptrn"));
        s.texture_invert=flag(f,"InvT",false);
        s.texture_depth=amount(f,"textureDepth",amount(f,"textureDepth ",1.)).clamp(-1000.,1000.);
    }
    s.scale=amount(f,"Scl ",1.).clamp(0.01,20.);
    s.align=flag(f,"Algn",true);
    let needs_pattern=kind==Kind::PatternOverlay||kind==Kind::Stroke&&get(f,"PntT")==Some("Ptrn")||bevel&&s.relief;
    if let Some(field)=f.get("Ptrn").filter(|_|needs_pattern||bevel){
        let tile=pool.find(field).ok_or(BAD_FX)?;
        let width=f64::from(tile.size[0]);let base=width.min(512.);
        s.swatch=Some(tile.sample(b)?);
        s.scale=(amount(f,"Scl ",1.)*width/base).clamp(0.01,20.);
        s.pattern_size=Some(base);
        s.pattern=Pattern::Custom;
        if kind==Kind::PatternOverlay{s.size=base;}
        if !bevel{s.paint=Paint::Pattern;}
        if f.contains_key("phase"){
            let [x,y]=coords(f,"phase");
            s.phase=Some(fx::Phase{x,y});
        }
    }else if needs_pattern{return Err(BAD_FX.into());}
    else if let Some(g)=object(f,"Grad"){
        let mut r=gradient::parse(g)?;
        r.method=gradient::method(f);
        let sampler=r.sampler()?;
        let [r0,g0,b0,_]=sampler.color(0.);
        let [r1,g1,b1,_]=sampler.color(1.);
        s.set_color(false,[r0,g0,b0]);s.set_color(true,[r1,g1,b1]);
        s.ramp=Some(Arc::new(serde_json::to_value(&r).map_err(|_|BAD_FX)?));
        s.paint=Paint::Gradient;
        s.gradient=match get(f,"Type"){
            Some("Rdl ")=>Gradient::Radial,Some("Rflc")=>Gradient::Reflected,
            Some("Angl")=>Gradient::Angle,Some("Dmnd")=>Gradient::Diamond,_=>Gradient::Linear,
        };
        s.invert=flag(f,"Rvrs",false);s.dither=flag(f,"Dthr",false);
        [s.x,s.y]=coords(f,"Ofst").map(|v|(v/100.).clamp(-2.,2.));
    }else if kind==Kind::GradientOverlay||kind==Kind::Stroke&&get(f,"PntT")==Some("GrFl"){
        return Err(BAD_FX.into());
    }
    s.validate()?;
    Ok(s)
}
