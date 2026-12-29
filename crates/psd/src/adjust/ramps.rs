use super::*;
use tone::{Rgb,Stop,MAX,word as code};

pub(super) fn xyz([x,y,z]:[f64;3])->Rgb{
    // D50 XYZ to linear sRGB with Bradford white point adaptation.
    let linear=[
        3.1338561*x-1.6168667*y-0.4906146*z,
        -0.9787684*x+1.9161415*y+0.0334540*z,
        0.0719453*x-0.2289914*y+1.4052427*z,
    ];
    linear.map(|u|code(MAX*if u<=0.0031308{12.92*u}else{1.055*u.powf(1./2.4)-0.055}))
}
pub(super) fn rgb(p:&mut Slice<'_>)->Option<Rgb>{
    let model=p.n()?;
    let [a,b,c,d]=[p.n()?,p.n()?,p.n()?,p.n()?];
    Some(match model{
        0=>[a,b,c],
        1=>{
            let h=a as f64*6./MAX;
            let value=c as f64;
            let delta=value*b as f64/MAX;
            [0.,4.,2.].map(|k|{
                let t=(h+k)%6.;
                code(value-delta*t.min(4.-t).clamp(0.,1.))
            })
        }
        2=>[a,b,c].map(|n|mousedraw_canvas::mul(n,d)),
        7=>{
            let y=(a as f64*0.01+16.)/116.;
            let lab=|v:f64|if v>6./29.{v.powi(3)}else{(v-4./29.)*108./841.};
            xyz([0.96422*lab(y+b as i16 as f64/50000.),lab(y),0.82521*lab(y-c as i16 as f64/20000.)])
        }
        8=>[code(a as f64*MAX/10000.);3],
        _=>return None,
    })
}
pub(super) fn color(p:&mut Pack,c:Rgb){
    p.n(0);for n in c{p.n(n);}p.n(0);
}
fn place(p:&mut Slice<'_>)->Option<(u16,u16)>{
    let pos=p.big()?;let mid=p.big()?;
    if pos>4096||mid>100{return None;}
    Some((code(pos as f64*MAX/4096.),code(mid as f64*65536./100.)))
}
fn sample(stops:&[Stop],at:u16)->Stop{
    let i=stops.partition_point(|s|s.at<=at);
    let mut a=stops[i.saturating_sub(1)];
    let b=stops[i.min(stops.len()-1)];
    if a.at<b.at{
        let t=(at-a.at) as f64/(b.at-a.at) as f64;
        let m=a.mid.clamp(1,65535) as f64/65536.;
        let u=if t<m{0.5*t/m}else{0.5+0.5*(t-m)/(1.-m)};
        let mix=|x:u16,y:u16|code((1.-u)*x as f64+u*y as f64);
        a.color=std::array::from_fn(|i|mix(a.color[i],b.color[i]));
        a.opacity=mix(a.opacity,b.opacity);
    }
    a.at=at;a.mid=32768;a
}
fn combine(mut colors:Vec<Stop>,alpha:Vec<Stop>)->Option<Vec<Stop>>{
    if colors.windows(2).chain(alpha.windows(2)).any(|s|s[0].at>s[1].at){return None;}
    if alpha.is_empty(){return Some(colors);}
    if alpha.iter().all(|s|s.opacity==alpha[0].opacity){
        for s in &mut colors{s.opacity=alpha[0].opacity;}
        return Some(colors);
    }
    if colors.len()==alpha.len()&&colors.iter().zip(&alpha).all(|(a,b)|(a.at,a.mid)==(b.at,b.mid)){
        for (s,a) in colors.iter_mut().zip(alpha){s.opacity=a.opacity;}
        return Some(colors);
    }
    // Photoshop has independent opacity controls. Insert each midpoint
    // where the color or alpha slope changes into a common linear ramp.
    let mut set=std::collections::BTreeSet::new();
    for plane in [&colors,&alpha]{
        for s in plane{set.insert(s.at);}
        for s in plane.windows(2){
            if s[0].mid!=32768{
                let d=u32::from(s[1].at-s[0].at);
                let mid=(u32::from(s[0].mid)*d+32768)/65536;
                set.insert(s[0].at.saturating_add(mid as u16));
            }
        }
    }
    if !(2..=256).contains(&set.len()){return None;}
    Some(set.into_iter().map(|at|Stop{opacity:sample(&alpha,at).opacity,..sample(&colors,at)}).collect())
}
pub(super) fn read(p:&mut Slice<'_>,a:&mut Adjustment)->Option<()>{
    let version=p.n()?;
    if !matches!(version,1|3){return None;}
    a.reverse=p.flag()?;a.dither=p.flag()?;
    if version==3{p.take(4)?;}
    let count=p.big()? as usize;
    if count>16384{return None;}
    p.take(count*2)?;
    let n=p.n()?;
    if !(2..=256).contains(&n){return None;}
    let mut colors=Vec::new();let mut alpha=Vec::new();
    for _ in 0..n{
        let (at,mid)=place(p)?;
        let color=rgb(p)?;
        p.take(2)?;
        colors.push(Stop{at,mid,..Stop::new(at,color)});
    }
    let n=p.n()?;
    if n>256{return None;}
    for _ in 0..n{
        let (at,mid)=place(p)?;
        let opacity=word(u8::try_from(p.n()?).ok()?);
        alpha.push(Stop{at,mid,color:[0;3],opacity});
    }
    p.version(2)?;p.n()?;p.n()?;
    if p.n()?!=0{return None;}
    a.stops=combine(colors,alpha)?;
    a.fg=a.stops.first()?.color;a.bg=a.stops.last()?.color;
    Some(())
}
pub(super) fn write(p:&mut Pack,a:&Adjustment){
    p.n(1);p.byte(a.reverse);p.byte(a.dither);
    p.big(1);p.n(0);
    for opacity in [false,true]{
        p.n(a.stops.len()as u16);
        for s in &a.stops{
            p.big((s.at as f64*4096./MAX).round()as u32);
            p.big((s.mid as f64*100./65536.).round()as u32);
            if opacity{p.n(u16::from(byte(s.opacity)));}
            else{color(p,s.color);p.n(0);}
        }
    }
    for n in [2,0,32,0]{p.n(n);}
    p.big(0);p.big(0);p.big(4096);p.n(3);
    for n in [0,32768]{for _ in 0..4{p.n(n);}}
    p.big(0);
}
fn original(raw:&[u8])->Option<Adjustment>{
    use base64::{Engine,engine::general_purpose::STANDARD};
    const PREFIX:&[u8]=b"# MouseDraw-tone-v1 ";
    let offset=raw.len().saturating_sub(18000);
    let pos=offset+raw[offset..].windows(PREFIX.len()).rposition(|w|w==PREFIX)?;
    let fields=std::str::from_utf8(&raw[pos+PREFIX.len()..]).ok()?;
    let mut words=fields.split_ascii_whitespace();
    let expected=words.next()?.parse::<u32>().ok()?;
    let payload=words.next()?;
    if words.next().is_some()||payload.len()>16384{return None;}
    let mut crc=flate2::Crc::default();crc.update(&raw[..pos]);
    if crc.sum()!=expected{return None;}
    let bytes=STANDARD.decode(payload).ok()?;
    let value=serde_json::from_slice(&bytes).ok()?;
    let a=tone::legacy(&value).ok()?;
    matches!(a.command,94|95).then_some(a)
}
pub(super) fn lookup(p:&mut Slice<'_>,mut a:Adjustment,free:usize)->Option<Adjustment>{
    p.version(1)?;
    let data=p.fields()?;
    if descriptor::get(&data,"LUTFormat").is_some_and(|s|s!="LUTFormatCUBE"){return None;}
    if ["tableOrder","dataOrder"].iter().any(|key|
        descriptor::get(&data,key).is_some_and(|v|v!="rgbOrder")){return None;}
    let Field::Data(bytes)=data.get("LUT3DFileData")?else{return None;};
    if let Some(a)=original(bytes){return Some(a);}
    let text=std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
    let size=text.lines().find_map(|line|{
        let mut fields=line.trim_start_matches('\u{feff}').split_ascii_whitespace();
        if fields.next()==Some("LUT_3D_SIZE"){fields.next()?.parse::<usize>().ok()}else{None}
    })?;
    if !(2..=100).contains(&size)||size.pow(3)*8>free/2{return None;}
    let name=descriptor::get(&data,"Nm  ").unwrap_or("颜色查找");
    let cube=tone::Cube::read(text,name).ok()?;
    a.cube=Some(Arc::new(cube));
    Some(a)
}
fn lattice(program:&Program,ctx:&Context)->Res<tone::Cube>{
    let n=33usize;
    let mut pixels=Vec::with_capacity(n.pow(3));
    for b in 0..n{
        ctx.checkpoint()?;
        for g in 0..n{for r in 0..n{
            let [r,g,b]=[r,g,b].map(|i|code(i as f64*MAX/(n-1) as f64));
            let [red,green,blue,_]=program.apply([r,g,b,65535],0,0);
            pixels.push([red,green,blue]);
        }}
    }
    Ok(tone::Cube{name:program.settings.name().into(),size:n,pixels})
}
pub(super) fn cube(p:&mut Pack,program:&Program,ctx:&Context)->Res<()>{
    let generated;
    let cube=if program.settings.command==89&&let Some(cube)=&program.settings.cube{
        cube.as_ref()
    }else{
        generated=lattice(program,ctx)?;
        &generated
    };
    let bytes=cube.write()?.into_bytes();
    p.n(1);
    let mut fields=Fields::from([
        ("lookupType".into(),Field::choice("colorLookupType","3DLUT")),
        ("Nm  ".into(),Field::Text(program.settings.name().into())),
        ("Dthr".into(),Field::Bool(false)),("LUTFormat".into(),Field::choice("LUTFormatType","LUTFormatCUBE")),
        ("LUT3DFileData".into(),Field::Data(bytes)),("LUT3DFileName".into(),Field::Text("MouseDraw.cube".into()))
    ]);
    for k in ["dataOrder","tableOrder"]{fields.insert(k.into(),Field::choice("colorLookupOrder","rgbOrder"));}
    p.fields(&fields);
    Ok(())
}
