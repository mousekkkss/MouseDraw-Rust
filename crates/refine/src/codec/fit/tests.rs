use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
use image::{DynamicImage,ImageFormat,Rgba,RgbaImage};
use std::io::Cursor;

const CAP:usize=24<<20;
fn png(n:u8)->Bytes{
    let image=DynamicImage::ImageRgba8(RgbaImage::from_pixel(10,6,Rgba([12,30,n,198])));
    let mut cursor=Cursor::new(vec![]);
    image.write_to(&mut cursor,ImageFormat::Png).unwrap();
    cursor.into_inner().into()
}

#[test]
fn decoded_image_budget_and_expected_dimensions_are_checked() {
    let ctx = Context::standalone();
    let bytes = png(27);
    let info = ImageInfo { size: [10, 6], mime: "image/png" };
    let room = 2 * 10 * 6 * 4 + (256 << 10);
    media::check(&bytes, info, room, &ctx).unwrap();
    assert_eq!(media::check(&bytes, info, room - 1, &ctx).unwrap_err(), BUDGET);
    let swapped = ImageInfo { size: [6, 10], ..info };
    assert_eq!(media::check(&bytes, swapped, room, &ctx).unwrap_err(), DIMENSIONS);
}
fn url(n:u8)->String{format!("data:image/png;base64,{}",STANDARD.encode(png(n)))}
fn parse(raw:&Value)->Result<(Board,Vec<String>)>{
    let data=serde_json::to_vec(raw).unwrap();
    read(&data,None,CAP,&Context::standalone())
}
fn fixture()->Value{
    json!({"version":4,"source":{"width":10,"height":6,"scale":2,"src":url(1),"targetWidth":20,"targetHeight":12},
    "settings":{"defaultStrength":0.4,"gridOverlap":2,"future":34},
    "boxes":[{"id":"scene","label":"A","x":0.25,"y":0.25,"width":0.5,"height":0.5,
        "mouseDraw":{"resultOpacity":0.62,"stroke":3,"ratioLock":true},
        "seedMode":"increment","seedValue":"403","overlap":1,
        "maskDataUrl":url(2),"displayMask":{"enabled":false,"dataUrl":url(3)},
        "protection":{"mask":url(4),"image":url(5),"enabled":true},
        "resultCandidates":[{"id":"one","dataUrl":url(6),"params":{"seed":73}},{"id":"two","dataUrl":url(7)}],
        "resultDataUrl":url(6),"selectedResultId":"one","previewMode":"original"}]})
}
#[test]
fn version_four_preserves_original_selection_masks_size_and_local_settings(){
    let mut raw=fixture();
    raw["matte"]=json!({"dataUrl":url(8),"width":10,"height":6});
    raw["settings"]["autoGenerate"]=json!(true);
    raw["boxes"][0]["future"]=json!({"safe":12,"token":"private"});
    let (b,notes)=parse(&raw).unwrap();
    assert!(notes.iter().any(|s|s==PRIVATE));
    assert_eq!(b.source_size,Some([10,6]));
    assert_eq!(b.size,[20,12]);
    assert_eq!(b.matte,Some(png(8)));
    let f=&b.boxes[0];
    assert_eq!(f.area,[5,3,10,6]);
    assert_eq!(f.candidates.len(),2);
    assert_eq!(f.candidates[0].area,[4,2,12,8]);
    assert_eq!(f.candidates[0].params["seed"],73);
    assert_eq!(f.extra["resultOpacity"],0.62);
    assert_eq!(f.mask.as_ref().unwrap().extra["stretch"],true);
    assert!(!f.display_mask.as_ref().unwrap().enabled);
    assert_eq!(f.lock_image.as_ref().unwrap().data,png(5));
    assert!(f.current().is_none());
    assert_eq!(f.remembered().unwrap().id,"one");
    assert_eq!(f.seed_mode,"fixed");
    assert_eq!(f.extra["incrementSeed"],true);
    let encoded=write(&b,None,CAP,&Context::standalone()).unwrap();
    let wire:Value=serde_json::from_slice(&encoded).unwrap();
    assert_eq!(wire["version"],4);
    assert_eq!(wire["source"]["src"],url(1));
    assert_eq!(wire["boxes"][0]["resultDataUrl"],url(6));
    assert_eq!(wire["boxes"][0]["seedMode"],"increment");
    assert_eq!(wire["boxes"][0]["strength"],"");
    assert_eq!(wire["boxes"][0]["future"],json!({"safe":12}));
    assert!(wire["settings"].get("autoGenerate").is_none());
    let restored=parse(&wire).unwrap().0;
    assert_eq!(restored.source,b.source);
    assert_eq!(restored.matte,b.matte);
    assert_eq!(restored.settings,b.settings);
    assert_eq!(restored.boxes[0].remembered().unwrap().data,png(6));
    assert!(restored.boxes[0].current().is_none());
    assert_eq!(restored.boxes[0].lock_area,f.lock_area);
    assert_eq!(restored.boxes[0].mask,f.mask);
}

