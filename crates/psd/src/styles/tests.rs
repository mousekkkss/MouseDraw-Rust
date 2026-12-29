use super::*;
use std::io::Cursor;
use mousedraw_canvas::style as appearance;
use fx::{Band,Gate,Knockout,Pattern};
const CAP:usize=48<<20;
fn save(doc:&Document,f:Format)->(Vec<u8>,Vec<String>){
    let mut output=Cursor::new(Vec::new());
    let notes=write(&mut output,doc,f,CAP,&Context::standalone()).unwrap();
    (output.into_inner(),notes)
}
fn load(raw:&[u8])->Imported{
    read(Cursor::new(raw),Mode::Layers,CAP,&Context::standalone()).unwrap()
}
fn strip(raw:&mut [u8],key:&[u8;4]){
    let mut marker=*b"8BIMZZZZ";
    marker[4..].copy_from_slice(key);
    let i=raw.windows(8).position(|v|v==marker).unwrap();
    raw[i+4..i+8].copy_from_slice(b"ZZZZ");
}
fn add(doc:&mut Document,model:&fill::Spec,pattern:Option<&Tiles>){
    let ctx=Context::standalone();
    let mut w=fill::Work::new(&ctx,CAP);
    let mut spec=model.clone();
    if let Some(tile)=pattern{fill::embed(doc,&mut spec,tile,&mut w).unwrap();}
    let pixels=fill::draw(doc.dimensions(),doc.depth,&spec,pattern,&mut w).unwrap();
    doc.active_mut().pixels=pixels;fill::save(doc.active_mut(),&spec).unwrap();
}
fn doc()->Document{
    let mut d=Document::new(12,8,Depth::Sixteen).unwrap();
    d.paper=None;
    d
}
#[test]
fn extension_budget_failure_preserves_the_standard_controls(){
    let mut d=doc();
    add(&mut d,&fill::Spec::solid([1,2214,33114]),None);
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut plan=Plan::default();
    let mut style=Style::default();
    style.add(Kind::ColorOverlay).unwrap();
    let mut row=Row::default();
    b.free=1024;
    surface::encode(&style,false,&mut plan,&mut row,&mut b).unwrap();
    assert!(row.blocks.iter().any(|(k,_)|k==b"lfx2"));
    assert!(!row.blocks.iter().any(|(k,_)|k==b"mDsx"));
    b.free=128;
    let tags=material::encode(&d,d.active_layer(),&mut plan.pool,&mut b).unwrap();
    assert!(tags.iter().any(|(k,_)|k==b"SoCo"));
    assert!(!tags.iter().any(|(k,_)|k==b"mDfi"));
    assert_eq!(b.warnings.len(),2);
}
#[test]
fn bad_old_pattern_tail_does_not_cancel_a_save_or_duplicate_a_swatch(){
    let mut d=doc();
    let mut tile=Tiles::default();
    tile.row_mut(0,0,2).copy_from_slice(&[[1,17,378,24817],[111,4215,41920,65535]]);
    let spec=fill::Spec::swatch(fill::Swatch::new("校验".into(),[2,1]));
    add(&mut d,&spec,Some(&tile));
    let (raw,notes)=save(&d,Format::Psd);
    assert!(notes.is_empty(),"{notes:?}");
    let i=raw.windows(8).position(|k|k==b"8BIMPatt").unwrap()+8;
    let len=u32::from_be_bytes(raw[i..i+4].try_into().unwrap())as usize;
    let mut original=raw[i+4..i+4+len].to_vec();
    original.extend_from_slice(&u32::MAX.to_be_bytes());
    let key="psd.block.0.1.Patt";
    d.assets.insert(key.into(),original.into());
    d.metadata.insert(extra::TAGS.into(),serde_json::json!([key]).to_string().into());
    let (fresh,notes)=save(&d,Format::Psd);
    assert!(notes.iter().any(|v|v.contains("旧图案")),"{notes:?}");
    assert_eq!(fresh.windows(8).filter(|k|*k==b"8BIMPatt").count(),1);
    let j=fresh.windows(8).position(|k|k==b"8BIMPatt").unwrap()+8;
    assert_eq!(&fresh[j..j+4+len],&raw[i..i+4+len]);
    let restored=load(&fresh);
    assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
    let s=fill::open(restored.doc.active_layer()).unwrap();
    let ctx=Context::standalone();
    let mut work=fill::Work::new(&ctx,CAP);
    let out=fill::pattern_tile(&restored.doc,&s,&mut work).unwrap().unwrap();
    assert_eq!(out.pixel(0,0),tile.pixel(0,0));
    assert_eq!(out.pixel(1,0),tile.pixel(1,0));
}
#[test]
fn native_solid_and_elliptical_gradient_have_word_color_and_reciprocal_geometry(){
    let mut d=doc();
    let mut ramp=fill::Ramp::pair([23,54,999],[42140,53211,202]);
    ramp.method=fill::Method::Linear;
    ramp.opacity[0].opacity=0.3125;
    let mut gradient=fill::Spec::new(d.dimensions(),ramp);
    gradient.kind=fill::Kind::Radial;
    gradient.reverse=true;
    gradient.set_line([3.,4.].into(),[8.,2.].into(),Some(0.75));
    let solid=fill::Spec::solid([13,1490,53459]);
    for (model,tag) in [(&solid,b"SoCo"),(&gradient,b"GdFl")]{
        add(&mut d,model,None);
        for format in [Format::Psd,Format::Psb]{
            let (mut raw,notes)=save(&d,format);
            assert!(notes.is_empty(),"{notes:?}");
            assert!(raw.windows(4).any(|k|k==tag));
            let restored=load(&raw);
            assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
            let exact=fill::open(restored.doc.active_layer()).unwrap();
            assert_eq!(&exact,model);
            strip(&mut raw,b"mDfi");
            let decoded=load(&raw).doc;
            let parsed=fill::open(decoded.active_layer()).unwrap();
            assert_eq!(parsed.fill,model.fill);
            assert_eq!(parsed.kind,model.kind);
            assert_eq!(parsed.ramp.colors[0].value(),model.ramp.colors[0].value());
            assert_eq!(parsed.ramp.method,model.ramp.method);
            assert!(parsed.start.distance(model.start)<1e-8);
            assert!(parsed.end.distance(model.end)<1e-8);
            assert!(parsed.axis.distance(model.axis)<1e-8);
            assert_eq!(decoded.active_layer().pixels.pixel(2,5),d.active_layer().pixels.pixel(2,5));
        }
    }
}
#[test]
fn native_pattern_links_to_a_single_lossless_swatch(){
    let mut d=doc();
    let mut tile=Tiles::default();
    let colors=[[76,288,1476,0],[762,65252,63999,199],[2,4,20643,ONE]];
    tile.row_mut(0,0,3).copy_from_slice(&colors);
    let mut model=fill::Spec::swatch(fill::Swatch::new("图案".into(),[3,1]));
    model.translate(2.,1.);
    model.scale_angle(6.,45.);
    add(&mut d,&model,Some(&tile));
    let mut style=Style::default();
    style.add(Kind::PatternOverlay).unwrap();
    style.items[0].pattern=Pattern::Custom;
    style.items[0].swatch=Some(Arc::new(fx::Swatch::new(3,1,&colors).unwrap()));
    appearance::write(d.active_mut(),&style).unwrap();
    let (mut raw,notes)=save(&d,Format::Psb);
    assert!(notes.is_empty(),"{notes:?}");
    assert_eq!(raw.windows(8).filter(|s|*s==b"8BIMPatt").count(),1);
    assert_eq!(appearance::read(load(&raw).doc.active_layer()).unwrap(),Some(style));
    strip(&mut raw,b"mDfi");strip(&mut raw,b"mDsx");
    let restored=load(&raw);
    assert!(restored.warnings.is_empty(),"{:?}",restored.warnings);
    let l=restored.doc.active_layer();
    let spec=fill::open(l).unwrap();
    let ctx=Context::standalone();
    let mut w=fill::Work::new(&ctx,CAP);
    let p=fill::pattern_tile(&restored.doc,&spec,&mut w).unwrap().unwrap();
    assert_eq!(p.pixel(0,0),colors[0]);
    assert_eq!(p.pixel(1,0),colors[1]);
    assert_eq!(p.pixel(2,0),colors[2]);
    assert_eq!(spec.start,model.start);
    assert!((spec.angle()-45.).abs()<1e-8);
    let s=appearance::read(l).unwrap().unwrap();
    assert_eq!(s.items[0].swatch.as_ref().unwrap().pixels().unwrap(),colors);
}
#[test]
fn native_multi_effects_channel_flags_and_global_light(){
    let mut d=doc();
    d.active_mut().pixels.row_mut(4,1,12)[0]=[45678,23220,1001,65535];
    let mut style=Style{angle:49.,altitude:37.,channels:[false,true,false],
        knockout:Knockout::Deep,interior_as_group:true,mask_hides_effects:true,clipped_as_group:false,..Style::default()};
    style.blend_if.insert(Band::Gray,Gate{source:[9,44,133,251],under:[4,21,230,243]});
    style.blend_if.insert(Band::Green,Gate{source:[10,42,133,231],under:[6,11,240,245]});
    for kind in [Kind::DropShadow,Kind::Stroke,Kind::Bevel,Kind::DropShadow]{style.add(kind).unwrap();}
    style.items[0].set_color(false,[434,21134,7791]);
    appearance::write(d.active_mut(),&style).unwrap();
    let (mut raw,notes)=save(&d,Format::Psd);
    assert!(notes.is_empty(),"{notes:?}");
    assert!(raw.windows(8).any(|k|k==b"8BIMlmfx"));
    let output=load(&raw);
    assert!(output.warnings.is_empty(),"{:?}",output.warnings);
    assert_eq!(appearance::read(output.doc.active_layer()).unwrap().as_ref(),Some(&style));
    strip(&mut raw,b"mDsx");
    let n=load(&raw);
    let parsed=appearance::read(n.doc.active_layer()).unwrap().unwrap();
    assert_eq!(parsed.items.len(),style.items.len());
    assert_eq!(parsed.knockout,Knockout::Deep);
    assert_eq!(parsed.angle,49.);assert_eq!(parsed.altitude,37.);
    assert_eq!(parsed.channels,style.channels);
    assert_eq!(parsed.blend_if,style.blend_if);
    assert!(parsed.mask_hides_effects&&parsed.interior_as_group&&!parsed.clipped_as_group);
    assert_eq!(parsed.items[2].color_words(false),[434,21134,7791]);
}
#[test]
fn specialised_appearance_and_perspective_recipe_survive_but_stale_recipes_do_not(){
    let mut d=doc();
    let mut spec=fill::Spec::new(d.dimensions(),fill::Ramp::default());
    spec.perspective=Some([1.075,1.01]);
    add(&mut d,&spec,None);
    let mut style=Style::default();
    style.add(Kind::Watercolor).unwrap();
    appearance::write(d.active_mut(),&style).unwrap();
    let (mut raw,notes)=save(&d,Format::Psd);
    assert!(!notes.is_empty());
    assert!(!raw.windows(8).any(|k|k==b"8BIMGdFl"));
    let saved=load(&raw).doc;
    assert_eq!(fill::open(saved.active_layer()).unwrap(),spec);
    assert_eq!(appearance::read(saved.active_layer()).unwrap(),Some(style));
    let offset=raw.windows(4).position(|v|v==b"MFI1").unwrap();
    raw[offset+8]^=1;
    let bad=load(&raw);
    assert!(!bad.warnings.is_empty());
    assert!(fill::open(bad.doc.active_layer()).is_err());
    assert_eq!(bad.doc.active_layer().pixels.pixel(4,4),d.active_layer().pixels.pixel(4,4));
}

