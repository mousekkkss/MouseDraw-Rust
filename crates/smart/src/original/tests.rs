use super::*;
use std::io::Cursor;
use mousedraw_output as output;
mod clip;
const CAP:usize=96*MIB;

#[test]
fn typed_mds_attachments_cannot_return_unsanitized_payloads(){
    let ctx=Context::standalone();
    let mut child=scene();
    child.metadata.insert("mds1.root".into(),
        r#"{"extra":{"boxes":[{"id":"k","x":0,"y":0,"w":1,"h":1,"transport":{"token":"example"}}]}}"#.into());
    let unsafe_bytes:Arc<[u8]>=mds::encode_embedded(&child,CAP,&ctx).unwrap().into();
    assert!(!io::from_bytes(&unsafe_bytes,CAP,&ctx).unwrap().warnings.is_empty());
    assert!(Source::from_bytes(unsafe_bytes.clone(),"content.mds",CAP,&ctx).is_err());
    assert!(Source::from_document(child,"content",CAP,&ctx).is_err());
    let mut host=scene();
    host.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"source":8,"attachment":4,"format":"mds","name":"old.mds"}}"#.into());
    host.assets.insert("mds1.asset.4".into(),unsafe_bytes.clone());
    assert!(extract_content(&host,host.active,CAP,&ctx).is_err());
    assert!(Arc::ptr_eq(&host.assets["mds1.asset.4"],&unsafe_bytes));
}

#[test]
fn reference_picker_returns_full_archived_photo_and_never_a_thumbnail_or_path(){
    let ctx=Context::standalone();
    let mut d=scene();
    let data=image(output::Format::Png);
    let thumb=image(output::Format::Jpeg);
    d.metadata.insert("mds1.root".into(),serde_json::json!({
        "referenceBoard":{"version":2,"photos":[
            {"data":0,"thumb":1,"name":"../../pictures/study.jpg","view":{"angle":43}},
            {"data":0,"thumb":1,"name":"\u{202e}C:\\example\\detail"}
        ]}
    }).to_string().into());
    d.metadata.insert("mds1.parts".into(),serde_json::json!([[data.len()],[thumb.len()]]).to_string().into());
    d.assets.insert("mds1.asset.0".into(),data.clone());
    d.assets.insert("mds1.asset.1".into(),thumb);
    assert!(has_original(&d));
    assert!(!has_legacy_crop(&d));
    let items=original_choices(&d,CAP,&ctx).unwrap();
    assert_eq!(items.len(),2);
    assert_eq!(items[0].0,Attachment::Reference(0));
    assert!(items[0].1.contains("study")&&!items[0].1.contains('/'));
    assert!(!items[1].1.contains('\\')&&!items[1].1.contains('\u{202e}'));
    let content=extract_original(&d,items[0].0,"unused",CAP,&ctx).unwrap();
    assert_eq!(content.kind,PayloadKind::Reference);
    assert!(content.name.ends_with(".png"));
    assert!(!content.name.contains(".jpg"));
    assert!(Arc::ptr_eq(&content.data,&data));
    assert!(extract_original(&d,Attachment::Reference(2),"unused",CAP,&ctx).is_err());
    assert!(extract_original(&d,Attachment::Reference(0),"unused",512,&ctx).is_err());
    d.assets.remove("mds1.asset.0");
    assert!(extract_original(&d,Attachment::Reference(0),"unused",CAP,&ctx).is_err());
    d.metadata.remove("mds1.root");
    assert!(!has_original(&d));
}

fn scene()->Document{
    let mut d=Document::new(5,3,Depth::Sixteen).unwrap();
    d.paper=None;
    let row=d.active_mut().pixels.row_mut(1,2,5);
    row[0]=[2571,25,17,42007];
    row[1]=[1,5,13,0];
    d
}
fn image(format:output::Format)->Arc<[u8]>{
    let mut out=Cursor::new(Vec::new());
    let settings=output::Settings{format,paper:false,depth:Some(Depth::Sixteen),..Default::default()};
    output::write(&mut out,&scene(),&settings,CAP,&Context::standalone()).unwrap();
    out.into_inner().into()
}

