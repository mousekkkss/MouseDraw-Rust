//! Artificial templates and test pixels only. The HTTP fixture binds an
//! ephemeral loopback port and no request leaves the test process.
use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
use image::{ImageBuffer,ImageFormat,Rgba};
use serde_json::{Value,json};
use std::io::Cursor;

mod loopback;

#[test]
fn legacy_candidates_fill_defaults_by_workflow_and_bound_arrays(){
    let q:Settings=serde_json::from_value(json!({"flow":"qwen21-lonecats-fast"})).unwrap();
    assert_eq!(q.cfg,1.);
    assert_eq!(q.scheduler,"normal");
    assert_eq!(q.steps,25);
    let values=vec![json!({"id":"row.pt"});9];
    assert!(serde_json::from_value::<Settings>(json!({"loras":values})).is_err());
    let invalid:Settings=serde_json::from_value(json!({"flow":"unrecognized"})).unwrap();
    assert!(invalid.check().is_err());
    let t=Template{id:q.flow.clone(),clip:"base.clip.pt".into(),model:"normal.pt".into(),vae:"v.pt".into()};
    let catalog=Catalog{flows:vec![t],items:["v.pt","unknown.pt"].map(|id|Entry{
        id:id.into(),kind:"vae".into(),group:"other".into(),..Default::default()
    }).to_vec(),..Default::default()};
    assert!(catalog.check(&q).is_ok());
    let other=Settings{vae:"unknown.pt".into(),..q};
    assert!(catalog.check(&other).is_err());
}

pub(crate) fn png()->Vec<u8>{
    let mut data=Cursor::new(Vec::new());
    let image=ImageBuffer::from_pixel(3,2,Rgba([17u8,44,222,199]));
    image.write_to(&mut data,ImageFormat::Png).unwrap();
    data.into_inner()
}
fn node(class:&str)->Value{json!({"class_type":class,"inputs":{}})}
fn xl()->Value{
    let mut v=json!({"input":{"workflow":{}}});
    let g=&mut v["input"]["workflow"];
    for (n,class) in [
        (9,"SaveImage"),(7,"CLIPTextEncode"),(6,"CLIPTextEncode"),(5,"EmptyLatentImage"),
        (4,"CheckpointLoaderSimple"),(3,"KSampler"),(10,"CLIPSetLastLayer"),(13,"LoadImage"),
        (14,"VAEEncode"),(8,"VAEDecode"),
    ]{g[n.to_string()]=node(class)}
    g["9"]["inputs"]["filename_prefix"]="synthetic".into();
    g["4"]["inputs"]["ckpt_name"]="cloud.ckpt".into();
    v
}
pub(crate) fn request(id:&str)->Job{
    Job{token:String::new(),settings:Settings::for_flow(id),prompt:"雾景".into(),negative:"".into(),
        mode:"text".into(),width:640,height:416,seed:99,strength:0.57,image:None,mask:None,refs:vec![]}
}
fn read(g:&graph::Graph)->Catalog{
    Catalog{flows:vec![g.template.clone()],..Default::default()}
}
#[test]
fn portable_options_never_include_approvals_endpoints_or_service_data(){
    let s:Settings=serde_json::from_value(json!({"confirmed":true,"url":"file:///tmp","cookie":"example","token":"volatile","refWeight":0.5})).unwrap();
    assert_eq!(s.ref_weight,0.5);
    let v=serde_json::to_value(s).unwrap();
    for key in ["confirmed","url","cookie","token"]{assert!(v.get(key).is_none())}
    let mut s=Settings::default();
    for bad in ["../local","other\\file","C:/file","bad#q","percent%20space","x/./y","x//y","//x"]{
        s.model=bad.into();
        assert!(s.check().is_err())
    }
    s.model.clear();
    s.loras=vec![Lora{id:"a.ckpt".into(),..Default::default()},Lora{id:"A.ckpt".into(),..Default::default()}];
    assert!(s.check().is_err());
    s.loras.clear();
    s.cfg=f32::NAN;
    assert!(s.check().is_err());
    assert!(Client::new(23).is_err());
}

