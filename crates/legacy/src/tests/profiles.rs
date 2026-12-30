use super::*;
use mousedraw_filters::icc::{self,Kind,Profile,Settings,Spot};
use std::sync::Arc;

fn snapshot(d:&Document)->(Value,Imported) {
    let ctx=Context::standalone();
    let temp=tempdir().unwrap();
    let path=temp.path().join("color.mds");
    write(&path,d,&png(),&ctx).unwrap();
    let data=fs::read(&path).unwrap();
    let pos=48+u32_at(&data,20);
    let raw=serde_json::from_slice(&data[pos..pos+u32_at(&data,16)]).unwrap();
    (raw,read(&path,false,LIMIT,&ctx).unwrap())
}
fn drawing()->Document {
    let mut d=Document::new(101,60,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(100,59,101)[0]=[1,20003,65336,0];
    d
}
fn settings(kind:Kind)->Settings {
    Settings{
        assigned:Profile::builtin(kind),intent:2,embed:false,compensate:false,
        paper:true,ink:false,strength:0,warning:[31,127,0],
        samples:vec![Spot{x:50,y:0,size:11},Spot{x:100,y:59,size:31}],
        ..Settings::default()
    }
}

#[test]
fn all_native_rgb_working_spaces_keep_exact_icc_samples_and_synthetic_preview_settings() {
    for kind in Kind::RGB {
        let mut d=drawing();
        let cfg=settings(kind);
        cfg.apply(&mut d).unwrap();
        let before=d.assets.clone();
        assert!(compatibility_note(&d).is_some());
        let (header,result)=snapshot(&d);
        let color=&header["extra"]["colorManagement"];
        assert_eq!(color["assigned"]["id"],"icc");
        assert_eq!(color["assigned"]["space"],"RGB");
        assert_eq!(color["assigned"]["attachment"],0);
        assert_eq!(color["embed"],false);
        assert_eq!(color["samples"][0]["x"],0.5);
        assert!(color.get("proof").is_none());
        assert_eq!(d.assets,before);
        assert!(!d.metadata.contains_key(manifest::ROOT));
        let got=result.doc;
        assert_eq!(Settings::read(&got).unwrap(),cfg,"{kind:?} {:?}",result.warnings);
        assert_eq!(got.assets[&assets::key(0)],before[icc::ASSIGNED]);
        assert!(Arc::ptr_eq(&got.assets[icc::ASSIGNED],&got.assets[&assets::key(0)]));
        assert_eq!(got.active_layer().pixels.pixel(100,59),[1,20003,65336,0]);
        let ctx=Context::standalone();
        let portable=mousedraw_mds::encode(&got,11,&ctx).unwrap();
        let native=mousedraw_mds::decode_with_limit(&portable,LIMIT,&ctx).unwrap();
        assert_eq!(Settings::read(&native).unwrap(),cfg);
        assert_eq!(snapshot(&native).0["assets"].as_array().unwrap().len(),1);
    }
}

#[test]
fn replacing_a_profile_only_retires_it_after_the_last_role_changes() {
    let mut d=drawing();
    let mut cfg=settings(Kind::P3);
    cfg.target=Profile::builtin(Kind::P3);
    cfg.apply(&mut d).unwrap();
    // Permit producers which encode the same preset twice with different timestamps.
    d.assets.insert(icc::TARGET.into(),d.assets[icc::ASSIGNED].clone());
    let (hdr,a)=snapshot(&d);
    assert_eq!(hdr["assets"].as_array().unwrap().len(),1);
    let proof=&hdr["extra"]["colorManagement"]["proof"];
    assert_eq!(proof["target"]["attachment"],0);
    assert_eq!(proof["blackInk"],true);
    assert_eq!(proof["strength"],1);
    assert_eq!(proof["warning"],"#1f7f00");
    assert_eq!(Settings::read(&a.doc).unwrap(),cfg);
    let mut changed=a.doc;
    cfg.assigned=Profile::builtin(Kind::Adobe);
    cfg.apply(&mut changed).unwrap();
    changed.assets.insert(icc::TARGET.into(),changed.assets[&assets::key(0)].clone());
    let (hdr,b)=snapshot(&changed);
    assert_eq!(hdr["assets"].as_array().unwrap().len(),2);
    let color=&hdr["extra"]["colorManagement"];
    assert_eq!(color["assigned"]["attachment"],1);
    assert_eq!(color["proof"]["target"]["attachment"],0);
    let mut last=b.doc;
    cfg.target=Profile::builtin(Kind::Adobe);
    cfg.apply(&mut last).unwrap();
    for key in [icc::ASSIGNED,icc::TARGET] {
        last.assets.insert(key.into(),last.assets[&assets::key(1)].clone());
    }
    let (hdr,c)=snapshot(&last);
    assert_eq!(hdr["assets"].as_array().unwrap().len(),1);
    assert_eq!(hdr["extra"]["colorManagement"]["assigned"]["attachment"],0);
    assert_eq!(Settings::read(&c.doc).unwrap(),cfg);
    assert_eq!(last.assets.len(),4);
}

#[test]
fn changes_in_a_legacy_editor_override_a_stale_native_record() {
    let mut d=drawing();
    settings(Kind::P3).apply(&mut d).unwrap();
    let mut received=snapshot(&d).1.doc;
    received.assets.remove(icc::ASSIGNED);
    received.metadata.remove(icc::SETTINGS);
    for replace_bytes in [false,true] {
        let mut old=received.clone();
        if replace_bytes {
            let data=old.assets.get_mut(&assets::key(0)).unwrap();
            Arc::make_mut(data)[89]^=1;
        } else {
            let root=old.metadata.get_mut(manifest::ROOT).unwrap();
            let mut meta:Value=serde_json::from_str(root).unwrap();
            meta["extra"]["colorManagement"]["embed"]=json!(true);
            *root=meta.to_string().into();
        }
        let edited=snapshot(&old).1;
        assert!(edited.warnings.iter().any(|s|s.contains("原生校样")));
        assert!(!edited.doc.metadata.contains_key(icc::SETTINGS));
        assert!(!edited.doc.assets.contains_key(icc::ASSIGNED));
        assert_eq!(edited.doc.assets,old.assets);
        if !replace_bytes {assert!(Settings::read(&edited.doc).unwrap().embed);}
    }
}

// Minimal directory probes. Only the tag envelope is tested here. No
// synthetic tag payload is passed to a color transform.
fn envelope(cmyk:bool)->Vec<u8> {
    let mut data=vec![0;164];
    data[..4].copy_from_slice(&164u32.to_be_bytes());
    data[8]=4;
    data[12..16].copy_from_slice(b"prtr");
    data[16..20].copy_from_slice(if cmyk {b"CMYK"}else{b"RGB "});
    data[20..24].copy_from_slice(b"XYZ ");
    data[36..40].copy_from_slice(b"acsp");
    data[128..132].copy_from_slice(&2u32.to_be_bytes());
    let keys=if cmyk {[b"A2B0",b"B2A1"]}else{[b"rTRC",b"gTRC"]};
    for (j,key) in keys.into_iter().enumerate() {
        let n=132+12*j;
        data[n..n+4].copy_from_slice(key);
        data[n+4..n+8].copy_from_slice(&156u32.to_be_bytes());
        data[n+8..n+12].copy_from_slice(&8u32.to_be_bytes());
    }
    data
}

#[test]
fn shared_tags_are_legal_but_profiles_must_fit_their_role_and_bounds() {
    let mut cmyk=envelope(true);
    let ctx=Context::standalone();
    let profile=json!({"id":"icc","attachment":0});
    let working=json!({"extra":{"colorManagement":{"assigned":profile}}});
    let proof=json!({"extra":{"colorManagement":{"proof":{"target":profile}}}});
    let check=|root:&Value,data:&[u8]|crate::media::check(root,&[(data,vec![data.len()])],&ctx);
    let mut rgb=envelope(false);
    assert!(check(&working,&rgb).is_ok());
    assert!(check(&proof,&cmyk).is_ok());
    assert!(check(&working,&cmyk).is_err());
    cmyk[144..148].copy_from_slice(b"A2B1");
    assert!(check(&proof,&cmyk).is_err());
    rgb[139]|=1;
    assert!(check(&working,&rgb).is_err());
    rgb[136..140].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(check(&working,&rgb).is_err());
}

#[test]
fn raw_profile_without_preferences_is_embedded_and_a_one_byte_tail_is_avoided() {
    let mut d=drawing();
    let mut bytes=Profile::builtin(Kind::Srgb).bytes().unwrap().to_vec();
    let n=(256u32<<10)+1;
    bytes.resize(n as usize,0);
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    d.assets.insert(icc::ASSIGNED.into(),bytes.clone().into());
    let (hdr,got)=snapshot(&d);
    assert_eq!(hdr["assets"][0]["parts"].as_array().unwrap().len(),2);
    assert_eq!(got.doc.assets[icc::ASSIGNED].as_ref(),bytes.as_slice());
    assert!(!got.doc.metadata.contains_key(icc::SETTINGS));
}

#[test]
fn reference_thumbnail_limit_uses_image_dimensions_even_when_the_photo_is_shared() {
    let board=json!({"referenceBoard":{"photos":[{"data":0,"thumb":0}]}});
    let ctx=Context::standalone();
    for width in [128u32,129] {
        let mut out=Cursor::new(vec![]);
        image::DynamicImage::new_rgba8(width,1).write_to(&mut out,image::ImageFormat::Png).unwrap();
        let data=out.into_inner();
        let accepted=crate::media::check(&board,&[(&data,vec![data.len()])],&ctx).is_ok();
        assert_eq!(accepted,width==128);
    }
}

#[test]
fn native_assignment_keeps_prior_proof_unknown_options_and_exact_normalized_coordinates() {
    let mut d=drawing();
    let previous=json!({
        "assigned":{"id":"sRGB-v4","future":{"working":17}},
        "proof":{"target":{"id":"craft-coated-fogra39","future":"ink"},"strength":48},
        "samples":[{"x":0.5,"y":0.0,"size":11,"future":"sampler"}],
        "future":{"screen":[44,19,8]}
    });
    d.metadata.insert(manifest::ROOT.into(),json!({"extra":{"colorManagement":previous}}).to_string().into());
    let cfg=settings(Kind::Rec709);
    cfg.apply(&mut d).unwrap();
    let (raw,copy)=snapshot(&d);
    let current=&raw["extra"]["colorManagement"];
    assert_eq!(current["assigned"]["future"],previous["assigned"]["future"]);
    assert_eq!(current["proof"],previous["proof"]);
    assert_eq!(current["samples"][0],previous["samples"][0]);
    assert_eq!(current["future"],previous["future"]);
    assert_eq!(Settings::read(&copy.doc).unwrap(),cfg);
}

#[test]
fn unknown_dense_fields_are_charged_before_copying_and_failure_is_atomic() {
    let mut d=drawing();
    settings(Kind::P3).apply(&mut d).unwrap();
    let mut header=json!({"extra":{"colorManagement":{"future":vec![0u8;8192]}}});
    let original=header.clone();
    let error=crate::profiles::bind(&mut header,&d,&Budget(128<<10)).unwrap_err();
    assert_eq!(error,BUDGET);
    assert_eq!(header,original);
    crate::profiles::bind(&mut header,&d,&Budget(4<<20)).unwrap();
    assert_eq!(header["extra"],original["extra"]);
}

#[test]
fn an_inconsistent_working_profile_is_preserved_in_native_storage_only() {
    let mut d=drawing();
    settings(Kind::P3).apply(&mut d).unwrap();
    d.assets.insert(icc::ASSIGNED.into(),Profile::builtin(Kind::Srgb).bytes().unwrap());
    let temp=tempdir().unwrap();
    let dest=temp.path().join("rejected.mds");
    let ctx=Context::standalone();
    assert!(write(&dest,&d,&png(),&ctx).unwrap_err().contains("MDS 2"));
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(),0);
    let backup=mousedraw_mds::encode(&d,13,&ctx).unwrap();
    let recovered=mousedraw_mds::decode_with_limit(&backup,LIMIT,&ctx).unwrap();
    assert_eq!(recovered.assets,d.assets);
    assert_eq!(recovered.metadata,d.metadata);
}