#[test]
fn placed_png_and_jpeg_retain_the_exact_file_after_several_child_commits(){
    let ctx=Context::standalone();
    for (format,ext) in [(output::Format::Jpeg,"jpg"),(output::Format::Png,"png")]{
        let mut out=Cursor::new(Vec::new());
        let settings=output::Settings{format,paper:false,depth:Some(Depth::Eight),..Default::default()};
        output::write(&mut out,&scene(),&settings,CAP,&ctx).unwrap();
        let data:Arc<[u8]>=out.into_inner().into();
        let input=Source::from_bytes(data.clone(),"placed",CAP,&ctx).unwrap();
        assert!(!has_original(&input.doc));
        let mut host=scene();
        let id=place(&mut host,input,Fit::Actual,false,CAP,&ctx).unwrap();
        for iteration in 0..3{
            let (name,mut doc)=edit_source(&host,id,CAP,&ctx).unwrap();
            assert_eq!(doc.assets.values().filter(|v|v.as_ref()==data.as_ref()).count(),1);
            let options=original_choices(&doc,CAP,&ctx).unwrap();
            assert_eq!(options.len(),1);
            assert_eq!(options[0].0,Attachment::Placed);
            let copy=extract_original(&doc,Attachment::Placed,"file.mds",CAP,&ctx).unwrap();
            if iteration==0{assert!(Arc::ptr_eq(&copy.data,&data));}
            assert_eq!(copy.data,data);
            assert_eq!(copy.name,format!("file - 原件.{ext}"));
            if iteration==2{break;}
            doc.active_mut().pixels.row_mut(2,1,5)[0]=[65535,0,0,65535];
            let next=Source::from_document(doc,&name,CAP,&ctx).unwrap();
            assert_eq!(replace(&mut host,id,next,None,false,CAP,&ctx).unwrap(),1);
            host=mds::decode_with_limit(&mds::encode(&host,iteration+2,&ctx).unwrap(),CAP,&ctx).unwrap();
            assert_eq!(info(&host,id).unwrap().format,Format::Mds);
        }
    }
}

#[test]
fn the_child_editor_never_wraps_native_history_or_duplicates_a_valid_attachment(){
    let ctx=Context::standalone();
    let mut d=scene();
    let native=Source::from_document(scene(),"native",CAP,&ctx).unwrap();
    let id=place(&mut d,native,Fit::Actual,false,CAP,&ctx).unwrap();
    let (_,editor)=edit_source(&d,id,CAP,&ctx).unwrap();
    assert!(!has_original(&editor));
    assert!(editor.assets.is_empty());
    let tiff=image(output::Format::Tiff);
    let s=Source::from_bytes(tiff.clone(),"placed",CAP,&ctx).unwrap();
    let id=place(&mut d,s,Fit::Actual,false,CAP,&ctx).unwrap();
    let (_,editor)=edit_source(&d,id,CAP,&ctx).unwrap();
    assert!(Arc::ptr_eq(&editor.assets[io::ORIGINAL_KEY],&tiff));
    assert!(!Attachment::Placed.present(&editor));
    let mut changed=source(&d,id,CAP,&ctx).unwrap();
    changed.doc.assets.insert(io::ORIGINAL_KEY.into(),image(output::Format::Jpeg));
    assert!(into_editor(changed,CAP,&ctx).is_err());
}

