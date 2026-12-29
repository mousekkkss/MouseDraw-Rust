//! Photoshop 5–7 binary effects. Consulted only when no object-based
//! appearance exists, so an old compatibility copy cannot double the effect.
use super::*;
use std::io::Cursor;
type Stream<'a>=Input<Cursor<&'a [u8]>>;
const INVALID:&str="旧式 Photoshop 图层效果记录无效";
fn scalar(r:&mut Stream<'_>)->Res<f64>{Ok(f64::from(r.u32()? as i32)/65536.)}
fn opacity(r:&mut Stream<'_>)->Res<f64>{Ok(f64::from(r.u8()?)/255.)}
fn mode(r:&mut Stream<'_>)->Res<Blend>{
    if r.array::<4>()?!=*b"8BIM"{return Err(INVALID.into());}
    blend(r.array()?).ok_or_else(||INVALID.into())
}
fn read_color(r:&mut Stream<'_>)->Res<[u16;3]>{
    let space=r.u16()?;
    let (a,b,c,d)=(r.u16()?,r.u16()?,r.u16()?,r.u16()?);
    let unit=|n:u16|f64::from(n)/65535.;
    let word=|n:f64|(n.clamp(0.,1.)*65535.).round()as u16;
    Ok(match space{
        0=>[a,b,c],
        1=>hsb(unit(a),unit(b),unit(c)).map(word),
        2=>[a,b,c].map(|n|mousedraw_canvas::mul(n,d)),
        7=>lab(f64::from(a)/100.,f64::from(b as i16)/100.,f64::from(c as i16)/100.).map(word),
        8=>[word(f64::from(a)/10000.);3],
        _=>return Err(INVALID.into()),
    })
}
fn read_entry(key:[u8;4],r:&mut Stream<'_>)->Res<Step>{
    let kind=match &key{
        b"dsdw"=>Kind::DropShadow,b"isdw"=>Kind::InnerShadow,
        b"oglw"=>Kind::OuterGlow,b"iglw"=>Kind::InnerGlow,
        b"bevl"=>Kind::Bevel,b"sofi"=>Kind::ColorOverlay,
        _=>return Err(INVALID.into()),
    };
    let mut s=Step::new(kind);
    let version=r.u32()?;
    if version>2{return Err(INVALID.into());}
    match kind{
        Kind::Bevel=>{
            s.angle=scalar(r)?.clamp(-360.,360.);
            s.depth=(scalar(r)?/100.).clamp(0.01,10.);
            s.size=scalar(r)?.clamp(0.,512.);
            s.light_blend=mode(r)?;s.blend=mode(r)?;
            s.set_color(true,read_color(r)?);s.set_color(false,read_color(r)?);
            s.bevel=match r.u8()?{
                1=>fx::Bevel::Outer,3=>fx::Bevel::Emboss,
                4=>fx::Bevel::Pillow,5=>fx::Bevel::Stroke,_=>fx::Bevel::Inner,
            };
            s.highlight=opacity(r)?;s.opacity=opacity(r)?;
            s.enabled=r.u8()?!=0;s.global=r.u8()?!=0;s.invert=r.u8()?!=0;
            if r.remaining()==20{r.skip(20)?;}
        }
        Kind::ColorOverlay=>{
            s.blend=mode(r)?;s.set_color(false,read_color(r)?);
            s.opacity=opacity(r)?;s.enabled=r.u8()?!=0;
            if r.remaining()==10{r.skip(10)?;}
        }
        _=>{
            let shadow=matches!(kind,Kind::DropShadow|Kind::InnerShadow);
            s.size=scalar(r)?.clamp(0.,512.);
            r.skip(4)?;
            if shadow{
                s.angle=scalar(r)?.clamp(-360.,360.);
                s.distance=scalar(r)?.clamp(0.,2048.);
            }
            s.set_color(false,read_color(r)?);s.blend=mode(r)?;s.enabled=r.u8()?!=0;
            if shadow{s.global=r.u8()?!=0;}
            s.opacity=opacity(r)?;
            if kind==Kind::InnerGlow&&r.remaining()==11{
                s.source=if r.u8()?==0{fx::Source::Center}else{fx::Source::Edge};
            }
            if r.remaining()==10{r.skip(10)?;}
        }
    }
    if r.remaining()!=0{return Err(INVALID.into());}
    s.validate()?;
    Ok(s)
}
pub(super) fn parse(raw:&[u8],b:&mut Budget<'_>)->Res<Style>{
    if raw.len()>65536{return Err(INVALID.into());}
    let mut stream=Stream::new(Cursor::new(raw))?;
    if stream.u16()?!=0{return Err(INVALID.into());}
    let count=stream.u16()?as usize;
    if !(1..=fx::MAX_EFFECTS+1).contains(&count){return Err(INVALID.into());}
    let mut style=Style::default();
    for _ in 0..count{
        if stream.array::<4>()?!=*b"8BIM"{return Err(INVALID.into());}
        let tag=stream.array::<4>()?;
        let length=stream.u32()?;
        stream.section(u64::from(length),1,|r|{
            if tag==*b"cmnS"{
                if length!=7||r.u32()?!=0{return Err(INVALID.into());}
                style.enabled=r.u8()?!=0;
                return Ok(());
            }
            let mut s=read_entry(tag,r)?;
            s.id=style.free_id();
            if s.global{style.angle=s.angle;}
            style.items.push(s);
            Ok(())
        })?;
    }
    if stream.remaining()>3||stream.bytes(stream.remaining()as usize)?.iter().any(|&v|v!=0){return Err(INVALID.into());}
    style.items.sort_by_key(|s|s.kind);
    style.validate()?;
    b.warn("已把旧式 Photoshop 效果转换为可编辑图层样式，请核对边缘与光源");
    Ok(style)
}

#[test]
fn legacy_shadow_reads_signed_angles_and_full_color_precision(){
    let mut data=b"\0\0\0\x028BIMcmnS\0\0\0\x07\0\0\0\0\x01\0\0".to_vec();
    data.extend_from_slice(b"8BIMdsdw\0\0\0\x29");
    for n in [0i32,6<<16,0,-24<<16,5<<15]{data.extend_from_slice(&n.to_be_bytes());}
    for n in [0u16,1,65534,329,0]{data.extend_from_slice(&n.to_be_bytes());}
    data.extend_from_slice(b"8BIMmul \x01\0\x80");
    let ctx=Context::standalone();let mut b=Budget::new(8<<20,&ctx).unwrap();
    let style=parse(&data,&mut b).unwrap();
    let s=&style.items[0];
    assert!(style.enabled&&s.enabled);
    assert_eq!(s.color_words(false),[1,65534,329]);assert_eq!(s.angle,-24.);
    assert_eq!(s.distance,2.5);assert_eq!(s.size,6.);assert_eq!(s.blend,Blend::Multiply);
    assert!(parse(&data[..data.len()-1],&mut b).is_err());
}
