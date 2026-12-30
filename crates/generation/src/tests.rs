use super::*;
use mousedraw_canvas::{Depth,Document,Layer,Selection};
use mousedraw_refine::{Board,Project};

const CAP:usize=64*MIB;
fn settings(mode:Mode)->Params{
    Params{mode,width:64,height:64,prompt:"雾中的港口".into(),seed:"42".into(),..Default::default()}
}
fn drawing()->Document{
    let mut doc=Document::new(257,97,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.layers[0].pixels.row_mut(20,11,257)[0]=[47123,28179,257,32917];
    doc
}
fn decode(data:&[u8])->image::RgbaImage{image::load_from_memory(data).unwrap().into_rgba8()}
#[test]
fn narrow_strokes_between_sample_centres_survive_and_exact_mask_is_kept_for_pasting(){
    let mut doc=drawing();
    let mut matte=Selection::new(doc.dimensions(),0);
    matte.row_mut(253,96)[0]=19;
    matte.row_mut(125,31)[0]=33111;
    doc.selection=Some(matte.clone());
    let p=settings(Mode::Inpaint);
    let plan=Plan::build(&p,doc.dimensions(),selection_bounds(&doc),None,0).unwrap();
    let input=prepare(&plan,&doc,CAP,&Context::standalone()).unwrap();
    let upload=decode(input.mask.as_ref().unwrap());
    assert_eq!(upload.dimensions(),(64,64));
    assert!(upload.get_pixel(63,63)[0]>0);
    assert!(upload.get_pixel(31,20)[0]>0);
    let retained=input.coverage.unwrap();
    assert!(retained.same(&matte));
    assert_eq!(retained.value(253,96),19);
    assert_eq!(retained.value(125,31),33111);
    assert_eq!(retained.value(252,96),0);
}
#[test]
fn independently_rounded_grid_bounds_partition_an_odd_canvas_exactly(){
    let p=settings(Mode::Refine);
    let frames=grid([257,97],7,3,&p).unwrap();
    let mut pixels=vec![0u8;257*97];
    for f in frames{
        assert!(inside(f.area,[257,97]));
        let [x,y,w,h]=f.area;
        for j in y..y+h{for i in x..x+w{pixels[(i+j*257)as usize]+=1;}}
    }
    assert!(pixels.iter().all(|&v|v==1));
    assert!(grid([257,97],32,5,&p).is_err());
    assert!(grid([257,97],0,2,&p).is_err());
    assert_eq!(padded([0,0,8,7],[20,26],10).unwrap(),[0,0,18,17]);
    assert!(padded([1,0,i32::MAX,26],[20,26],10).is_err());
}
#[test]
fn per_region_override_resolves_seeds_including_wrap_and_prompt_order_without_mutating_the_global(){
    let mut p=settings(Mode::Refine);p.noise=0.21;
    let mut f=Frame::new([10,15,107,69]);
    f.prompt="  远山 , 雾中的港口 ".into();f.negative="文字".into();
    f.strength=0.77;f.noise=0.01;f.seed_mode="fixed".into();f.seed=u32::MAX.to_string();
    f.extra=json!({"strengthOwn":true,"noiseOwn":false,"incrementSeed":true,"model":"nai-diffusion-5-full"});
    let plan=Plan::build(&p,[257,97],None,Some(&f),2).unwrap();
    assert_eq!(plan.seed,1);
    assert_eq!(plan.params.prompt,"雾中的港口, 远山");
    assert_eq!(plan.params.strength,0.77);
    assert_eq!(plan.params.noise,0.21);
    assert_eq!(plan.params.model,"nai-diffusion-5-full");
    assert_eq!(plan.params.schedule,"karras");
    assert_eq!(plan.area,Some([0,0,149,97]));
    assert_eq!(plan.params.size(),fit([149,97],FIT_LIMIT));
    assert_eq!(p.strength,0.5);assert_eq!(p.seed,"42");
    f.enabled=false;assert!(Plan::build(&p,[257,97],None,Some(&f),2).is_err());
}
#[test]
fn text_only_cannot_accidentally_include_the_document_or_mask(){
    let doc=drawing();let p=settings(Mode::Text);
    let plan=Plan::build(&p,doc.dimensions(),None,None,0).unwrap();
    let input=prepare(&plan,&doc,CAP,&Context::standalone()).unwrap();
    assert!(input.image.is_none()&&input.coverage.is_none()&&input.mask.is_none());
    assert_eq!(plan.area,None);assert_eq!(input.bytes(),0);
    let mut injected=json!({"prompt":"city","accessToken":"synthetic","destination":"not-a-url","seed":4477});
    let sanitized=Params::from_value(&injected).unwrap().value().unwrap();
    assert_eq!(sanitized["seed"],"4477");
    assert!(sanitized.get("destination").is_none()&&sanitized.get("accessToken").is_none());
    injected["seed"]=json!(false);assert!(Params::from_value(&injected).is_err());
}
#[test]
fn source_is_frozen_and_raw_layer_alpha_is_combined_with_soft_selection_at_original_precision(){
    let mut doc=drawing();
    let mut s=Selection::new(doc.dimensions(),0);
    s.row_mut(20,11)[0]=49156;doc.selection=Some(s);
    let mut p=settings(Mode::Image);
    p.scope=Scope::Selection;p.source=Source::Layer;p.padding=8;p.auto_fit=false;
    let plan=Plan::build(&p,doc.dimensions(),selection_bounds(&doc),None,0).unwrap();
    assert_eq!(plan.target(),[12,3,17,17]);
    let frozen=doc.clone();doc.active_mut().pixels.row_mut(20,11,257)[0]=[0;4];
    let input=prepare(&plan,&frozen,CAP,&Context::standalone()).unwrap();
    let mask=input.coverage.as_ref().unwrap();
    assert_eq!(mask.value(20,11),mousedraw_canvas::mul(49156,32917));
    assert_eq!(mask.value(19,11),0);
    assert!(prepare(&plan,&doc,50,&Context::standalone()).is_err());
    let pixel=decode(input.image.as_ref().unwrap()).get_pixel(31,31).0;
    assert_eq!(&pixel[..3],&[183,110,1]);
    assert!(pixel[3]>0&&pixel[3]<255);
}
#[test]
fn filtered_sources_preserve_clip_boundaries_and_reject_missing_members(){
    let mut doc=drawing();let mut p=settings(Mode::Image);
    p.source=Source::Picked;p.source_ids=vec![layer_key(&doc.layers[0])];
    let mut unrelated=Layer::empty(2,"不要上传");
    unrelated.pixels.row_mut(20,11,257)[0]=[65535;4];
    let mut clipped=Layer::empty(3,"剪贴");clipped.clip=true;
    clipped.pixels.row_mut(20,11,257)[0]=[65535;4];
    p.source_ids.push(layer_key(&clipped));
    doc.layers.extend([unrelated,clipped]);
    let ctx=Context::standalone();
    let shown=snapshot(&doc,&p,CAP,&ctx).unwrap();
    assert_eq!(shown.sample(20,11),doc.layers[0].pixels.pixel(20,11));
    p.source_ids=vec!["missing".into()];assert!(snapshot(&doc,&p,CAP,&ctx).is_err());
    p.source_ids=vec![layer_key(&doc.layers[2])];assert!(snapshot(&doc,&p,CAP,&ctx).is_err());
}

fn square()->Bytes{
    let d=Document::new(64,64,Depth::Eight).unwrap();
    let p=settings(Mode::Image);
    let plan=Plan::build(&p,[64;2],None,None,0).unwrap();
    prepare(&plan,&d,CAP,&Context::standalone()).unwrap().image.unwrap()
}
#[test]
fn persisted_history_preserves_sparse_16_bit_selection_and_detects_corruption_and_path_escape(){
    let tmp=tempfile::tempdir().unwrap();
    let ctx=Context::standalone();
    let store=history::Library::new(tmp.path());
    assert!(store.scan(16,&ctx).unwrap().is_empty());
    let mut doc=drawing();
    let mut mask=Selection::new(doc.dimensions(),65535);
    mask.row_mut(1,2)[0]=13999;
    mask.row_mut(256,96)[0]=0;
    doc.selection=Some(mask.clone());
    let mut p=settings(Mode::Inpaint);p.seed.clear();
    let plan=Plan::build(&p,doc.dimensions(),selection_bounds(&doc),None,0).unwrap();
    let image=square();
    let a=store.save(&plan,&image,Some(&mask),3456,&ctx).unwrap();
    let b=store.save(&plan,&image,Some(&mask),888,&ctx).unwrap();
    let first=store.scan(1,&ctx).unwrap().pop().unwrap();
    let rest=store.page(Some(&first.id),2,&ctx).unwrap();
    assert_eq!(rest.len(),1);
    assert_ne!(rest[0].id,first.id);
    let record=store.get(&a.id,CAP,&ctx).unwrap();
    assert!(record.picture==image);
    assert!(store.picture(&a.id,CAP,&ctx).unwrap()==image);
    assert_eq!(record.plan.params.seed,plan.seed.to_string());
    let again=record.coverage.unwrap();
    for [x,y] in [[1,2],[250,7],[256,96]]{assert_eq!(again.value(x,y),mask.value(x,y));}
    assert!(store.get(&a.id,1024,&ctx).is_err());
    assert!(store.delete("../other").is_err());
    assert!(store.get("D:/folder",CAP,&ctx).is_err());
    let file=tmp.path().join("generation-history").join(format!("{}.mdgen",a.id));
    let mut wrong=std::fs::read(&file).unwrap();
    *wrong.last_mut().unwrap()^=128;
    std::fs::write(&file,&wrong).unwrap();
    assert!(store.get(&a.id,CAP,&ctx).is_err());
    assert!(store.picture(&a.id,CAP,&ctx).is_err());
    assert!(store.get(&b.id,CAP,&ctx).is_ok());
    store.delete(&a.id).unwrap();
    assert_eq!(store.scan(128,&ctx).unwrap().len(),1);
    assert!(store.delete(&a.id).is_err());
}
#[test]
fn layer_placement_respects_existing_paint_and_does_not_replace_a_newer_choice(){
    let mut doc=drawing();let ctx=Context::standalone();let size=doc.dimensions();
    let mut project=Project::default();
    let mut frame=Frame::new([3,1,110,72]);frame.overlap=0;frame.feather=0;
    project.boxes.push(frame.clone());project.write(&mut doc).unwrap();
    let p=settings(Mode::Refine);
    let plan=Plan::build(&p,size,None,Some(&frame),0).unwrap();
    let image=square();
    let layer=layer_pixels(&plan,&image,None,doc.depth,CAP,&ctx).unwrap();
    let first=insert(&mut doc,&plan,layer.clone(),false,CAP,&ctx).unwrap();
    assert!(doc.layer(first).unwrap().visible);
    let original=doc.layers[0].id;doc.active=original;
    let new_color=[4321,111,0,65535];
    doc.active_mut().pixels.row_mut(8,5,257)[0]=new_color;
    let second=insert(&mut doc,&plan,layer.clone(),true,CAP,&ctx).unwrap();
    assert!(!doc.layer(second).unwrap().visible);
    assert!(doc.layer(first).unwrap().visible);
    assert_eq!(doc.active,original);
    assert_eq!(doc.active_layer().pixels.pixel(8,5),new_color);
    let mut board=Board::new(size);board.boxes.push(frame.clone());
    let chosen=keep_candidate(&mut board,&plan,image.clone(),false,10).unwrap();
    let late=keep_candidate(&mut board,&plan,image.clone(),true,20).unwrap();
    assert_ne!(chosen,late);assert_eq!(board.boxes[0].current().unwrap().id,chosen);
    assert_eq!(board.count(),2);
    board.boxes[0].area[0]+=1;
    assert!(keep_candidate(&mut board,&plan,image,false,30).is_err());
    let mut moved=plan.clone();moved.area=Some([5,5,111,74]);
    assert!(insert(&mut doc,&moved,layer,false,CAP,&ctx).is_err());
    assert_eq!(doc.layers.len(),3);
}
#[test]
fn zip_crc_truncation_and_json_images_are_normalized_without_extracting_to_disk(){
    use base64::{Engine as _,engine::general_purpose::STANDARD};
    use std::io::{Cursor,Write};
    let src=square();let ctx=Context::standalone();
    let make=|name:&str|{
        let mut z=zip::ZipWriter::new(Cursor::new(Vec::new()));
        z.start_file(name,zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored)).unwrap();
        z.write_all(&src).unwrap();
        z.finish().unwrap().into_inner()
    };
    let encoded=make("output/primary.png");
    let clean=response_image(encoded.clone(),CAP,&ctx).unwrap();
    let json=serde_json::to_vec(&json!({"images":[{"image":STANDARD.encode(&src)}],"other":"ignore"})).unwrap();
    assert!(response_image(json,CAP,&ctx).unwrap()==clean);
    assert!(decode(&clean)==decode(&src));
    assert!(response_image(make("../hidden.png"),CAP,&ctx).is_err());
    assert!(response_image(encoded[..encoded.len()-1].to_vec(),CAP,&ctx).is_err());
    let mut corrupted=encoded;
    let at=corrupted.windows(8).position(|a|a==&src[..8]).unwrap();
    corrupted[at+12]^=1;
    assert!(response_image(corrupted,CAP,&ctx).is_err());
    assert!(response_image(make("x.png"),8,&ctx).is_err());
}
#[test]
fn estimated_allowance_and_local_service_do_not_share_model_or_reference_rules(){
    use novel::*;
    let account=Account::parse(&json!({"active":true,"tier":3,"usage":{"isNegative":true},
        "trainingStepsLeft":{"fixedTrainingStepsLeft":100,"purchasedTrainingSteps":501}})).unwrap();
    assert!(account.opus&&!account.v5);assert_eq!(account.balance,601);
    let mut p=settings(Mode::Text);p.set_size([1024,1024]);
    let make=|p:&Params|Plan::build(p,[1024;2],None,None,0).unwrap();
    let cache=Encodings::default();
    let cost=|p:&Params,a|estimate([(&make(p),&[][..])],a,&cache).unwrap().total();
    assert_eq!(cost(&p,Some(account)),0);
    assert!(cost(&p,None)>0);
    p.steps=29;assert!(cost(&p,Some(account))>0);
    p.steps=28;p.mode=Mode::Image;assert!(cost(&p,Some(account))>0);
    p.mode=Mode::Text;p.model="nai-diffusion-5-full".into();
    assert!(cost(&p,Some(account))>0);
    assert_eq!(cost(&p,Some(Account{v5:true,..account})),0);
    let r=Reference::new("sample".into(),square());
    p.rat=Some(rat::Settings::default());
    let plan=make(&p);
    assert!(estimate([(&plan,&[][..])],None,&cache).is_none());
    assert!(rat_validate(&p,std::slice::from_ref(&r)).is_err());
    let ctx=Context::standalone();
    let job=rat_job(&plan,&Input::default(),&[],"mock",CAP,&ctx).unwrap();
    assert!(job.image.is_none()&&job.mask.is_none()&&job.refs.is_empty());
    assert_eq!(job.mode,"text");
    let mut plan=plan;
    let out=rat::Output{settings:job.settings,pictures:vec![r.data.to_vec()]};
    assert_eq!(rat_pictures(&mut plan,out,CAP,&ctx).unwrap().len(),1);
}