#[test]
fn plain_import_preserves_file_bytes_across_edits_tab_saves_and_projection(){
    let ctx=Context::standalone();
    let tiff=image(output::Format::Tiff);
    let mut d=io::from_bytes(&tiff,CAP,&ctx).unwrap().doc;
    assert!(has_original(&d));
    d.active_mut().pixels.row_mut(1,2,5)[0]=[4,5,6,65535];
    let saved=mds::encode(&d,45,&ctx).unwrap();
    let d=mds::decode_with_limit(&saved,CAP,&ctx).unwrap();
    let original=extract_original(&d,Attachment::Document,"folder/study.mds",CAP,&ctx).unwrap();
    assert_eq!(original.kind,PayloadKind::Original);
    assert_eq!(original.name,"study - 原件.tif");
    assert_eq!(original.data,tiff);
    assert!(Arc::ptr_eq(&d.assets[io::ORIGINAL_KEY],&original.data));
    let mut host=scene();
    let item=Source::from_bytes(original.data,"\\another\\sample.TIFF",CAP,&ctx).unwrap();
    assert_eq!(item.format,Format::Tif);
    let id=place(&mut host,item,Fit::Actual,false,CAP,&ctx).unwrap();
    transform(&mut host,id,[1.,0.,10.,0.,1.,0.,0.,0.,1.],CAP,&ctx).unwrap();
    let copy=extract_content(&host,id,CAP,&ctx).unwrap();
    assert_eq!(copy.kind,PayloadKind::Object);
    assert_eq!(copy.name,"sample.tif");
    assert_eq!(copy.data,tiff);
    let key=info(&host,id).unwrap().key();
    host.assets.insert(key,image(output::Format::Png));
    assert!(extract_content(&host,id,CAP,&ctx).is_err());
}

