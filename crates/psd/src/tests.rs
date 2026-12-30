use super::*;
use std::io::Cursor;

const CAP:usize=24<<20;
mod shape;
mod coverage;
mod paths;
mod sparse;
mod spot_channels;
fn encode(doc:&Document,f:Format)->Vec<u8>{
    let mut target=Cursor::new(vec![]);
    write(&mut target,doc,f,CAP,&Context::standalone()).unwrap();
    target.into_inner()
}
fn decode(data:&[u8],mode:Mode)->Document{
    read(Cursor::new(data),mode,CAP,&Context::standalone()).unwrap().doc
}
fn dim()->Document{
    let mut d=Document::new(131,129,Depth::Sixteen).unwrap();
    d.paper=None;
    d.dpi=144.5;
    let row=d.active_mut();
    row.name="底图 🎨".into();
    row.alpha_lock=true;
    row.lock_position=true;
    row.lock_pixels=true;
    row.tag=5;
    row.pixels.row_mut(0,0,131)[0]=[1,249,65534,0];
    row.pixels.row_mut(130,128,131)[0]=[45678,444,98,ONE];
    let mut l=Layer::empty(8,"水彩");
    l.parent=Some(7);
    l.clip=true;
    l.visible=false;
    l.blend=Blend::ColorDodge;
    l.fill_opacity=word(91);
    l.mask_density=word(127);
    l.mask_default=ONE;
    l.mask_linked=false;
    l.mask_enabled=false;
    let mut mask=Tiles::default();
    mask.row_mut_with(130,1,131,[0,0,0,ONE])[0][3]=456;
    l.mask=Some(mask);
    l.pixels.row_mut(105,77,131)[0]=[199,14,65325,122];
    let mut folder=Layer::empty(7,"组");
    folder.group=true;folder.expanded=false;folder.passthrough=true;
    folder.parent=Some(6);folder.locked=true;
    let mut group=Layer::empty(6,"外组");
    group.group=true;group.blend=Blend::Darken;
    group.opacity=word(100);
    group.mask=Some(Tiles::default());group.mask_default=ONE;
    d.layers.extend([l,folder,group]);
    d.active=8;
    let mut plane=Tiles::default();
    plane.row_mut(130,128,131)[0][3]=19;
    d.planes.insert("Alpha".into(),plane);
    d.metadata.insert(CHANNELS_KEY.into(),r#"[{"name":"覆盖率 ☀","plane":"Alpha"}]"#.into());
    d.assets.insert(ICC_KEY.into(),vec![1,2,3,4,5].into());
    d
}
#[test]
fn masks_and_nested_groups_keep_hidden_colors_and_low_bits(){
    for f in [Format::Psd,Format::Psb]{
        let mut d=dim();
        d.active_mut().set_mask_feather(2.25).unwrap();
        let bytes=encode(&d,f);
        let head=probe(Cursor::new(&bytes)).unwrap();
        assert_eq!((head.format,head.channels,head.depth),(f,5,Depth::Sixteen));
        let out=decode(&bytes,Mode::Layers);
        assert_eq!(out.dpi,d.dpi);
        assert_eq!(out.active,8);
        assert_eq!(out.layers.len(),4);
        assert_eq!(out.assets[ICC_KEY],d.assets[ICC_KEY]);
        for (a,b) in d.layers.iter().zip(&out.layers){
            assert_eq!((&a.name,a.id,a.tag,a.parent,a.group,a.blend,a.passthrough,a.expanded),
                (&b.name,b.id,b.tag,b.parent,b.group,b.blend,b.passthrough,b.expanded));
            assert_eq!((a.locked,a.alpha_lock,a.lock_pixels,a.lock_position,a.clip,a.visible,a.opacity,a.fill_opacity),
                (b.locked,b.alpha_lock,b.lock_pixels,b.lock_position,b.clip,b.visible,b.opacity,b.fill_opacity));
            assert_eq!((a.mask.is_some(),a.mask_default,a.mask_density,a.mask_linked,a.mask_enabled),
                (b.mask.is_some(),b.mask_default,b.mask_density,b.mask_linked,b.mask_enabled));
            for (x,y) in [(0,0),(105,77),(130,1),(130,128)]{
                assert_eq!(a.pixels.pixel(x,y),b.pixels.pixel(x,y));
                assert_eq!(a.mask_weight(x,y),b.mask_weight(x,y));
            }
        }
        assert_eq!(out.active_layer().mask.as_ref().unwrap().pixel(130,1)[3],456);
        assert_eq!(out.active_layer().mask_feather(),2.25);
        assert!(out.metadata[CHANNELS_KEY].contains("覆盖率 ☀"));
        assert_eq!(out.planes["psd.channel.0"].pixel(130,128)[3],19);
        let flat=decode(&bytes,Mode::Merged);
        assert_eq!(flat.layers.len(),1);
        assert_eq!(flat.active_layer().pixels.pixel(130,128),[45678,444,98,ONE]);
        assert_eq!(flat.active_layer().pixels.pixel(0,0),[0;4]);
        assert_eq!(flat.planes["psd.channel.0"].pixel(130,128)[3],19);
    }
}
#[test]
fn virtual_paper_and_all_blends_survive_without_contaminating_pixels(){
    let mut d=Document::new(3,2,Depth::Eight).unwrap();
    d.paper=Some([word(100),word(190),word(22),ONE]);
    d.layers.clear();
    for (i,&mode) in Blend::ALL.iter().enumerate(){
        let mut l=Layer::empty(i as u64+1,mode.name());
        l.blend=mode;
        if i==1{l.pixels.row_mut(2,1,3)[0]=[word(9),word(8),word(7),0];}
        d.layers.push(l);
    }
    let blob=encode(&d,Format::Psd);
    let out=decode(&blob,Mode::Layers);
    assert_eq!(out.layers.len(),Blend::ALL.len());
    for (a,b) in d.layers.iter().zip(&out.layers){assert_eq!(a.blend,b.blend);}
    assert_eq!(out.paper,d.paper);
    assert_eq!(out.layers[1].pixels.pixel(2,1),d.layers[1].pixels.pixel(2,1));
    assert_eq!(decode(&blob,Mode::Merged).active_layer().pixels.pixel(0,0),d.paper.unwrap());
}
/// No writer code contributes any byte of the following fixture.
#[test]
fn independent_merged_grayscale_and_bad_lengths(){
    let bytes=b"8BPS\0\x01\0\0\0\0\0\0\0\x02\0\0\0\x01\0\0\0\x02\0\x08\0\x01\
        \0\0\0\0\0\0\0\0\0\0\0\0\0\0\x26\x58\xfe\x13";
    let d=decode(bytes,Mode::Layers);
    assert_eq!(d.layers[0].pixels.pixel(1,0),[word(88),word(88),word(88),word(19)]);
    let mut bad=bytes.to_vec();
    bad[30..34].fill(255);
    assert!(read(Cursor::new(bad),Mode::Layers,CAP,&Context::standalone()).is_err());
    for n in 0..bytes.len(){
        assert!(read(Cursor::new(&bytes[..n]),Mode::Merged,CAP,&Context::standalone()).is_err(),"{n}");
    }
}
#[test]
fn resource_limits_and_fresh_output_are_enforced(){
    let d=dim();
    let raw=encode(&d,Format::Psd);
    let ctx=Context::standalone();
    assert!(read(Cursor::new(raw),Mode::Layers,1<<20,&ctx).is_err());
    assert!(write(Cursor::new(vec![1]),&d,Format::Psb,CAP,&ctx).is_err());
    let d=Document::new(30001,1,Depth::Eight).unwrap();
    assert!(write(Cursor::new(vec![]),&d,Format::Psd,CAP,&ctx).is_err());
}
#[test]
fn zip_delta_across_16_bit_word_boundaries_and_bad_trailers(){
    use flate2::{Compression,write::ZlibEncoder};
    let mut z=ZlibEncoder::new(vec![0,3],Compression::fast());
    z.write_all(&[0xff,0xfe,0,9,0,250]).unwrap();
    let data=z.finish().unwrap();
    let h=Header{format:Format::Psd,width:3,height:1,channels:3,depth:Depth::Sixteen,grayscale:false};
    let ctx=Context::standalone();
    for trim in 0..5{
        let mut input=Input::new(Cursor::new(&data[..data.len()-trim])).unwrap();
        let mut budget=Budget::new(CAP,&ctx).unwrap();
        let result=channels::decode(&mut input,h,h.rectangle(),1,&mut budget,|_,_,row,_|{
            assert_eq!(row,[255,254,0,7,1,1]);Ok(())
        });
        assert_eq!(result.is_ok(),trim==0);
    }
}
#[test]
fn variable_coordinates_preserve_only_the_missing_margin(){
    let mut d=Document::new(2,2,Depth::Eight).unwrap();
    d.paper=None;
    let h=Header{format:Format::Psd,width:2,height:2,channels:4,depth:Depth::Eight,grayscale:false};
    let rect=Bounds{x:-1,y:-1,w:4,h:4};
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut m=extra::Overflow::new(rect,h,&mut b).unwrap().unwrap();
    for y in 0..4{m.row(y,&[1,y as u8,3,4]);}
    let mut l=d.active_layer().clone();
    m.store(&mut d,&mut l,0);
    l.pixels.row_mut(0,0,2)[0]=[word(17),0,0,ONE];
    d.layers[0]=l;
    let bytes=encode(&d,Format::Psd);
    let loaded=decode(&bytes,Mode::Layers);
    // MCE1 coalesces the four channel margins. Check every original byte,
    // including transparent RGB, on both the initial and repeated roundtrip.
    let expected=extra::Border::load(&d,d.active_layer(),0,&mut b).unwrap().unwrap();
    let second=decode(&encode(&loaded,Format::Psb),Mode::Layers);
    for result in [&loaded,&second]{
        let actual=margins::Rows::load(result,result.active_layer(),false,&mut b).unwrap().unwrap();
        assert_eq!(actual.rect,rect);
        for y in rect.y..rect.bottom(){
            let mut left=[0u8;4];let mut right=[0u8;4];
            expected.write(rect,y,&mut left,1);
            actual.write(rect,y,0,&mut right,1);
            assert_eq!(left,right,"outside row {y}");
        }
    }
    assert_eq!(loaded.active_layer().pixels.pixel(0,0)[0],word(17));
}

fn path_fixture()->mousedraw_paths::Mask{
    use mousedraw_paths::{Curve,Mask,Paths,Point,Op};
    let mut a=Curve::polyline("outer",[
        Point::new(2.25,1.5),Point::new(131.125,2.),Point::new(131.,13.),Point::new(3.,13.5)
    ],true);
    a.nodes[0].exit=Point::new(12.125,3.25);
    a.nodes[1].enter=Point::new(100.,0.);
    let mut hole=Curve::polyline("cut",[
        Point::new(10.,5.),Point::new(36.,5.),Point::new(36.,10.),Point::new(10.,10.)
    ],true);
    hole.style.op=Some(Op::Subtract);
    let mut paths=Paths::single(a);paths.push(hole).unwrap();
    Mask{vector:paths,density:0.71415,feather:0.5,enabled:true,linked:false}
}
#[test]
fn psd_and_psb_keep_independent_vector_and_painted_masks(){
    use mousedraw_paths::{set_mask,layer_mask,Work};
    let ctx=Context::standalone();
    let mut d=Document::new(132,14,Depth::Sixteen).unwrap();
    d.paper=None;
    let m=path_fixture();
    let layer=d.active_mut();
    layer.mask=Some(Tiles::default());layer.mask_default=ONE;layer.mask_density=word(212);
    layer.mask_linked=false;
    layer.mask.as_mut().unwrap().row_mut_with(128,7,132,[0,0,0,ONE])[0][3]=1234;
    for x in [1,6,13,40,128,131]{layer.pixels.row_mut(x,7,132)[0]=[7,5,9,ONE];}
    set_mask(&mut d,1,Some(&m),Work::new(&ctx,CAP)).unwrap();
    for f in [Format::Psd,Format::Psb]{
        let mut bytes=encode(&d,f);
        let native=bytes.windows(8).position(|s|s==b"8BIMvmsk").unwrap();
        let out=decode(&bytes,Mode::Layers);
        let l=out.active_layer();
        assert_eq!(layer_mask(l).unwrap().unwrap(),m);
        assert_eq!(l.mask_density,word(212));
        assert_eq!(l.mask_default,ONE);
        assert!(!l.mask_linked);
        assert_eq!(l.mask.as_ref().unwrap().pixel(128,7)[3],1234);
        for y in 0..14{for x in 0..132{
            assert_eq!(mousedraw_canvas::vector_mask::weight(&d,d.active_layer(),x,y),
                mousedraw_canvas::vector_mask::weight(&out,l,x,y));
        }}
        // A third-party editor may retain only standard PSD geometry.
        let k=bytes.windows(8).position(|s|s==b"8BIMmDvm").unwrap();
        bytes[k+4]=b'X';
        let standard=decode(&bytes,Mode::Layers);
        let mask=layer_mask(standard.active_layer()).unwrap().unwrap();
        assert_eq!(mask.vector.items.len(),2);
        assert!(!mask.linked);
        assert_eq!(mask.vector.items[1].style.op,Some(mousedraw_paths::Op::Subtract));
        assert!((mask.vector.items[0].nodes[0].exit.x-12.125).abs()<0.00001);
        // A bad native selector has to leave the merged coverage intact.
        bytes[native+12+8]=255;
        let fallback=read(Cursor::new(&bytes),Mode::Layers,CAP,&ctx).unwrap();
        assert!(!fallback.warnings.is_empty());
        assert!(layer_mask(fallback.doc.active_layer()).unwrap().is_none());
        for x in [1,6,13,40,128,131]{
            assert_eq!(fallback.doc.active_layer().mask_weight(x,7),
                mousedraw_canvas::vector_mask::weight(&d,d.active_layer(),x,7));
        }
    }
}
#[test]
fn disabled_vector_mask_does_not_leave_an_extra_raster_mask(){
    let ctx=Context::standalone();
    let mut d=Document::new(132,14,Depth::Eight).unwrap();
    let mut m=path_fixture();m.enabled=false;
    mousedraw_paths::set_mask(&mut d,1,Some(&m),mousedraw_paths::Work::new(&ctx,CAP)).unwrap();
    let out=decode(&encode(&d,Format::Psd),Mode::Layers);
    assert_eq!(mousedraw_paths::layer_mask(out.active_layer()).unwrap(),Some(m));
    assert!(out.active_layer().mask.is_none());
    assert!(mousedraw_canvas::vector_mask::get(&out,1).is_none());
}
#[test]
fn typed_extensions_only_follow_the_matching_source_pixels(){
    use mousedraw_typography as text;
    let mut d=Document::new(4,3,Depth::Eight).unwrap();
    let t=text::Spec{value:"A字🙂".into(),vertical:true,..Default::default()};
    let l=d.active_mut();
    l.metadata.insert(text::TEXT.into(),serde_json::to_string(&t).unwrap().into());
    l.metadata.insert("private.test".into(),"\"never_copy_unknown_metadata\"".into());
    l.pixels.row_mut(0,1,4)[0]=[6723,1,23,ONE];
    let mut bytes=encode(&d,Format::Psd);
    let k=bytes.windows(8).position(|s|s==b"8BIMmDob").unwrap();
    assert!(!bytes.windows(27).any(|s|s==b"never_copy_unknown_metadata"));
    let out=decode(&bytes,Mode::Layers);
    assert_eq!(text::read(out.active_layer()).unwrap(),t);
    let ctx=Context::standalone();
    let mut changed=out.active_layer().clone();
    changed.pixels.row_mut(0,1,4)[0]=[0;4];
    let size=out.dimensions();
    let data=object::encode(out.active_layer(),size,out.depth,CAP,&ctx).unwrap().unwrap();
    assert!(object::restore(&mut changed,size,out.depth,&data,CAP,&ctx).is_err());
    bytes[k+12+8]^=1;
    let bad=read(Cursor::new(&bytes),Mode::Layers,CAP,&ctx).unwrap();
    assert!(!bad.warnings.is_empty());
    assert!(!text::is_text(bad.doc.active_layer()));
    assert_eq!(bad.doc.active_layer().pixels.pixel(0,1),out.active_layer().pixels.pixel(0,1));
    for input in ["42","[1]","null","{}","\"bad\""]{
        assert!(object::read_mask(input.as_bytes(),CAP).is_err());
    }
}

#[test]
fn native_horizontal_type_descriptor_runs_box_and_warp_roundtrip_without_private_blocks(){
    use mousedraw_typography as ty;
    let mut d=Document::new(192,80,Depth::Sixteen).unwrap();
    let mut t=ty::Spec{x:17.,y:8.,box_width:112.,box_height:52.,value:"A(中)🙂\nInk".into(),
        matrix:[1.,0.125,-0.125,1.],..Default::default()};
    t.character.font="ArialMT".into();t.character.size=14.;t.character.tracking=23.;
    t.runs.push(ty::Run{start:2,end:6,style:ty::CharacterPatch{
        color:Some("#e73c41".into()),italic:Some(true),underline:Some(true),..Default::default()
    }});
    t.paragraphs.push(ty::Run{start:7,end:10,style:ty::ParagraphPatch{
        align:Some(ty::Align::Right),spacing:Some(1.75),..Default::default()
    }});
    t.warp=ty::Warp{style:ty::Envelope::Flag,bend:0.125,horizontal:0.25,vertical:-0.25,axis:ty::Axis::Vertical};
    d.active_mut().metadata.insert(ty::TEXT.into(),serde_json::to_string(&t).unwrap().into());
    d.active_mut().pixels.row_mut(18,9,192)[0]=[44,111,321,6543];
    let mut bytes=encode(&d,Format::Psb);
    let out=decode(&bytes,Mode::Layers);
    assert_eq!(ty::read(out.active_layer()).unwrap(),t);
    let private=bytes.windows(8).position(|s|s==b"8BIMmDob").unwrap();
    bytes[private+4]=b'X';
    let native=decode(&bytes,Mode::Layers);
    let x=ty::read(native.active_layer()).unwrap();
    assert_eq!(x.value,t.value);
    assert_eq!(x.matrix,t.matrix);
    assert_eq!((x.x,x.y,x.box_width,x.box_height),(t.x,t.y,t.box_width,t.box_height));
    assert_eq!(x.character_at(3).color,"#e73c41");
    assert!(x.character_at(3).italic&&x.character_at(3).underline);
    assert_eq!(x.character_at(7).color,t.character.color);
    assert_eq!(x.paragraph_at(8).align,ty::Align::Right);
    assert_eq!(x.paragraph_at(8).spacing,1.75);
    assert_eq!(x.warp,t.warp);
    assert_eq!(native.active_layer().pixels.pixel(18,9),[44,111,321,6543]);
    let raw=type_layer::encode(d.active_layer(),0,CAP).unwrap();
    for n in [0,1,49,105,raw.len()/2]{assert!(type_layer::decode(&raw[..n],CAP).is_none());}
    assert!(type_layer::decode(&raw,1024).is_none());
}
#[test]
fn changed_type_descriptor_invalidates_stale_extension_and_rasterizing_drops_native_text(){
    use mousedraw_typography as ty;
    let mut d=Document::new(64,32,Depth::Eight).unwrap();
    let t=ty::Spec{value:"A".to_owned(),..Default::default()};
    d.active_mut().metadata.insert(ty::TEXT.into(),serde_json::to_string(&t).unwrap().into());
    let mut file=encode(&d,Format::Psd);
    let pos=file.windows(8).position(|s|s==b"8BIMTySh").unwrap();
    file[pos+12+2+32..pos+12+2+40].copy_from_slice(&12.5f64.to_be_bytes());
    let imported=read(Cursor::new(&file),Mode::Layers,CAP,&Context::standalone()).unwrap();
    assert!(imported.warnings.iter().any(|msg|msg==object::STALE));
    let mut out=imported.doc;
    assert_eq!(ty::read(out.active_layer()).unwrap().x,12.5);
    assert!(ty::rasterize(out.active_mut()).unwrap());
    assert!(!encode(&out,Format::Psd).windows(8).any(|s|s==b"8BIMTySh"));
}

#[test]
fn native_comp_offsets_relative_to_the_saved_image_and_independent_masks(){
    use mousedraw_canvas::history::comps::{self as model,Book,Flags,Point};
    let mut d=dim();
    let mut b=Book::default();
    let first=b.add(&mut d,"暗部 🎨","第一版",Flags::ALL).unwrap();
    let l=d.active_mut();
    model::set_origins(l,[Point{x:7.25,y:-4.},Point{x:-12.,y:5.}]).unwrap();
    l.visible=true;l.mask_enabled=true;l.mask_density=12157;l.clip=false;l.opacity=15457;
    l.blend=Blend::LinearBurn;l.fill_opacity=349;
    let final_id=b.add(&mut d,"亮部","第二版",Flags::ALL).unwrap();
    b.save(&mut d).unwrap();
    for format in [Format::Psd,Format::Psb]{
        let raw=encode(&d,format);
        assert!(raw.windows(8).any(|s|s==b"8BIMcmls"));
        let mut doc=decode(&raw,Mode::Layers);
        assert_eq!(doc.active,8);
        let keys=model::references(&doc).unwrap();
        let mut book=Book::load(&doc).unwrap();
        assert_eq!(book.active,Some(final_id));
        assert_eq!(book.find(first).unwrap().name,"暗部 🎨");
        let old=book.find(first).unwrap().rows.iter().find(|r|keys[&r.id]==8).unwrap();
        assert_eq!(old.at,Some(Point{x:-7.25,y:4.}));
        assert_eq!(old.mask_at,Some(Point{x:12.,y:-5.}));
        assert_eq!(old.visible,Some(false));
        assert_eq!(old.look.as_ref().unwrap().blend,Blend::ColorDodge.code());
        assert_eq!(old.look.as_ref().unwrap().mask,Some(false));
        assert_eq!(old.look.as_ref().unwrap().clip,Some(true));
        let now=book.find(final_id).unwrap().rows.iter().find(|r|keys[&r.id]==8).unwrap();
        let mut layer=doc.active_layer().clone();
        now.look.as_ref().unwrap().apply(&mut layer).unwrap();
        assert_eq!((layer.mask_density,layer.opacity,layer.fill_opacity),(12157,15457,349));
        assert_eq!(layer.blend,Blend::LinearBurn);
        assert_eq!(now.at,Some(Point::default()));
        let again=encode(&doc,format);
        let again=decode(&again,Mode::Layers);
        assert_eq!(Book::load(&again).unwrap().items.len(),2);
        book.remove(first).unwrap();book.remove(final_id).unwrap();
        book.save(&mut doc).unwrap();
        let removed=encode(&doc,format);
        assert!(!removed.windows(8).any(|s|s==b"8BIMcmls"));
        assert!(Book::load(&decode(&removed,Mode::Layers)).unwrap().items.is_empty());
    }
}
#[test]
fn corrupt_native_comp_descriptors_leave_layers_intact(){
    use mousedraw_canvas::history::comps::{Book,Flags};
    let mut d=dim();
    let mut b=Book::default();
    b.add(&mut d,"A","",Flags::ALL).unwrap();b.save(&mut d).unwrap();
    let mut raw=encode(&d,Format::Psd);
    let i=raw.windows(8).position(|s|s==b"8BIMcmls").unwrap();
    raw[i+16..i+20].copy_from_slice(&u32::MAX.to_be_bytes());
    let recovered=read(Cursor::new(&raw),Mode::Layers,CAP,&Context::standalone()).unwrap();
    assert!(recovered.warnings.iter().any(|n|n.contains("图层复合")));
    assert!(Book::load(&recovered.doc).unwrap().items.is_empty());
    assert_eq!(recovered.doc.active_layer().pixels.pixel(105,77),[199,14,65325,122]);
    assert_eq!(recovered.doc.assets[ORIGINAL_KEY].as_ref(),&raw);
}

#[test]
fn an_unedited_legacy_document_exports_its_own_outer_pixels_without_mutating_the_source(){
    use mousedraw_canvas::history::comps::{EDGE_PREFIX,strips};
    use serde_json::json;
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let deep=depth==Depth::Sixteen;
        let mut d=Document::new(7,5,depth).unwrap();
        d.paper=None;
        let l=d.active_mut();
        l.mask=Some(Tiles::default());l.mask_default=ONE;
        l.pixels.row_mut(2,2,7)[0]=[257,514,771,ONE];
        l.metadata.insert("mds1.row".into(),json!({"image":4,"mask":8,"note":9}).to_string().into());
        d.metadata.insert("mds1.root".into(),json!({
            "width":7,"height":5,"depth":if deep{16}else{8},
            "margins":{
                "4":[{"x":-2,"y":2,"w":1,"h":1,"attachment":0}],
                "8":[{"x":9,"y":3,"w":1,"h":1,"attachment":1}]
            }
        }).to_string().into());
        let lengths=if deep{vec![5,5]}else{vec![5]};
        d.metadata.insert("mds1.parts".into(),json!([lengths,lengths]).to_string().into());
        for (slot,(top,bottom)) in [([0,3,8,11,0],[0,9,2,1,0]),([0,0,0,0,33],[0,0,0,0,2])].into_iter().enumerate(){
            let mut data=top.to_vec();
            if deep{data.extend(bottom);}
            d.assets.insert(format!("mds1.asset.{slot}"),data.into());
        }
        let original=d.clone();
        for format in [Format::Psd,Format::Psb]{
            let data=encode(&d,format);
            assert!(!data.windows(4).any(|w|w==b"MCE1"));
            let loaded=decode(&data,Mode::Layers);
            assert_eq!(loaded.active_layer().pixels.pixel(2,2),[257,514,771,ONE]);
            assert_eq!(loaded.active_layer().mask_weight(0,0),ONE);
            for (role,at,v) in [
                ("pixels",[-2,2],if deep{[0x0309,0x0802,0x0b01,0]}else{[word(3),word(8),word(11),0]}),
                ("mask",[9,3],[0,0,0,if deep{0x2102}else{word(33)}]),
            ]{
                let key=format!("{EDGE_PREFIX}{role}");
                let label:String=serde_json::from_str(&loaded.active_layer().metadata[&key]).unwrap();
                let bytes=&loaded.assets[&format!("{EDGE_PREFIX}{label}")];
                let mut found=None;
                strips::visit(bytes,loaded.dimensions(),|span|{
                    if span.y==at[1]&&span.x<=at[0]&&at[0]<span.x+span.width()as i32{
                        found=span.color((at[0]-span.x)as usize);
                    }
                    Ok(())
                }).unwrap();
                assert_eq!(found,Some(v));
            }
        }
        assert_eq!(d.assets,original.assets);
        assert_eq!(d.metadata,original.metadata);
        assert_eq!(d.active_layer().metadata,original.active_layer().metadata);
        assert!(d.active_layer().pixels.same(&original.active_layer().pixels));
        d.assets.insert("mds1.asset.1".into(),vec![255;if deep{10}else{5}].into());
        let mut untouched=Cursor::new(vec![7u8,8,9]);
        assert!(write(&mut untouched,&d,Format::Psd,CAP,&ctx).is_err());
        assert_eq!(untouched.into_inner(),[7,8,9]);
    }
}