#[test]
fn layer_comps_restore_separate_effects_clears_channels_and_shared_patterns(){
    use mousedraw_canvas::history::comps::{Book,Flags};
    let mut d=doc();
    d.active_mut().pixels.row_mut(3,1,12)[0]=[2,19009,11,ONE];
    let mut comps=Book::default();
    comps.add(&mut d,"基础","",Flags::ALL).unwrap();
    let mut first=Style{channels:[true,true,false],..Style::default()};
    first.add(Kind::PatternOverlay).unwrap();
    first.items[0].pattern=Pattern::Custom;
    first.items[0].swatch=Some(Arc::new(fx::Swatch::new(1,1,&[[34,17,19,789]]).unwrap()));
    appearance::write(d.active_mut(),&first).unwrap();
    comps.add(&mut d,"纹理","",Flags::ALL).unwrap();
    let mut second=first.clone();
    second.channels=[false,true,true];
    second.add(Kind::DropShadow).unwrap();
    second.items[0].distance=8.375;
    appearance::write(d.active_mut(),&second).unwrap();
    comps.add(&mut d,"阴影","",Flags::ALL).unwrap();
    comps.save(&mut d).unwrap();
    for mode in [Format::Psd,Format::Psb]{
        let (raw,warnings)=save(&d,mode);
        assert!(warnings.is_empty(),"{warnings:?}");
        let loaded=load(&raw);
        assert!(loaded.warnings.is_empty(),"{:?}",loaded.warnings);
        let book=Book::load(&loaded.doc).unwrap();
        assert_eq!(book.items.len(),3);
        for (comp,expected) in book.items.iter().zip([None,Some(first.clone()),Some(second.clone())]){
            let mut row=loaded.doc.active_layer().clone();
            comp.rows[0].look.as_ref().unwrap().apply(&mut row).unwrap();
            assert_eq!(appearance::read(&row).unwrap(),expected);
        }
        let (again,warnings)=save(&loaded.doc,mode);
        assert!(warnings.is_empty(),"{warnings:?}");
        assert!(load(&again).warnings.is_empty());
        for bytes in [&raw,&again]{
            let at=bytes.windows(8).position(|k|k==b"8BIMPatt").unwrap()+8;
            let size=u32::from_be_bytes(bytes[at..at+4].try_into().unwrap());
            let tile=u32::from_be_bytes(bytes[at+4..at+8].try_into().unwrap());
            assert_eq!(size,4+tile.next_multiple_of(4));
        }
    }
}