#[test]
fn archived_crop_is_available_for_export_without_touching_the_current_layer(){
    let ctx=Context::standalone();
    let mut d=scene();
    let bytes:Arc<[u8]>=mds::encode_embedded(&d,CAP,&ctx).unwrap().into();
    d.assets.insert(CROP_SOURCE.into(),bytes.clone());
    assert!(!has_original(&d));
    d.metadata.insert(CROP_SOURCE.into(),r#"{"offset":[2,1]}"#.into());
    d.active_mut().pixels=Tiles::default();
    assert!(has_original(&d));
    let choices=original_choices(&d,CAP,&ctx).unwrap();
    assert_eq!(choices.len(),1);
    assert_eq!(choices[0].0,Attachment::NativeCrop);
    for offset in [None,Some([2,1])]{
        // Read pre-checksum projects and current bound records.
        let copy=extract_original(&d,Attachment::NativeCrop,"drawing.mds",CAP,&ctx).unwrap();
        assert_eq!(copy.name,"drawing - 裁剪前快照.mds");
        assert_eq!(copy.kind,PayloadKind::NativeCrop);
        assert!(Arc::ptr_eq(&copy.data,&bytes));
        let before=mds::decode_with_limit(&copy.data,CAP,&ctx).unwrap();
        assert_eq!(before.active_layer().pixels.pixel(2,2),[1,5,13,0]);
        assert!(d.active_layer().pixels.is_empty());
        d.metadata.insert(CROP_SOURCE.into(),crop_record(&bytes,offset,&ctx).unwrap());
    }
    let mut name:serde_json::Value=serde_json::from_str(&d.metadata[CROP_SOURCE]).unwrap();
    name["offset"]=serde_json::json!([2,0]);
    d.metadata.insert(CROP_SOURCE.into(),name.to_string().into());
    assert!(extract_original(&d,Attachment::NativeCrop,"x",CAP,&ctx).is_err());
    assert!(recover_crop(&d,CAP,&ctx).is_err());
    d.metadata.insert(CROP_SOURCE.into(),crop_record(&bytes,None,&ctx).unwrap());
    let mut other=scene();
    other.active_mut().pixels.row_mut(1,2,5)[0][0]=9;
    d.assets.insert(CROP_SOURCE.into(),mds::encode_embedded(&other,CAP,&ctx).unwrap().into());
    assert!(extract_original(&d,Attachment::NativeCrop,"x",CAP,&ctx).is_err());
    assert!(recover_crop(&d,CAP,&ctx).is_err());
    assert!(d.active_layer().pixels.is_empty());
}

#[test]
fn native_crop_rejects_appended_data_nested_sources_and_protected_settings(){
    let ctx=Context::standalone();
    let mut d=scene();
    let original=mds::encode_embedded(&scene(),CAP,&ctx).unwrap();
    let mut nested=scene();
    nested.assets.insert(CROP_SOURCE.into(),original.clone().into());
    nested.metadata.insert(CROP_SOURCE.into(),crop_record(&original,None,&ctx).unwrap());
    let mut private=scene();
    private.metadata.insert("mds1.root".into(),
        r#"{"extra":{"nai":{"service":{"apiKey":"synthetic"}}}}"#.into());
    let mut trailing=original;
    trailing.extend_from_slice(b"unfinished");
    for data in [trailing,mds::encode_embedded(&nested,CAP,&ctx).unwrap(),
        mds::encode_embedded(&private,CAP,&ctx).unwrap(),mds::encode(&scene(),24,&ctx).unwrap()]{
        d.metadata.insert(CROP_SOURCE.into(),crop_record(&data,None,&ctx).unwrap());
        d.assets.insert(CROP_SOURCE.into(),data.into());
        assert!(extract_original(&d,Attachment::NativeCrop,"x",CAP,&ctx).is_err());
        assert_eq!(d.active_layer().pixels.pixel(2,2),[1,5,13,0]);
    }
}

#[test]
fn only_an_explicit_approved_slot_and_valid_source_can_supply_an_export(){
    let ctx=Context::standalone();
    let mut d=scene();
    let png=image(output::Format::Png);
    d.assets.insert("some-other-attachment".into(),png.clone());
    d.active_mut().metadata.insert("interchange.source".into(),r#""some-other-attachment""#.into());
    assert!(!has_original(&d));
    d.assets.insert(io::photoshop::ORIGINAL_KEY.into(),png.clone());
    d.assets.insert(SVG.into(),png.clone());
    d.assets.insert(io::ORIGINAL_KEY.into(),b"CSFCHUNKnot-complete".as_slice().into());
    assert_eq!(Format::detect(&d.assets[io::ORIGINAL_KEY]),Some(Format::Clip));
    assert!(Source::from_bytes(d.assets[io::ORIGINAL_KEY].clone(),"broken",CAP,&ctx).is_err());
    for slot in Attachment::ALL{assert!(extract_original(&d,slot,"x",CAP,&ctx).is_err());}
    for format in [output::Format::Psd,output::Format::Psb]{
        let psd=image(format);
        d.assets.insert(io::photoshop::ORIGINAL_KEY.into(),psd.clone());
        let out=extract_original(&d,Attachment::Photoshop,"safe",CAP,&ctx).unwrap();
        assert_eq!(out.name,format!("safe - 原件.{}",format.extension()));
        assert_eq!(out.data,psd);
        assert!(extract_original(&d,Attachment::Photoshop,"x",64,&ctx).is_err());
    }
    let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="8"><path d="M0 0H1V1Z"/></svg>"#;
    d.assets.insert(SVG.into(),svg.as_slice().into());
    let copy=extract_original(&d,Attachment::Svg,"safe",CAP,&ctx).unwrap();
    assert_eq!(copy.data.as_ref(),svg.as_slice());
    d.assets.insert(SVG.into(),b"<svg><script/></svg>".as_slice().into());
    assert!(extract_original(&d,Attachment::Svg,"safe",CAP,&ctx).is_err());
}

#[test]
fn legacy_develop_uses_the_asset_not_the_cached_pixels_or_link_text(){
    let ctx=Context::standalone();
    let mut d=scene();
    let source=image(output::Format::Tiff);
    d.assets.insert("mds1.asset.5".into(),source.clone());
    let raw=serde_json::json!({"smart":{"source":12,"develop":{"format":"tiff","name":"../a/print.tiff",
        "attachment":5,"settings":{"exposure":2}}}}).to_string();
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),raw.clone().into());
    let copy=extract_content(&d,d.active,CAP,&ctx).unwrap();
    assert_eq!(copy.name,"print.tif");
    assert_eq!(copy.data,source);
    assert_eq!(&*d.active_layer().metadata[effect::OLD_ROW],raw.as_str());
    assert!(!d.active_layer().metadata.contains_key(META));
    d.assets.insert("mds1.asset.5".into(),image(output::Format::Png));
    assert!(extract_content(&d,d.active,CAP,&ctx).is_err());
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"source":12,"linked":{"path":"not-a-file"},"format":"png","attachment":5,"name":"sample"}}"#.into());
    let valid=extract_content(&d,d.active,CAP,&ctx).unwrap();
    assert_eq!(valid.name,"sample.png");
    assert_eq!(valid.data,d.assets["mds1.asset.5"]);
}

