use super::*;
use std::io::{Cursor,Read};
mod row_buffers;
#[cfg(target_os = "linux")]
mod codec;
#[cfg(target_os = "linux")]
mod postframe;
#[cfg(target_os = "linux")]
mod reserve;
const CAP:usize=48<<20;
fn example()->Document{
    let mut d=Document::new(135,37,Depth::Sixteen).unwrap();
    d.paper=None;
    d.dpi=144.;
    d.active_mut().name="云层".into();
    d.active_mut().pixels.row_mut(0,0,135)[0]=[6,7,8,0];
    d.active_mut().pixels.row_mut(134,36,135)[0]=[17,333,61512,17361];
    d
}
fn output(d:&Document,s:&Settings)->Vec<u8>{
    let mut file=Cursor::new(vec![]);
    write(&mut file,d,s,CAP,&Context::standalone()).unwrap();
    file.into_inner()
}
#[test]
fn png_tiff_and_layered_formats_keep_low_bits_and_unassociated_alpha(){
    let d=example();
    for f in [Format::Png,Format::Tiff,Format::Ora,Format::Psd,Format::Psb]{
        let bytes=output(&d,&Settings{format:f,..Default::default()});
        let row=interchange::from_bytes(&bytes,CAP,&Context::standalone()).unwrap().doc;
        assert_eq!(d.dimensions(),row.dimensions());
        assert_eq!(row.depth,Depth::Sixteen);
        assert!((d.dpi-row.dpi).abs()<0.1,"{f:?} dpi {}",row.dpi);
        for [x,y] in [[0,0],[134,36]]{
            assert_eq!(row.layers[0].pixels.pixel(x,y),d.layers[0].pixels.pixel(x,y),"{f:?}");
        }
    }
}
#[test]
fn trimmed_layer_and_slice_include_outline_from_a_different_source_tile(){
    let ctx=Context::standalone();
    let mut d=Document::new(260,67,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(127,34,260)[0]=[23,58,99,65535];
    d.active_mut().metadata.insert("mds1.row".into(),r##"{"style":{"items":[{"kind":"stroke","size":6,"color":"#f14872"}]}}"##.into());
    assert!(mousedraw_canvas::style::present(&d));
    let expected=mousedraw_canvas::sample(&d,128,34,false);
    assert_ne!(expected[3],0);
    let [x,y,w,h]=render::trim(&d,&ctx).unwrap();
    assert!(x<=127&&x+w>128&&y<34&&y+h>34);
    let settings=Settings::layer(1,true);
    let decoded=interchange::from_bytes(&output(&d,&settings),CAP,&ctx).unwrap().doc;
    assert_eq!(decoded.dimensions(),[w,h]);
    assert_eq!(decoded.layers[0].pixels.pixel(128-x,34-y),expected);
    let slice=Settings{area:Some([128,25,48,21]),..settings};
    let bytes=output(&d,&slice);
    let cropped=interchange::from_bytes(&bytes,CAP,&ctx).unwrap().doc;
    assert!(cropped.width<=7&&cropped.height<21);
    assert!(cropped.layers[0].pixels.pixel(0,cropped.height/2)[3]>0);
}
#[test]
fn quick_layer_png_removes_only_transparent_borders_and_ignores_parent(){
    let mut d=example();
    d.paper=Some([65535;4]);
    let l=d.active_mut();
    l.visible=false;l.clip=true;l.blend=Blend::Multiply;l.opacity=32768;
    let mut mask=Tiles::default();
    mask.row_mut(134,36,135)[0][3]=32768;
    l.mask=Some(mask);
    let ctx=Context::standalone();
    let trimmed=Settings::layer(1,true);
    let bytes=output(&d,&trimmed);
    let result=interchange::from_bytes(&bytes,CAP,&ctx).unwrap().doc;
    assert_eq!(result.dimensions(),[1,1]);
    let p=result.layers[0].pixels.pixel(0,0);
    assert_eq!(p[..3],[17,333,61512]);
    assert!((4339..=4342).contains(&p[3]));
    let whole=output(&d,&Settings::layer(1,false));
    assert_eq!(interchange::from_bytes(&whole,CAP,&ctx).unwrap().doc.dimensions(),d.dimensions());
    d.active_mut().pixels=Tiles::default();
    assert_eq!(dimensions(&d,&trimmed,&ctx).unwrap(),d.dimensions());
    assert!(!d.active_layer().visible&&d.active_layer().clip);
}
#[test]
fn resize_prevents_blue_fringes_and_preserves_white_matte(){
    let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(0,0,2).copy_from_slice(&[[65535,0,0,65535],[0,0,65535,0]]);
    for sampler in Sampler::ALL{
        if sampler==Sampler::Nearest{continue;}
        let mut s=Settings{sampler,image:Some([1,1]),canvas:Some([3,3]),..Default::default()};
        let ctx=Context::standalone();
        let p=preview(&d,&s,16,CAP,&ctx).unwrap();
        assert_eq!(p.rgba[..4],[0;4]);
        assert_eq!(p.rgba[16..20],[255,0,0,128]);
        s.alpha=false;
        let p=preview(&d,&s,16,CAP,&ctx).unwrap();
        assert_eq!(p.rgba[..4],[255;4]);
        assert_eq!(p.rgba[16..20],[255,127,127,255]);
    }
}
#[test]
fn static_formats_can_be_reopened_with_an_image_decoder(){
    let d=example();
    for f in [Format::Png,Format::Jpeg,Format::Gif,Format::WebP]{
        let s=Settings{indexed:true,format:f,rights:"版权所有".into(),contact:"A/B".into(),..Default::default()};
        let data=output(&d,&s);
        let im=image::load_from_memory(&data).unwrap();
        assert_eq!([im.width(),im.height()],d.dimensions());
        let p=im.to_rgba8().get_pixel(0,0).0;
        if f==Format::Jpeg{assert!(p.iter().all(|&v|v>245));}else{assert_eq!(p[3],0);}
    }
}
#[test]
fn compressed_and_preview_budget_refusals_leave_room_for_retry_without_publication(){
    let dir=tempfile::tempdir().unwrap();
    let ctx=Context::standalone();
    let doc=Document::new(8192,8192,Depth::Sixteen).unwrap();
    let small=example();
    for (format,size,charge) in [
        (Format::Jpeg,[8192,8192],192<<20),
        (Format::WebP,[4096,3072],240<<20),
    ]{
        let settings=Settings{format,image:Some(size),..Default::default()};
        let path=dir.path().join(format!("retry.{}",format.extension()));
        let result=write_file(&path,&doc,&settings,charge-1,&ctx);
        assert_eq!(result.err().as_deref(),Some(LIMIT));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(),0);
        let settings=Settings{format,rights:"proof".into(),..Default::default()};
        let report=write_file(&path,&small,&settings,CAP,&ctx).unwrap();
        let bytes=std::fs::read(&path).unwrap();
        assert_eq!(report.bytes,bytes.len() as u64);
        assert_eq!(bytes,output(&small,&settings));
        assert!(write_file(&path,&doc,&settings,1,&ctx).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
        std::fs::remove_file(path).unwrap();
    }
    let s=Settings::default();
    assert_eq!(preview(&doc,&s,2048,(16<<20)-1,&ctx).err().as_deref(),Some(LIMIT));
    let ready=preview(&small,&s,135,CAP,&ctx).unwrap();
    assert_eq!(ready.rgba.len(),135*37*4);
    assert_eq!(ready.rgba[ready.rgba.len()-4..],rgba8([17,333,61512,17361]));
}
#[test]
fn mapped_preview_matches_straight_rgba_and_charges_wide_pixels() {
    let mut doc=example();
    let hidden=[0x9876,0xabcd,0x1234,0];
    doc.active_mut().pixels.row_mut(0,0,135)[0]=hidden;
    let ctx=Context::standalone();
    for (edge,settings) in [
        (135,Settings::default()),
        (67,Settings{sampler:Sampler::Detail,..Default::default()}),
        (48,Settings{area:Some([-3,-1,119,16]),alpha:false,..Default::default()}),
    ]{
        let raw=preview(&doc,&settings,edge,CAP,&ctx).unwrap();
        let (size,words)=Preview::mapped(&doc,&settings,edge,CAP,&ctx,u32::from_le_bytes).unwrap();
        assert_eq!(size,[raw.width,raw.height]);
        assert_eq!(raw.rgba.len(),words.len()*4);
        for (bytes,word) in raw.rgba.chunks_exact(4).zip(words){
            assert_eq!(bytes,word.to_le_bytes());
        }
        if edge==135{assert_eq!(&raw.rgba[..4],&rgba8(hidden));}
    }
    let big=Document::new(512,512,Depth::Sixteen).unwrap();
    let s=Settings::default();
    let cap=(2<<20)-1;
    assert!(preview(&big,&s,512,cap,&ctx).is_ok());
    let result=Preview::mapped(&big,&s,512,cap,&ctx,mousedraw_canvas::rgba16);
    assert_eq!(result.err().as_deref(),Some(LIMIT));
}

#[test]
fn dimensions_and_mixed_radix_variants_do_not_mutate_the_snapshot(){
    let mut d=example();
    for id in [2,3,4,5,6]{
        let mut l=mousedraw_canvas::Layer::empty(id,id.to_string());
        if id==2||id==5{l.group=true;}else{l.parent=Some(if id<5{2}else{5});}
        d.layers.push(l);
    }
    let a=Axis{parent:Some(2),selected:vec![3,4],optional:true,preserve_others:false};
    let b=Axis{parent:Some(5),selected:vec![6],optional:true,preserve_others:false};
    let plan=Plan::new(&d,Batch{mode:Mode::Variations,axes:vec![a.clone(),b.clone()],formats:vec![Format::Png,Format::Jpeg],
        sizes:vec![Size::Percent(100.),Size::Pixels([64,64])],..Default::default()}).unwrap();
    assert_eq!(plan.total(),24);
    let ctx=Context::standalone();
    let first=plan.item(&d,0,&ctx).unwrap();
    assert!(first.doc.layer(3).unwrap().visible&&!first.doc.layer(4).unwrap().visible);
    let last=plan.item(&d,23,&ctx).unwrap();
    for id in [3,4,6]{assert!(!last.doc.layer(id).unwrap().visible);}
    assert_eq!(last.size,[64,64]);
    assert_eq!(last.settings.image,Some([64,18]));
    assert!(d.layers.iter().all(|l|l.visible));
    d.layer_mut(5).unwrap().parent=Some(2);
    assert!(Plan::new(&d,Batch{mode:Mode::Variations,axes:vec![a,b],..Default::default()}).is_err());
}
#[test]
fn archive_manifest_and_noclobber_delivery(){
    let dir=tempfile::tempdir().unwrap();
    let p=dir.path().join("test.zip");
    let doc=example();
    let plan=Plan::new(&doc,Batch{formats:vec![Format::Png,Format::WebP],prefix:"../CON".into(),..Default::default()}).unwrap();
    let ctx=Context::standalone();
    let a=Destination::Archive(p.clone(),10);
    assert!(deliver(&a,&doc,&plan,CAP,&ctx,|_,_,_|{}).is_err());
    assert!(!p.exists());
    let a=Destination::Archive(p.clone(),1<<20);
    let report=deliver(&a,&doc,&plan,CAP,&ctx,|_,_,_|{}).unwrap();
    assert_eq!(report.count,2);
    assert!(deliver(&a,&doc,&plan,CAP,&ctx,|_,_,_|{}).is_err());
    let mut zip=zip::ZipArchive::new(std::fs::File::open(&p).unwrap()).unwrap();
    assert_eq!(zip.len(),3);
    assert!(zip.file_names().all(|s|!s.contains(['/', '\\'])));
    let mut manifest=String::new();
    zip.by_name("manifest.json").unwrap().read_to_string(&mut manifest).unwrap();
    let book:serde_json::Value=serde_json::from_str(&manifest).unwrap();
    assert_eq!(book["files"][0]["depth"],16);assert_eq!(book["files"][1]["depth"],8);
    assert_eq!(safe_name("COM8.png"),"_COM8.png");
}

#[test]
fn outside_artboard_padding_is_always_transparent_before_resize(){
    let mut d=example();
    d.paper=Some([65535;4]);
    let s=Settings{area:Some([-1,-1,4,3]),..Default::default()};
    let bytes=output(&d,&s);
    let result=interchange::from_bytes(&bytes,CAP,&Context::standalone()).unwrap().doc;
    assert_eq!(result.dimensions(),[4,3]);
    assert_eq!(result.layers[0].pixels.pixel(0,0),[0;4]);
    assert_eq!(result.layers[0].pixels.pixel(1,1),[65535;4]);
    assert_eq!(result.layers[0].pixels.pixel(0,2),[0;4]);
    let bad=Settings{area:Some([0,0,-1,0]),..Default::default()};
    assert!(write(Cursor::new(vec![]),&d,&bad,CAP,&Context::standalone()).is_err());
}

#[test]
fn slice_variants_keep_independent_areas_and_disambiguate_duplicate_names(){
    let ctx=Context::standalone();
    let doc=example();
    let regions=vec![("A".into(),[-1,0,3,4]),("a".into(),[134,36,1,1])];
    let plan=Plan::new(&doc,Batch{regions:regions.clone(),..Default::default()}).unwrap();
    assert_eq!(plan.total(),2);
    let first=plan.item(&doc,0,&ctx).unwrap();
    let second=plan.item(&doc,1,&ctx).unwrap();
    assert_eq!(first.size,[3,4]);assert_eq!(second.size,[1,1]);
    assert_eq!(first.settings.area,Some(regions[0].1));
    let out=output(&second.doc,&second.settings);
    let decoded=interchange::from_bytes(&out,CAP,&ctx).unwrap();
    assert_eq!(decoded.doc.layers[0].pixels.pixel(0,0),[17,333,61512,17361]);
    let folder=tempfile::tempdir().unwrap();
    let archive=folder.path().join("slices.zip");
    let dest=Destination::Archive(archive.clone(),1<<20);
    deliver(&dest,&doc,&plan,CAP,&ctx,|_,_,_|{}).unwrap();
    let zip=zip::ZipArchive::new(std::fs::File::open(archive).unwrap()).unwrap();
    let names=zip.file_names().map(str::to_lowercase).collect::<std::collections::BTreeSet<_>>();
    assert_eq!(names.len(),3);
    assert!(Plan::new(&doc,Batch{regions,formats:vec![Format::Psd],..Default::default()}).is_err());
}

#[test]
fn embedded_default_srgb_has_a_strictly_aligned_icc_directory(){
    use mousedraw_filters::icc::{Kind,Profile};
    let d=example();
    let s=Settings{embed:true,convert_srgb:true,..Default::default()};
    let raw=render::profile(&d,&s).unwrap();
    let read=|i:usize|u32::from_be_bytes(raw[i..i+4].try_into().unwrap()) as usize;
    assert_eq!(read(0),raw.len());
    assert!((1..=1024).contains(&read(128)));
    for n in 0..read(128){assert_eq!(read(136+12*n)%4,0);}
    let decoded=Profile::import(raw.into(),"sRGB").unwrap();
    assert!(!decoded.kind.print());
    assert!(!Profile::builtin(Kind::Srgb).bytes().unwrap().is_empty());
}

#[test]
fn streamed_manifest_is_case_unique_and_contains_non_image_slices(){
    let d=example();let ctx=Context::standalone();
    let dir=tempfile::tempdir().unwrap();
    let plan=Plan::new(&d,Batch::default()).unwrap();
    let extra=serde_json::json!({"url":"#test","alt":"雪","x":-31,"bleed":[1,2,3,4],"width":999});
    let prepare=|i:usize,budget:usize,c:&Context|{
        assert!(budget>0&&budget<=CAP);
        let mut item=plan.item(&d,0,c)?;
        item.name=if i==0{"A.png"}else{"a.png"}.into();
        item.size=[888,888];
        Ok(((i!=1).then_some(item),extra.clone()))
    };
    let path=dir.path().join("test.zip");
    let mut n=0;
    let out=deliver_with(&Destination::Archive(path.clone(),1<<20),4,CAP,&ctx,prepare,|i,total,_|{
        assert_eq!(total,4);n=i;
    }).unwrap();
    assert_eq!((n,out.count),(4,4));
    let mut zip=zip::ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(zip.len(),4);
    let value:serde_json::Value=serde_json::from_reader(zip.by_name("manifest.json").unwrap()).unwrap();
    let files=&value["files"];
    assert_eq!(files[0]["name"],"A.png");
    assert_eq!(files[0]["depth"],16);
    assert_eq!(files[0]["width"],135);
    assert_eq!(files[1]["format"],"none");
    assert_eq!(files[1]["url"],"#test");
    assert_eq!(files[1]["bleed"],extra["bleed"]);
    assert!(files[1].get("name").is_none());
    assert_eq!(files[2]["name"],"a_2.png");
    assert_eq!(files[3]["name"],"a_3.png");
    let target=dir.path().join("directory");
    deliver_with(&Destination::Directory(target.clone()),4,CAP,&ctx,prepare,|_,_,_|{}).unwrap();
    let saved=std::fs::read(target.join("manifest.json")).unwrap();
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&saved).unwrap(),value);
    let manifest=dir.path().join("manifest.json");
    deliver_with(&Destination::File(manifest.clone()),1,CAP,&ctx,|_,_,_|Ok((None,extra.clone())),|_,_,_|{}).unwrap();
    let result:serde_json::Value=serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(result["files"][0]["alt"],"雪");
    assert_eq!(result["files"][0]["format"],"none");
}
#[test]
fn streamed_export_refuses_unsafe_names_and_rolls_back_on_preparation_error(){
    let d=example();let ctx=Context::standalone();
    let dir=tempfile::tempdir().unwrap();
    let plan=Plan::new(&d,Batch::default()).unwrap();
    let path=dir.path().join("test.zip");
    for name in ["../out.png","A/B.png",r"A\B.png","NUL.png","test.exe","later"]{
        let r=deliver_with(&Destination::Archive(path.clone(),1<<20),2,CAP,&ctx,|i,_,c|{
            let mut item=plan.item(&d,0,c)?;
            if i==1{
                if name=="later"{return Err("工作取消".into());}
                item.name=name.into();
            }
            Ok((Some(item),serde_json::Value::Null))
        },|_,_,_|{});
        assert!(r.is_err(),"{name}");
        assert!(!path.exists());
    }
}
