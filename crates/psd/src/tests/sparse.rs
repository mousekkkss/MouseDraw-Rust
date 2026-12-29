use super::*;

#[test]
fn white_matte_is_implicit_only_in_the_marked_composite(){
    let ctx=Context::standalone();
    for (f,depth) in [(Format::Psd,Depth::Eight),(Format::Psb,Depth::Sixteen)]{
        let mut d=Document::new(4096,2049,depth).unwrap();
        d.paper=None;
        let hidden=[word(49),word(27),word(18),0];
        let colored=[0,ONE,0,word(62)];
        let p=&mut d.active_mut().pixels;
        p.row_mut(0,0,4096)[0]=[ONE;4];
        p.row_mut(1024,256,4096)[0]=hidden;
        p.row_mut(4095,2048,4096)[0]=colored;
        let mut out=Cursor::new(Vec::new());
        write(&mut out,&d,f,8<<20,&ctx).unwrap();
        let bytes=out.into_inner();
        let layers=read(Cursor::new(&bytes),Mode::Layers,6<<20,&ctx).unwrap().doc;
        assert_eq!(layers.active_layer().pixels.pixel(1024,256),hidden);
        let merged=read(Cursor::new(&bytes),Mode::Merged,6<<20,&ctx).unwrap().doc;
        let flat=&merged.active_layer().pixels;
        assert_eq!(flat.len(),2);
        assert_eq!(flat.pixel(0,0),[ONE;4]);
        assert_eq!(flat.pixel(1,0),[0;4]);
        assert_eq!(flat.pixel(1024,256),[0;4]);
        assert_eq!(flat.pixel(4095,2048),colored);
        assert_eq!(flat.pixel(4095,2049),[0;4]);
    }
    let mut d=Document::new(256,2,Depth::Eight).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(0,0,256)[0]=[0,ONE,0,word(34)];
    let mut bytes=encode(&d,Format::Psd);
    let tag=bytes.windows(8).position(|s|s==b"8BIMMtrn").unwrap()+4;
    bytes[tag..tag+4].copy_from_slice(b"ZZZZ");
    let straight=decode(&bytes,Mode::Merged);
    let p=&straight.active_layer().pixels;
    assert_eq!(p.pixel(0,0),[word(221),ONE,word(221),word(34)]);
    assert_eq!(p.pixel(255,1),[ONE,ONE,ONE,0]);
}