#[test]
fn a_legacy_object_without_an_attachment_can_only_claim_its_source_pixels(){
    let ctx=Context::standalone();
    let mut d=scene();
    d.planes.insert("mds1.plane.5".into(),d.active_layer().pixels.clone());
    d.active_mut().pixels=Tiles::default();
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"source":5,"linked":{"path":"../not-a-file"}}}"#.into());
    let content=extract_content(&d,d.active,CAP,&ctx).unwrap();
    assert_eq!(content.kind,PayloadKind::Pixels);
    assert!(content.name.ends_with(".png"));
    let p=io::from_bytes(&content.data,CAP,&ctx).unwrap().doc;
    assert_eq!(p.depth,Depth::Sixteen);
    assert_eq!(p.layers[0].pixels.pixel(1,2),[2571,25,17,42007]);
    assert_eq!(p.layers[0].pixels.pixel(2,2),[1,5,13,0]);
}

#[test]
fn sensor_containers_use_their_detected_extension_and_check_the_archived_digest(){
    let ctx=Context::standalone();
    let data:Arc<[u8]>=crate::camera_fixture::dng(1).into();
    let item=Source::from_bytes(data.clone(),"sensor.tif",CAP,&ctx).unwrap();
    assert_eq!(item.format,Format::Raw);
    let mut d=item.doc.clone();
    let original=extract_original(&d,Attachment::Document,"study",CAP,&ctx).unwrap();
    let ext=camera::detected_extension(&data).unwrap();
    assert_ne!(ext,"tif");
    assert!(camera::extension(ext));
    assert_eq!(original.name,format!("study - 原件.{ext}"));
    assert_eq!(original.data,data);
    d.assets.insert(io::ORIGINAL_KEY.into(),crate::camera_fixture::dng(8).into());
    assert!(extract_original(&d,Attachment::Document,"study",CAP,&ctx).is_err());
    let mut host=scene();
    let id=place(&mut host,item,Fit::Contain,false,CAP,&ctx).unwrap();
    let saved=extract_content(&host,id,CAP,&ctx).unwrap();
    assert_eq!(saved.name,format!("sensor.{ext}"));
    assert_eq!(saved.data,data);
    let mut previous=info(&host,id).unwrap();
    previous.format=Format::Tif;
    previous.store(host.active_mut()).unwrap();
    let earlier=extract_content(&host,id,CAP,&ctx).unwrap();
    assert_eq!(earlier.name,saved.name);
    assert_eq!(earlier.data,data);
}

#[test]
fn paths_windows_devices_and_direction_overrides_do_not_enter_suggested_names(){
    assert_eq!(filename("../folder/CON.png","png"),"_CON.png");
    assert_eq!(filename("LPT².psd","psd"),"_LPT².psd");
    assert_eq!(filename("foo:report\u{202e}\u{200e}.jpg","png"),"report.png");
    assert_eq!(filename("a/b\\c.clip","clip"),"c.clip");
}

#[test]
fn unpacked_camera_never_binds_a_child_sensor_to_the_outer_original(){
    let ctx=Context::standalone();
    let outside:Arc<[u8]>=crate::camera_fixture::dng(1).into();
    let inside:Arc<[u8]>=crate::camera_fixture::dng(6).into();
    let mut parent=io::from_bytes(&outside,CAP,&ctx).unwrap().doc;
    let id=place(&mut parent,Source::from_bytes(inside.clone(),"inner",CAP,&ctx).unwrap(),Fit::Contain,false,CAP,&ctx).unwrap();
    let (group,backup)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(backup);
    assert!(!parent.layer(id).unwrap().visible);
    let extracted=parent.layers.iter().find(|l|l.parent==Some(group)).unwrap();
    assert!(!extracted.pixels.is_empty());
    assert!(camera::report(extracted).is_none());
    assert!(camera::Source::for_layer(&parent,extracted).is_none());
    assert!(!extracted.metadata.contains_key("interchange.source"));
    let bytes=mds::encode(&parent,12,&ctx).unwrap();
    let reopened=mds::decode_with_limit(&bytes,CAP,&ctx).unwrap();
    let root=extract_original(&reopened,Attachment::Document,"outer",CAP,&ctx).unwrap();
    let child=extract_content(&reopened,id,CAP,&ctx).unwrap();
    assert_eq!(root.data,outside);
    assert_eq!(child.data,inside);
    assert_ne!(root.data,child.data);
}

