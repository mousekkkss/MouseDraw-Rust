use super::*;
use std::io::Cursor;

const CAP:usize=24<<20;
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
        let d=dim();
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
    assert_eq!(loaded.assets["psd.extra.1.0"],d.assets["psd.extra.1.0"]);
    assert_eq!(loaded.active_layer().pixels.pixel(0,0)[0],word(17));
}