#[test]
fn large_paper_distant_corners_and_auxiliary_alpha_fit_in_a_sparse_workset(){
    for (f,depth) in [(Format::Psd,Depth::Eight),(Format::Psb,Depth::Sixteen)]{
        let ctx=Context::standalone();
        let mut d=Document::new(4096,2049,depth).unwrap();
        d.paper=Some([word(255),word(202),word(17),ONE]);
        let px=if depth==Depth::Eight{[word(241),0,word(61),word(90)]}else{[617,2343,61423,1221]};
        let hidden=[word(255),word(123),word(1),0];
        let l=d.active_mut();
        l.pixels.row_mut(0,0,4096)[0]=px;
        l.pixels.row_mut(4095,2048,4096)[0]=hidden;
        l.mask_default=ONE;
        let mut mask=Tiles::default();
        for (x,y) in [(0,0),(4095,2048)]{mask.row_mut_with(x,y,4096,[0,0,0,ONE])[0][3]=0;}
        l.mask=Some(mask);
        let mut spot=Tiles::default();
        spot.row_mut(4095,2048,4096)[0][3]=word(39);
        d.planes.insert("spot".into(),spot);
        d.metadata.insert(CHANNELS_KEY.into(),r#"[{"name":"A","plane":"spot"}]"#.into());
        let mut cursor=Cursor::new(Vec::new());
        let warnings=write(&mut cursor,&d,f,8<<20,&ctx).unwrap();
        assert!(warnings.is_empty(),"{warnings:?}");
        assert!(cursor.get_ref().len()<8<<20);
        let out=read(cursor,Mode::Layers,6<<20,&ctx).unwrap().doc;
        assert_eq!(out.paper,d.paper);
        assert_eq!(out.layers.len(),1);
        let layer=out.active_layer();
        assert_eq!(layer.pixels.len(),2);
        assert_eq!(layer.pixels.pixel(0,0),px);
        assert_eq!(layer.pixels.pixel(4095,2048),hidden);
        assert_eq!(layer.mask_default,ONE);
        let mask=layer.mask.as_ref().unwrap();
        assert_eq!(mask.len(),2);
        assert_eq!(mask.pixel(0,0)[3],0);
        assert_eq!(mask.pixel(1,0)[3],ONE);
        assert_eq!(mask.pixel(4095,2048)[3],0);
        let names:serde_json::Value=serde_json::from_str(&out.metadata[CHANNELS_KEY]).unwrap();
        let alpha=&out.planes[names[0]["plane"].as_str().unwrap()];
        assert_eq!(alpha.len(),1);
        assert_eq!(alpha.pixel(4095,2048)[3],word(39));
    }
}

#[test]
fn changed_paper_marker_does_not_hide_a_real_layer(){
    let mut d=Document::new(27,7,Depth::Sixteen).unwrap();
    d.paper=Some([100,271,40678,ONE]);
    d.active_mut().pixels.row_mut(23,5,27)[0]=[20,6,7,ONE];
    let mut bytes=encode(&d,Format::Psd);
    let p=bytes.windows(8).position(|s|s==b"8BIMmDpp").unwrap()+16;
    bytes[p]^=1;
    let out=decode(&bytes,Mode::Layers);
    assert_eq!(out.paper,None);
    assert_eq!(out.layers.len(),2);
    assert_eq!(out.layers[0].pixels.pixel(3,4),d.paper.unwrap());
    assert_eq!(out.layers[1].pixels.pixel(23,5),[20,6,7,ONE]);
}
#[test]
fn canonical_blank_skips_still_validate_noncanonical_runs_and_lengths(){
    let ctx=Context::standalone();
    let h=Header{format:Format::Psd,width:128,height:1,depth:Depth::Eight,grayscale:false,channels:4};
    for (line,ok,emitted) in [
        (vec![0,1,0,2,129,0],true,false),
        (vec![0,1,0,4,193,0,193,0],true,true),
        (vec![0,1,0,2,129],false,false),
        (vec![0,1,0,2,130,0],false,false),
        (vec![0,1,0,4,129,0,255,0],false,false),
        (vec![0,1,0,0],false,false),
    ]{
        let mut reader=Input::new(Cursor::new(line)).unwrap();
        let mut b=Budget::new(CAP,&ctx).unwrap();
        let mut used=false;
        let result=channels::plane(&mut reader,h,h.rectangle(),Some(0),&mut b,|_,_,data,_|{
            assert_eq!(data,&[0;128]);used=true;Ok(())
        });
        assert_eq!(result.is_ok(),ok);
        assert_eq!(used,emitted);
    }
}
#[test]
fn skipping_the_flattened_preview_never_hides_a_missing_extra_plane(){
    let ctx=Context::standalone();
    let h=Header{format:Format::Psd,width:4,height:1,depth:Depth::Eight,grayscale:false,channels:5};
    for mut image in [
        vec![0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,7,7,7,7],
        vec![0,1,0,2,0,2,0,2,0,2,0,2,253,0,253,0,253,0,253,0,253,7]
    ]{
        for truncated in [false,true]{
            if truncated{image.pop();}
            let mut r=Input::new(Cursor::new(&image)).unwrap();
            let mut b=Budget::new(CAP,&ctx).unwrap();
            let mut calls=0;
            let res=channels::image(&mut r,h,4,false,&mut b,|c,y,data,_|{
                assert_eq!((c,y),(4,0));assert_eq!(data,&[7;4]);calls+=1;Ok(())
            });
            assert_eq!(res.is_err(),truncated);
            assert_eq!(calls,usize::from(!truncated));
        }
    }
}