#[test]
fn off_canvas_colors_and_masks_are_native_channels_across_multiple_reopens(){
    use mousedraw_canvas::history::comps::{EDGE_PREFIX,strips};
    use sha2::{Digest,Sha256};
    let mut d=Document::new(7,5,Depth::Sixteen).unwrap();
    d.paper=None;d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=ONE;
    d.active_mut().pixels.row_mut(3,2,7)[0]=[17,18,19,20];
    for (role,items) in [
        ("pixels",vec![(-3,2,[9,15,27,0]),(10,1,[111,222,333,444]),(3,-4,[1,2,3,65535])]),
        ("mask",vec![(9,1,[0,0,0,1037]),(-4,0,[0,0,0,0])]),
    ]{
        let mut buf=Vec::new();
        for (x,y,value) in items{strips::append(&mut buf,d.dimensions(),x,y,&[value]).unwrap();}
        let hash=format!("{:x}",Sha256::digest(&buf));
        d.active_mut().metadata.insert(format!("{EDGE_PREFIX}{role}"),format!("\"{hash}\"").into());
        d.assets.insert(format!("{EDGE_PREFIX}{hash}"),buf.into());
    }
    for format in [Format::Psd,Format::Psb]{
        let raw=encode(&d,format);
        assert!(!raw.windows(4).any(|s|s==b"MCE1"));
        d=decode(&raw,Mode::Layers);
        let l=d.active_layer();
        assert_eq!(l.pixels.pixel(3,2),[17,18,19,20]);
        assert_eq!(l.mask_weight(0,0),ONE);
        for role in ["pixels","mask"]{
            let hash:String=serde_json::from_str(&l.metadata[&format!("{EDGE_PREFIX}{role}")]).unwrap();
            let data=&d.assets[&format!("{EDGE_PREFIX}{hash}")];
            let mut values=std::collections::BTreeMap::new();
            strips::visit(data,d.dimensions(),|span|{
                for i in 0..span.width(){values.insert((span.x+i as i32,span.y),span.color(i).unwrap());}
                Ok(())
            }).unwrap();
            if role=="mask"{
                assert_eq!(values[&(9,1)],[0,0,0,1037]);assert_eq!(values[&(-4,0)],[0;4]);
            }else{
                assert_eq!(values[&(-3,2)],[9,15,27,0]);
                assert_eq!(values[&(10,1)],[111,222,333,444]);
                assert_eq!(values[&(3,-4)],[1,2,3,65535]);
            }
        }
    }
}
