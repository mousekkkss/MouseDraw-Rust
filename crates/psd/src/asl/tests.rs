use super::*;
use mousedraw_style::{Band,Gate,Kind,Paint,Pattern,Swatch,Knockout};
use std::sync::Arc;
const CAP:usize=48<<20;

fn fixture()->Entry{
    let mut style=Style{channels:[true,false,true],knockout:Knockout::Deep,..Style::default()};
    style.blend_if.insert(Band::Blue,Gate{source:[5,99,155,232],under:[3,12,223,255]});
    for kind in [Kind::Bevel,Kind::InnerGlow,Kind::Satin,Kind::DropShadow,Kind::Stroke,Kind::DropShadow,Kind::GradientOverlay]{
        style.add(kind).unwrap();
    }
    style.items[1].set_color(false,[37,1944,59997]);
    let tile=Swatch::new(2,1,&[[123,456,789,0],[16,1124,5555,36663]]).unwrap();
    style.items[2].paint=Paint::Pattern;
    style.items[2].pattern=Pattern::Custom;
    style.items[2].swatch=Some(Arc::new(tile));
    Entry{name:"临摹 · 画框".into(),id:"style-4".into(),style,opacity:54321,fill:12345,blend:Blend::VividLight}
}
#[test]
fn layered_library_uses_native_multi_effects_and_patterns(){
    let ctx=Context::standalone();
    let item=fixture();
    let bytes=encode(std::slice::from_ref(&item),CAP,&ctx).unwrap();
    assert!(bytes.starts_with(MAGIC));
    let (list,warnings)=decode(&bytes,CAP,&ctx).unwrap();
    assert!(warnings.is_empty(),"{warnings:?}");
    assert_eq!(list.len(),1);
    let a=&list[0];
    assert_eq!(a.name,item.name);assert_eq!(a.id,item.id);
    assert_eq!((a.opacity,a.fill,a.blend),(item.opacity,item.fill,item.blend));
    assert_eq!(a.style,item.style);
    let mut input=&bytes[8..];
    let pool=block(&mut input).unwrap();
    assert!(pool.len()>120);
    input=&input[4..];
    let row=block(&mut input).unwrap();
    let mut reader=Reader::new(row);
    let (class,head)=reader.descriptor().unwrap();
    assert_eq!(class,"null");
    let (_,mut body)=reader.descriptor().unwrap();
    let effects=styles::object(&body,"Lefx").unwrap();
    assert!(matches!(effects.get("dropShadowMulti"),Some(Field::List(v)) if v.len()==2));
    assert!(styles::object(effects,"FrFX").unwrap().contains_key("Ptrn"));
    // A third-party reader needs only native fields. Drop our ordering data.
    body.remove(exact::KEY);
    let mut raw=Vec::new();
    descriptor::write(&mut raw,"null",&head);
    descriptor::write(&mut raw,"Styl",&body);
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut patterns=Pool::default();patterns.collect(pool,&mut b).unwrap();
    let (value,part)=entry(&raw,0,&patterns,&mut b).unwrap();
    assert_eq!(part,Part::Full);
    assert_eq!(value.style.items.len(),7);
    assert_eq!(value.style.channels,[true,false,true]);
    assert_eq!(value.style.blend_if,item.style.blend_if);
    assert_eq!(value.style.knockout,Knockout::Deep);
    let stroke=value.style.items.iter().find(|s|s.kind==Kind::Stroke).unwrap();
    assert_eq!(stroke.swatch,item.style.items[2].swatch);
    assert!(value.style.items.iter().any(|s|s.color_words(false)==[37,1944,59997]));
}
#[test]
fn effects_and_blend_presets_do_not_export_unselected_settings(){
    let ctx=Context::standalone();
    let raw=encode_parts(&[(fixture(),Part::Effects),(fixture(),Part::Blend)],CAP,&ctx).unwrap();
    let (items,warnings)=decode_parts(&raw,CAP,&ctx).unwrap();
    assert!(warnings.is_empty(),"{warnings:?}");
    assert_eq!((items[0].1,items[1].1),(Part::Effects,Part::Blend));
    assert_eq!(items[0].0.opacity,ONE);
    assert_eq!(items[0].0.style.channels,[true;3]);
    assert!(items[1].0.style.items.is_empty());
    assert_eq!(items[1].0.blend,Blend::VividLight);
}
#[test]
fn stale_private_data_never_overrides_foreign_changes(){
    let ctx=Context::standalone();
    let mut raw=encode(&[fixture()],CAP,&ctx).unwrap();
    let key=b"masterFXSwitchbool";
    let n=raw.windows(key.len()).position(|v|v==key).unwrap()+key.len();
    assert_eq!(raw[n],1);raw[n]=0;
    let (items,warnings)=decode(&raw,CAP,&ctx).unwrap();
    assert!(!items[0].style.enabled);
    assert!(!warnings.is_empty());
    assert!(decode(&raw[..raw.len()-1],CAP,&ctx).is_err());
    assert!(decode(&raw,2048,&ctx).is_err());
    let mut unsupported=fixture();
    unsupported.style.add(Kind::Watercolor).unwrap();
    assert!(encode(&[unsupported],CAP,&ctx).unwrap_err().contains(".mdstyle"));
}
