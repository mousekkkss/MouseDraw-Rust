use super::*;
use mousedraw_canvas::{Selection,history::comps::{EDGE_PREFIX,strips},mul,vector_mask};
use sha2::{Digest,Sha256};

fn strip(d:&mut Document,role:&str,items:&[(i32,i32,u16)]){
    let mut buf=Vec::new();
    for &(x,y,a) in items{
        strips::append(&mut buf,d.dimensions(),x,y,&[[0,0,0,a]]).unwrap();
    }
    let hash=format!("{:x}",Sha256::digest(&buf));
    d.active_mut().metadata.insert(format!("{EDGE_PREFIX}{role}"),format!("\"{hash}\"").into());
    d.assets.insert(format!("{EDGE_PREFIX}{hash}"),buf.into());
}

fn outside(d:&Document,x:i32,y:i32)->u16{
    let l=d.active_layer();
    let mut out=l.mask_default;
    if let Some(label)=l.metadata.get(&format!("{EDGE_PREFIX}mask")){
        let hash:String=serde_json::from_str(label).unwrap();
        strips::visit(&d.assets[&format!("{EDGE_PREFIX}{hash}")],d.dimensions(),|s|{
            if s.y==y&&x>=s.x&&let Some(pixel)=s.color((x-s.x)as usize){out=pixel[3];}
            Ok(())
        }).unwrap();
    }
    out
}

fn with_cache(depth:Depth)->Document{
    let mut d=Document::new(7,5,depth).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.mask=Some(Tiles::default());
    l.mask_default=ONE;
    l.mask_density=word(193);
    l.mask_enabled=true;
    l.pixels.row_mut(3,2,7)[0]=[ONE;4];
    let coverage=Selection::new(d.dimensions(),24771);
    vector_mask::set(&mut d,1,Some(&coverage)).unwrap();
    d
}

#[test]
fn generated_channel_multiplies_exterior_masks_before_reducing_depth(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        for enabled in [true,false]{
            let mut d=with_cache(depth);
            d.active_mut().mask_enabled=enabled;
            strip(&mut d,"pixels",&[(-4,1,ONE)]);
            strip(&mut d,"mask",&[(9,1,41322),(-2,1,101)]);
            strip(&mut d,"vector",&[(-2,1,59991),(5,-3,29003)]);
            let reduce=|v|if depth==Depth::Eight{word(byte(v))}else{v};
            for f in [Format::Psd,Format::Psb]{
                let out=decode(&encode(&d,f),Mode::Layers);
                assert!(vector_mask::get(&out,1).is_none());
                assert_eq!(out.active_layer().mask_weight(3,2),reduce(24771));
                for (x,y,raw,v) in [(-2,1,101,59991),(9,1,41322,24771),(5,-3,ONE,29003),(-4,1,ONE,24771)]{
                    let user=if enabled{d.active_layer().mask_strength(raw)}else{ONE};
                    assert_eq!(outside(&out,x,y),reduce(mul(user,v)),"{depth:?}, {f:?}, {enabled}, {x},{y}");
                }
            }
        }
    }
}

#[test]
fn original_packed_margin_and_new_vector_share_both_sides_of_a_scanline(){
    let mut d=with_cache(Depth::Sixteen);
    let mut bytes=b"MXP1".to_vec();
    for field in [7i32,5,2,1,-1,2,8]{bytes.extend_from_slice(&field.to_be_bytes());}
    for a in [700u16,57847]{bytes.extend_from_slice(&a.to_be_bytes());}
    d.assets.insert("psd.extra.1.-2".into(),bytes.into());
    d.active_mut().metadata.insert(format!("{}.-2",extra::SPILL),"\"psd.extra.1.-2\"".into());
    strip(&mut d,"vector",&[(7,1,51222)]);
    let out=decode(&encode(&d,Format::Psd),Mode::Layers);
    assert_eq!(outside(&out,-1,1),mul(d.active_layer().mask_strength(700),24771));
    assert_eq!(outside(&out,7,1),mul(d.active_layer().mask_strength(57847),51222));
}

#[test]
fn feather_is_projected_once_and_reaches_the_next_sparse_page(){
    let mut d=Document::new(264,16,Depth::Sixteen).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.mask=Some(Tiles::default());
    l.mask_default=0;
    l.mask_enabled=true;
    l.mask.as_mut().unwrap().row_mut(127,5,264)[0][3]=ONE;
    l.pixels.row_mut(127,5,264)[0]=[ONE;4];
    l.set_mask_feather(2.).unwrap();
    let coverage=Selection::new(d.dimensions(),ONE);
    vector_mask::set(&mut d,1,Some(&coverage)).unwrap();
    let expected=|x|vector_mask::weight(&d,d.active_layer(),x,5);
    assert!(expected(128)>0&&expected(127)<ONE);
    for f in [Format::Psd,Format::Psb]{
        let out=decode(&encode(&d,f),Mode::Layers);
        assert_eq!(out.active_layer().mask_feather(),0.);
        for x in 119..136{assert_eq!(out.active_layer().mask_weight(x,5),expected(x));}
    }
}

#[test]
fn editable_mask_retains_raw_samples_but_corrupt_vector_uses_the_rendered_channel(){
    let mut d=Document::new(132,14,Depth::Sixteen).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.mask=Some(Tiles::default());
    l.mask_enabled=true;
    l.mask_default=ONE;
    l.mask_density=word(212);
    l.mask_linked=false;
    l.pixels.row_mut(128,7,132)[0]=[7,5,9,ONE];
    l.mask.as_mut().unwrap().row_mut_with(128,7,132,[0,0,0,ONE])[0][3]=1234;
    l.set_mask_feather(1.25).unwrap();
    let ctx=Context::standalone();
    let m=path_fixture();
    mousedraw_paths::set_mask(&mut d,1,Some(&m),mousedraw_paths::Work::new(&ctx,CAP)).unwrap();
    strip(&mut d,"mask",&[(135,7,1367)]);
    for f in [Format::Psd,Format::Psb]{
        let mut bytes=encode(&d,f);
        let out=decode(&bytes,Mode::Layers);
        assert_eq!(mousedraw_paths::layer_mask(out.active_layer()).unwrap().unwrap(),m);
        assert_eq!(out.active_layer().mask_feather(),1.25);
        assert_eq!(out.active_layer().mask.as_ref().unwrap().pixel(128,7)[3],1234);
        assert_eq!(outside(&out,135,7),1367);
        let k=bytes.windows(8).position(|s|s==b"8BIMmDvm").unwrap();
        bytes[k+4]=b'X';
        let native=bytes.windows(8).position(|s|s==b"8BIMvmsk").unwrap();
        bytes[native+12+8]=255;
        let baked=decode(&bytes,Mode::Layers);
        let layer=baked.active_layer();
        assert_eq!(layer.mask_feather(),0.);
        assert_eq!(layer.mask_density,ONE);
        for x in 120..132{
            assert_eq!(layer.mask_weight(x,7),vector_mask::weight(&d,d.active_layer(),x,7));
        }
    }
}