#[test]
fn lab_endpoints_cmyk_and_float_color_records_do_not_collapse_to_eight_bits(){
    let convert=|class:&str,pairs:&[(&str,f64)]|{
        let attributes=pairs.iter().map(|&(k,v)|(k.to_owned(),Field::Real(v))).collect();
        let fields=Fields::from([("Clr ".into(),Field::Object(class.into(),attributes))]);
        color(&fields,"Clr ").unwrap()
    };
    for (l,value) in [(0.,0),(100.,65535)]{
        assert_eq!(convert("LbCl",&[("Lmnc",l),("A   ",0.),("B   ",0.)]),[value;3]);
    }
    let gray=convert("LABC",&[("Lmnc",50.),("A   ",0.),("B   ",0.)]);
    assert!(gray.iter().all(|v|(30555..=30565).contains(v)));
    assert_eq!(convert("HSBC",&[("H   ",120.),("Strt",100.),("Brgh",100.)]),[0,65535,0]);
    assert_eq!(convert("CMYC",&[("Cyn ",0.),("Mgnt",100.),("Ylw ",100.),("Blck",0.)]),[65535,0,0]);
    assert_eq!(convert("RGBC",&[("redFloat",0.5),("greenFloat",1./65535.),("blueFloat",1.)]),[32768,1,65535]);
}

