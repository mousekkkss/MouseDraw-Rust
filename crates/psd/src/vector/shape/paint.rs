//! Two-stop shape gradients are aligned to the geometry. Unlike a normal
//! fill layer this recipe is independent of the document's dimensions.
use super::*;
use mousedraw_fill::{Method,Ramp,Type};
use styles::gradient;

pub(super) fn encode(c:&Curve)->Vec<u8>{
    let first=path::exact(&c.fill,c.style.fill16);
    let gradient=c.filled&&c.style.ink!=Fill::Solid;
    if !gradient&&(!c.filled||c.opacity==1.){
        let mut data=b"SoCo".to_vec();
        add_descriptor(&mut data,"null",&solid(first));
        return data;
    }
    let second=if gradient{path::exact(&c.style.second,c.style.second16)}else{first};
    let mut ramp=Ramp::pair(first,second);
    ramp.name="MouseDraw".into();
    for stop in &mut ramp.opacity{stop.opacity=c.opacity;}
    let kind=if c.style.ink==Fill::Radial{"Rdl "}else{"Lnr "};
    let fields=Fields::from([
        ("Grad".into(),gradient::native(&ramp)),
        ("gradientsInterpolationMethod".into(),gradient::interpolation(Method::Classic)),
        ("Type".into(),Field::choice("GrdT",kind)),
        ("Angl".into(),Field::Unit(*b"#Ang",-c.style.angle)),
        ("Algn".into(),Field::Bool(true)),
        ("Scl ".into(),Field::Unit(*b"#Prc",100.)),
        ("Dthr".into(),Field::Bool(false)),
        ("Rvrs".into(),Field::Bool(false)),
    ]);
    let mut data=b"GdFl".to_vec();
    add_descriptor(&mut data,"null",&fields);
    data
}
pub(super) fn decode(raw:&[u8],s:&mut path::Style)->Option<f64>{
    let (key,payload)=raw.split_at_checked(4)?;
    let (_,fields)=desc::Reader::new(payload).descriptor()?;
    if key==b"SoCo"{
        s.fill16=Some(styles::color(&fields,"Clr ")?);
        return Some(1.);
    }
    if key!=b"GdFl"{return None;}
    let ramp=gradient::parse(styles::object(&fields,"Grad")?).ok()?;
    if ramp.style!=Type::Solid||ramp.colors.len()!=2||ramp.colors.iter().any(|stop|stop.link.is_some()){return None;}
    let opacity=ramp.opacity.first().map_or(1.,|s|s.opacity);
    if ramp.opacity.iter().any(|v|(v.opacity-opacity).abs()>1e-8){return None;}
    let mut colors=[ramp.colors[0].value(),ramp.colors[1].value()];
    if bool_field(&fields,"Rvrs",false)?{colors.reverse();}
    s.fill16=Some(colors[0]);
    if colors[0]==colors[1]{return Some(opacity);}
    if !bool_field(&fields,"Algn",true)?||(desc::number(&fields,"Scl ",100.)?-100.).abs()>1e-6||
        (desc::number(&fields,"gradientAspectRatio",1.)?-1.).abs()>1e-6||
        ramp.colors[0].stop.at!=0.||ramp.colors[1].stop.at!=1.||
        (ramp.colors[0].stop.mid-0.5).abs()>1e-6||gradient::method(&fields)!=Method::Classic||
        ramp.smoothness.abs()>1e-6{return None;}
    if let Some(p)=styles::object(&fields,"Ofst")&&
        (desc::number(p,"Hrzn",0.)?.abs()>1e-6||desc::number(p,"Vrtc",0.)?.abs()>1e-6){return None;}
    s.ink=match desc::get(&fields,"Type"){
        Some("Lnr ")|None=>Fill::Linear,Some("Rdl ")=>Fill::Radial,_=>return None,
    };
    s.angle=-desc::number(&fields,"Angl",0.)?;
    s.second16=Some(colors[1]);s.second=path::hex(colors[1]);
    Some(opacity)
}