#[test]
fn older_versions_normalize_order_aliases_global_settings_and_bom(){
    let mut raw=json!({"version":2,"width":10,"height":6,"settings":{"defaultStrength":0.4},
        "boxes":[{"id":"a","x":0,"y":0,"width":1,"height":1,"strength":0.4,"candidates":[url(1)]},
        {"id":"seam","seamFix":true,"strength":0.4,"x":0,"y":0,"width":1,"height":1},
        {"id":"b","visibleBounds":{"x":1,"y":1,"width":5,"height":4},"selectedResultId":"alias",
          "resultCandidates":[{"id":"first","dataUrl":url(1)},{"id":"alias","dataUrl":url(1)},url(2)]}]});
    let mut data=vec![239,187,191];
    data.extend(serde_json::to_vec(&raw).unwrap());
    let (b,notes)=read(&data,None,CAP,&Context::standalone()).unwrap();
    assert_eq!(b.boxes.iter().map(|f|f.id.as_str()).collect::<Vec<_>>(),["b","a","seam"]);
    assert_eq!(b.boxes[0].area,[1,1,5,4]);
    assert_eq!(b.boxes[0].current().unwrap().id,"first");
    assert_eq!(b.boxes[0].candidates.len(),2);
    assert_eq!(b.boxes[1].extra["strengthOwn"],false);
    assert_eq!(b.boxes[2].extra["strengthOwn"],true);
    assert!(notes.iter().any(|s|s==DUPLICATE));
    let encoded=write(&b,Some(&png(3)),CAP,&Context::standalone()).unwrap();
    assert_eq!(read(&encoded,None,CAP,&Context::standalone()).unwrap().0.source,Some(png(3)));
    raw["version"]=json!(1);raw["boxes"][0]["resultDataUrl"]=json!(url(3));
    assert_eq!(parse(&raw).unwrap().0.boxes[1].current().unwrap().data,png(3));
}

#[test]
fn json_rejects_external_sources_bad_headers_mismatched_sizes_and_non_decodable_pixels(){
    let mut wire=fixture();
    for src in [json!({"url":"https://example.invalid/"}),json!({"src":"file:///invalid"}),
        json!({"src":url(3).replace("image/png","image/jpeg")}),json!({"src":url(4),"width":6,"height":8}),
        json!({"src":url(5),"scale":2,"targetWidth":20,"targetHeight":22})]{
        wire["source"]=src;assert!(parse(&wire).is_err());
    }
    wire=fixture();
    wire["boxes"][0]["x"]=json!(0.75);
    assert!(parse(&wire).is_err());
    let mut damaged=png(5).to_vec();
    let tag=damaged.windows(4).position(|p|p==b"IDAT").unwrap();
    let len=u32::from_be_bytes(damaged[tag-4..tag].try_into().unwrap())as usize;
    damaged[tag+4]=0;
    let end=tag+4+len;
    let sum=crc32fast::hash(&damaged[tag..end]);
    damaged[end..end+4].copy_from_slice(&sum.to_be_bytes());
    assert!(image_info(&damaged).is_ok());
    assert!(image(&damaged,CAP,&Context::standalone()).is_err());
    wire=fixture();
    wire["boxes"][0]["resultDataUrl"]=json!(format!("data:image/png;base64,{}",STANDARD.encode(damaged)));
    assert!(parse(&wire).is_err());
}

#[test]
fn empty_base_uses_explicit_canvas_and_large_or_recursive_inputs_are_bounded(){
    let ctx=Context::standalone();
    let raw=br#"{"version":3,"source":{"scale":2},"boxes":[]}"#;
    assert!(read(raw,None,CAP,&ctx).is_err());
    let (b,_)=read(raw,Some([10,6]),CAP,&ctx).unwrap();
    assert_eq!(b.source_size,Some([5,3]));
    assert!(write(&b,Some(&png(3)),16,&ctx).is_err());
    assert!(read(raw,Some([10,6]),3,&ctx).is_err());
    let mut item=json!(true);
    for _ in 0..40{item=json!([item]);}
    assert!(parse(&json!({"version":4,"source":{"src":url(1)},"boxes":[],"future":item})).is_err());
    assert_eq!(submit_size([400,400]),[1024,1024]);
    assert_eq!(submit_size([1024,512]),[1408,704]);
    let [x,y]=submit_size([830,502]);
    assert!(x*y<=1_048_576&&x%64==0&&y%64==0);
}