#[test]
fn arbitrary_legacy_strings_are_not_attachments_and_a_wrong_origin_stops_recovery(){
    let ctx=Context::standalone();
    let mut d=scene();
    let source=image(output::Format::Png);
    d.assets.insert(io::ORIGINAL_KEY.into(),source.clone());
    d.assets.insert("interchange.profile.9".into(),b"profile".as_slice().into());
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"extra":{"title":"interchange.original","text":"interchange.profile.9"}}"#.into());
    let layer=isolate_layer(&d,d.active).unwrap();
    assert!(!has_original(&layer));
    assert!(!layer.assets.contains_key("interchange.profile.9"));
    d.active_mut().metadata.insert("interchange.source".into(),r#""interchange.original""#.into());
    d.active_mut().metadata.insert("interchange.profile".into(),r#""interchange.profile.9""#.into());
    let layer=isolate_layer(&d,d.active).unwrap();
    assert_eq!(layer.assets["interchange.profile.9"],d.assets["interchange.profile.9"]);
    assert!(Arc::ptr_eq(&source,&layer.assets[io::ORIGINAL_KEY]));
    d.active_mut().metadata.insert("interchange.tiff.samples.v1".into(),"{}".into());
    assert!(extract_original(&d,Attachment::Document,"wrong",CAP,&ctx).is_err());
    d.active_mut().metadata.remove("interchange.tiff.samples.v1");
    d.metadata.insert(io::clip::REPORT.into(),r#"{"sourceEmbedded":true}"#.into());
    assert!(extract_original(&d,Attachment::Document,"wrong",CAP,&ctx).is_err());
    assert_eq!(d.assets[io::ORIGINAL_KEY],source);
}

#[test]
fn verifies_digest_before_decoding_and_keeps_the_mdraw_envelope_identifiable(){
    use io::clipboard::{encode,Format as Encoding};
    let ctx=Context::standalone();
    let pixels=scene();
    let png=encode(Encoding::Png,pixels.dimensions(),Depth::Eight,&pixels.active_layer().pixels,CAP,&ctx).unwrap();
    let manifest=serde_json::to_vec(&serde_json::json!({
        "width":5,"height":3,"dpi":72,"active":"paint",
        "layers":[{"id":"paint","name":"sample","image":0}],
        "planes":[{"size":png.len(),"hash":source::hash(&png,&ctx).unwrap()}],
    })).unwrap();
    let mut raw=b"MDRAW001".to_vec();
    raw.extend((manifest.len()as u32).to_le_bytes());
    raw.extend(manifest);
    raw.extend(png);
    let data:Arc<[u8]>=raw.into();
    let src=Source::from_bytes(data.clone(),"sample",CAP,&ctx).unwrap();
    assert_eq!(src.format,Format::Mdraw);
    let mut doc=scene();
    let id=place(&mut doc,src,Fit::Actual,false,CAP,&ctx).unwrap();
    let mut item=info(&doc,id).unwrap();
    assert_eq!(item.filename(),"sample.mdraw");
    item.format=Format::Mds;
    item.store(doc.active_mut()).unwrap();
    let (name,saved)=export_bytes(&doc,id,CAP,&ctx).unwrap();
    assert_eq!(name,"sample.mdraw");
    assert_eq!(saved,data);
    // The stale bytes retain the identifying header but have no manifest.
    // A decoder error would mean the digest guard did not run first.
    doc.assets.insert(item.key(),b"MDRAW001".as_slice().into());
    assert_eq!(export_bytes(&doc,id,CAP,&ctx).unwrap_err(),BAD);
}