#[test]
fn mirrored_or_recolored_patterns_keep_source_and_repeat_as_native_units(){
    for mode in [fill::Repeat::Flip,fill::Repeat::Reverse]{
        let mut d=doc();
        let mut pixels=Tiles::default();
        pixels.row_mut(0,0,2).copy_from_slice(&[[14001,45123,15824,54001],[444,533,777,1865]]);
        pixels.row_mut(0,1,2).copy_from_slice(&[[24777,30777,64444,32221],[189,247,0,ONE]]);
        let mut spec=fill::Spec::swatch(fill::Swatch::new("Tile".into(),[2,2]));
        if let Some(fill::Material::Pattern(p))=&mut spec.fill{p.mode=mode;p.colors=fill::Tint::Gray;}
        add(&mut d,&spec,Some(&pixels));
        let (mut bytes,warnings)=save(&d,Format::Psd);
        assert!(warnings.is_empty(),"{warnings:?}");
        assert!(bytes.windows(8).any(|s|s==b"8BIMPtFl"));
        let ctx=Context::standalone();let mut w=fill::Work::new(&ctx,CAP);
        let complete=load(&bytes);
        let model=fill::open(complete.doc.active_layer()).unwrap();
        let original=fill::pattern_tile(&complete.doc,&model,&mut w).unwrap().unwrap();
        assert_eq!(original.pixel(0,0),pixels.pixel(0,0));
        assert!(matches!(&model.fill,Some(fill::Material::Pattern(p)) if p.mode==mode&&p.colors==fill::Tint::Gray));
        strip(&mut bytes,b"mDfi");
        let native=load(&bytes);
        let restored=fill::open(native.doc.active_layer()).unwrap();
        let tile=fill::pattern_tile(&native.doc,&restored,&mut w).unwrap();
        let rendered=fill::draw(d.dimensions(),d.depth,&restored,tile.as_ref(),&mut w).unwrap();
        for y in 0..d.height{for x in 0..d.width{
            assert_eq!(rendered.pixel(x,y),d.active_layer().pixels.pixel(x,y));
        }}
    }
}