#[test]
fn dimensions_cost_and_reference_slots_are_per_flow(){
    assert_eq!(FLOWS.len(),8);
    for f in FLOWS{
        let mut s=Settings::for_flow(f.id);
        s.preflight(640,416,"image","").unwrap();
        assert!(s.preflight(512,0,"text","").is_err());
        assert!(s.preflight(640,416,"video","").is_err());
        if f.group=="qwen"{
            assert!(s.preflight(264,512,"image","").is_err());
            s.use_refs=true;
            assert_eq!(s.reference_limit("text"),4);
            assert_eq!(s.reference_limit("image"),3);
        }
        if f.sheet{
            assert!(s.preflight(2080,416,"image","").is_err());
            assert_eq!(s.estimate().samples,4);
            assert_eq!(s.estimate().steps,f.steps*4);
        }
    }
}

#[test]
fn rediscovery_preserves_tags_but_never_restores_locked_rows_or_urls(){
    let base=json!([
        {"path":"loras/SDXL/ink.safetensors","trainedWords":["linen","linen"],"previewUrl":"https://example.invalid/remote.png"},
        {"path":"loras/SDXL/locked.safetensors"},{"path":"loras/SDXL/lost.safetensors"}
    ]);
    let data=json!({"catalog":{
        "deletedModelKeys":["loras/SDXL/ink.safetensors","loras/SDXL/lost.safetensors"],
        "entries":[
            {"path":"loras/SDXL/ink.safetensors","baseModel":"Pony","previewUrl":"https://example.invalid/unsafe.png","modelName":"https://example.invalid/x"},
            {"path":"loras/SDXL/locked.safetensors","locked":true},
            {"path":"loras/SDXL/locked.safetensors"},
            {"path":"loras/../unsafe.pt"},
            {"path":"loras/Wan2.2/movie.pt"},
            {"kind":"unet","fullPath":"/virtual/models/diffusion_models/Anima/synthetic_test.pt"},
            {"kind":"checkpoint","path":"test-artist.safetensors","baseModel":"Anima"},
            {"kind":"lora","path":"illustration.ckpt","baseModel":"Illustrious"},
            {"kind":"checkpoint","path":"cloud.ckpt"}
        ]
    }});
    let scan=catalog::collect(&data,&json!([]),&base,&||false).unwrap();
    assert_eq!(scan.items.len(),5);
    assert!(scan.paths.is_empty());
    assert_eq!(scan.items[0].words,["linen"]);
    assert_eq!(scan.items[0].family,"Pony");
    assert!(compatible("anima-basic-v5",&scan.items[1]));
    assert!(!compatible("anima-basic-v5",&scan.items[2]));
    assert!(compatible("illustrious-ipadapter",&scan.items[3]));
    assert!(!compatible("noobai-ipadapter",&scan.items[3]));
    assert!(!serde_json::to_string(&scan.items).unwrap().contains("://"));
}

#[test]
fn graph_cannot_introduce_arbitrary_files_or_nodes(){
    let f=&FLOWS[0];
    for invalid in [node("Script"),node("VideoEncode"),json!({"class_type":"SaveImage","inputs":{"filename_prefix":"../escape"}}),
        json!({"class_type":"LoadImage","inputs":{"image":"https://example.invalid/a"}}),
        json!({"class_type":"SaveImage","inputs":{"filename_prefix":"ok","cookie":"blocked"}}),node("KSampler")]{
        let mut input=xl();
        input["input"]["workflow"]["98"]=invalid;
        assert!(graph::Graph::import(f,input).is_err());
    }
    let mut input=xl();
    input["input"]["workflow"]["41"]=json!({"class_type":"LoadImage","inputs":{"image":"unrequested.png"}});
    let g=graph::Graph::import(f,input).unwrap();
    assert!(g.prepare(&read(&g),&request(f.id)).is_err());
}
#[test]
fn inpainting_is_scoped_and_does_not_mutate_the_template(){
    let f=&FLOWS[0];
    let g=graph::Graph::import(f,xl()).unwrap();
    let mut c=read(&g);
    c.items.push(Entry{kind:"lora".into(),id:"style.pt".into(),group:"xl".into(),..Default::default()});
    let mut j=request(f.id);
    j.mode="inpaint".into();
    j.image=Some(png());
    assert!(g.prepare(&c,&j).is_err());
    j.mask=Some(png());
    j.settings.loras.push(Lora{id:"style.pt".into(),..Default::default()});
    let (_,p)=g.prepare(&c,&j).unwrap();
    assert_eq!(p["images"].as_array().unwrap().len(),2);
    assert_eq!(p["workflow"]["md_masked"]["class_type"],"SetLatentNoiseMask");
    assert_eq!(p["workflow"]["md_style_0"]["inputs"]["lora_name"],"style.pt");
    assert_eq!(p["workflow"]["3"]["inputs"]["latent_image"],json!(["md_masked",0]));
    let (_,text)=g.prepare(&c,&request(f.id)).unwrap();
    assert!(text["workflow"]["13"].is_null());
    assert!(text["images"].is_null());
}

#[test]
fn four_views_share_one_reference_and_use_independent_seeds(){
    let f=FLOWS.iter().find(|f|f.sheet).unwrap();
    let mut v=json!({"input":{"workflow":{}}});
    let g=&mut v["input"]["workflow"];
    for (id,class,key,s) in [(1,"UNETLoader","unet_name","test.pt"),(2,"CLIPLoader","clip_name","c.pt"),
        (3,"VAELoader","vae_name","v.pt"),(14,"SaveImage","filename_prefix","test")]{
        let mut next=node(class);
        next["inputs"][key]=s.into();
        g[id.to_string()]=next;
    }
    g["4"]=node("QwenImage21Cache");
    g["60"]=node("Qwen21CharacterSheet");
    for id in [10,20,30,40]{
        g[id.to_string()]=node("TextEncodeQwenImage21");
        g[(id+1).to_string()]=node("Qwen21EmptyLatent");
        g[(id+2).to_string()]=node("KSampler");
    }
    let graph=graph::Graph::import(f,v).unwrap();
    let mut j=request(f.id);
    j.settings.use_refs=true;
    j.refs.push(png());
    let (_,p)=graph.prepare(&read(&graph),&j).unwrap();
    let built=&p["workflow"];
    assert_eq!(built["11"]["inputs"]["height"],640);
    assert_eq!(built["21"]["inputs"]["height"],416);
    assert_eq!(built["42"]["inputs"]["seed"],102);
    assert_eq!(built["10"]["inputs"]["images.image_1"],json!(["100",0]));
}
#[test]
fn metadata_and_media_are_bounded(){
    assert!(http::parse(b"[[1,2,3,4]]",2).is_err());
    assert!(http::parse(br#"{"payload":",,,[[[{{{"}"#,4).is_ok());
    for invalid in ["https://example.invalid/x.png","/api/local-model-preview/../file.png",
        "/api/local-model-preview/bad.png?key=foo","/api/local-model-preview/c.svg"]{
        assert!(!http::local_preview(invalid))
    }
    for invalid in ["//example.invalid/","/api/local-runpod-output?redirect=https%3A%2F%2Fexample.invalid",
        "/api/local-runpod-output?token=example","/api/local-runpod-output?id=abc#x"]{
        assert!(!http::local_output(invalid))
    }
    let mut bytes=png();
    let reply=json!({"output":{"images":[{"name":"invalid.mov"},{"name":"pixel.png","data":STANDARD.encode(&bytes)},
        {"name":"pixel.png"},{"mimeType":"video/mp4","data":"anything"}]}});
    assert_eq!(media::entries(&reply).len(),1);
    assert_eq!(media::inspect(&bytes).unwrap().1,6);
    bytes[12..16].copy_from_slice(b"acTL");
    assert!(media::inspect(&bytes).is_err());
    assert!(media::inspect(b"RIFF").is_err());
}
