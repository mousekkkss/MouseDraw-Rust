use super::*;
use std::io::Cursor;
const CAP:usize=32<<20;
fn square(x:f64,width:f64,height:f64)->[Point;4]{CORNERS.map(|p|Point::new(x+width*p.x,height*p.y))}
fn setup()->(Document,Scene,Context){
    let doc=Document::new(36,24,Depth::Sixteen).unwrap();
    let mut scene=Scene::default();scene.book.add(doc.dimensions(),Some(square(0.,36.,24.))).unwrap();
    (doc,scene,Context::standalone())
}
fn stamp(d:&Document,s:&mut Scene,c:Color,ctx:&Context){
    let mut t=Tiles::default();t.row_mut(0,0,1)[0]=c;
    let texture=Texture::capture(d,Input::Pixels("合成".into(),t,[1,1]),true,ctx).unwrap();
    let plane=s.book.current().unwrap();
    let item=Paste::new(plane,texture,Fit::Stretch);
    s.push(plane.id.clone(),Item::Paste(Box::new(item))).unwrap();
}
#[test]
fn perspective_mapping_round_trips_and_rejects_non_convex_shapes(){
    let q=[Point::new(2.,7.),Point::new(89.,28.),Point::new(121.,203.),Point::new(-12.,187.)];
    let t=Transform::new(q).unwrap();
    for y in 0..=6{for x in 0..=9{
        let uv=Point::new(x as f64/9.,y as f64/6.);
        let image=t.map(uv).unwrap();assert!((t.hit(image).unwrap()-uv).len()<1e-8);
    }}
    assert!(t.vanishing(0).is_some());
    assert!(Transform::new([q[0],q[2],q[1],q[3]]).is_err());
    assert!(Transform::new([q[0],q[0],q[2],q[3]]).is_err());
    assert!(Transform::new([Point::new(f64::NAN,3.),q[1],q[2],q[3]]).is_err());
}
#[test]
fn changing_parent_keeps_folded_planes_and_measurements_attached(){
    let (d,mut s,_)=setup();
    s.book.extend(d.dimensions(),1,Some(-26.)).unwrap();
    let mut base=s.book.items[0].clone();
    base.points[2].x-=4.;
    s.book.update(base.clone(),d.dimensions()).unwrap();
    let child=s.book.current().unwrap();
    assert_eq!(&child.points[0..2],&[base.points[2],base.points[1]]);
    let a=base.transform().unwrap();let b=child.transform().unwrap();
    for i in 0..=10{
        let t=i as f64/10.;
        let p=a.map(Point::new(1.,t)).unwrap();
        let q=b.map(Point::new(1.-t,0.)).unwrap();
        assert!((p-q).len()<1e-7);
    }
    let before=s.book.clone();
    base.points[1]=base.points[0];
    assert!(s.book.update(base,d.dimensions()).is_err());
    assert_eq!(s.book,before);
}
#[test]
fn legacy_calibration_survives_scale_and_metadata_is_not_clobbered(){
    let (mut d,mut s,_)=setup();
    let p=s.book.current_mut().unwrap();
    p.unit="mm".into();p.add_gauge(CORNERS[0],CORNERS[1]).unwrap();
    p.calibrate(0,23.).unwrap();
    let raw=serde_json::json!({"extra":{"planes":s.book,"neighbor":{"k":7}}});
    d.metadata.insert(OLD.into(),raw.to_string().into());
    Book::project(&mut d,2.,|[x,y]|[x*2.+1.,y*2.-3.]).unwrap();
    let loaded=Book::load(&d).unwrap();
    let p=loaded.current().unwrap();
    assert_eq!(p.points[0],Point::new(1.,-3.));
    assert!((p.measure(&p.gauges[0])[0]-23.).abs()<1e-8);
    assert_eq!(old_root(&d).unwrap().unwrap()["extra"]["neighbor"]["k"],7);
    let prior=d.metadata.clone();
    assert!(Book::project(&mut d,1.,|_|[0.,0.]).is_err());
    assert_eq!(d.metadata,prior);
}
#[test]
fn shared_edges_are_fully_covered_before_color_resolution(){
    let (d,mut s,ctx)=setup();
    s.book.current_mut().unwrap().points=square(0.,17.5,24.);
    let pigment=[193,3769,24519,65535];
    stamp(&d,&mut s,pigment,&ctx);
    s.book.add(d.dimensions(),Some(square(17.5,18.5,24.))).unwrap();
    stamp(&d,&mut s,pigment,&ctx);
    let out=apply(&d,&s,Settings::default(),CAP,&ctx).unwrap();
    for x in 0..36{assert_eq!(out.active_layer().pixels.pixel(x,12),pigment,"column {x}")}
    assert_eq!(d.layers.len(),1);
    assert_eq!(out.layers.len(),2);
    assert!(apply(&d,&s,Settings::default(),1024,&ctx).is_err());
}
#[test]
fn visible_hidden_art_and_selection_mask_are_separate_from_source(){
    let (mut d,mut s,ctx)=setup();
    let mut selection=mousedraw_canvas::Selection::new(d.dimensions(),0);
    selection.row_mut(4,5)[0]=17291;
    d.selection=Some(selection);
    stamp(&d,&mut s,[31,6543,40211,65535],&ctx);
    s.book.add(d.dimensions(),None).unwrap();
    stamp(&d,&mut s,[232,1211,5300,65535],&ctx);
    s.book.current_mut().unwrap().visible=false;
    let opts=Settings{grid:true,clip:true,..Default::default()};
    let out=apply(&d,&s,opts,CAP,&ctx).unwrap();
    assert_eq!(out.layers.len(),4);
    assert_eq!(out.active_layer().mask_weight(4,5),17291);
    assert_eq!(out.active_layer().mask_weight(3,5),0);
    assert_eq!(out.active_layer().pixels.pixel(3,5),[31,6543,40211,65535]);
    assert!(!out.layers[2].visible);
    assert!(out.layers[3].visible);
    assert!(d.active_layer().pixels.is_empty());
}
#[test]
fn projected_pen_replays_release_and_eraser_only_clears_local_art(){
    let (mut d,mut s,ctx)=setup();
    let pigment=[319,907,1175,65535];
    d.active_mut().pixels.row_mut(18,12,36)[0]=pigment;
    let samples=vec![InkPoint::new(0.2,0.5,1.,300),InkPoint::new(0.7,0.5,1.,500)];
    let mut t=Trace{ink:Ink::Color,samples:Arc::new(samples),up:InkPoint::new(0.9,0.5,0.,700),color:[4081,9917,9823,65535],seed:7,healing:Healing::Off,
        brush:Brush{size:8.,pressure_size:false,hardness:1.,..Default::default()},clip:None};
    s.push(s.book.active.clone(),Item::Paint(Box::new(t.clone()))).unwrap();
    let a=apply(&d,&s,Settings::default(),CAP,&ctx).unwrap();
    assert!(a.active_layer().pixels.pixel(18,12)[3]>63000);
    t.ink=Ink::Erase;t.clip=Some(Area::new(Point::new(0.4,0.),Point::new(0.6,1.)).unwrap());
    s.push(s.book.active.clone(),Item::Paint(Box::new(t))).unwrap();
    let b=apply(&d,&s,Settings::default(),CAP,&ctx).unwrap();
    assert!(b.active_layer().pixels.pixel(18,12)[3]<1000);
    assert!(b.active_layer().pixels.pixel(10,12)[3]>63000);
    assert_eq!(b.layers[0].pixels.pixel(18,12),pigment);
}
#[test]
fn archive_paths_are_fixed_measurement_csv_is_escaped_and_png_preserves_words(){
    let (d,mut s,ctx)=setup();
    let p=s.book.current_mut().unwrap();p.name="../不可用文件名".into();
    p.add_gauge(CORNERS[0],CORNERS[1]).unwrap();
    Arc::make_mut(&mut p.gauges)[0].name=" =2+2".into();
    stamp(&d,&mut s,[19,41213,8299,65535],&ctx);
    let mut buf=Cursor::new(Vec::new());
    export(&mut buf,&d,&s,Settings::default(),Format::Csv,1024,CAP,&ctx).unwrap();
    let csv=String::from_utf8(buf.into_inner()).unwrap();assert!(csv.contains("\"' =2+2\""));
    let mut buf=Cursor::new(Vec::new());
    export(&mut buf,&d,&s,Settings::default(),Format::Zip,1024,CAP,&ctx).unwrap();
    let mut archive=zip::ZipArchive::new(buf).unwrap();
    assert_eq!(archive.len(),4);
    let mut image=archive.by_name("P001.PNG").unwrap();
    let mut bytes=vec![];std::io::Read::read_to_end(&mut image,&mut bytes).unwrap();
    let mut decoder=png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
    let mut data=vec![0;decoder.output_buffer_size().unwrap()];
    let info=decoder.next_frame(&mut data).unwrap();
    assert_eq!(info.bit_depth,png::BitDepth::Sixteen);
    assert_eq!(&data[..8],&[0,19,160,253,32,107,255,255]);
}
#[test]
fn trim_respects_sparse_vector_and_raster_masks_on_opposite_pages(){
    let mut d=Document::new(8192,8192,Depth::Sixteen).unwrap();
    let ctx=Context::standalone();
    let c=[1507,31051,53177,65535];
    for (x,y)in [(3,5),(256,7019),(7091,33)]{d.active_mut().pixels.row_mut(x,y,8192)[0]=c;}
    let mut vector=mousedraw_canvas::Selection::new(d.dimensions(),0);
    vector.row_mut(256,7019)[0]=45321;vector.row_mut(7091,33)[0]=65535;
    let id=d.active;
    mousedraw_canvas::vector_mask::set(&mut d,id,Some(&vector)).unwrap();
    let mut mask=mousedraw_canvas::Selection::new(d.dimensions(),0);
    mask.row_mut(3,5)[0]=65535;mask.row_mut(256,7019)[0]=29073;
    mask.install_mask(d.active_mut());
    for input in [Input::Layer(id),Input::Merged]{
        let texture=Texture::capture(&d,input,true,&ctx).unwrap();
        assert_eq!(texture.size,Point::new(1.,1.));
        let color=texture.reader(true).unwrap().read(Point::new(0.5,0.5),false);
        assert_eq!(color,[c[0],c[1],c[2],mul(29073,45321)]);
    }
}
#[test]
fn cached_preview_keeps_paper_out_of_the_blend_stack(){
    let (mut d,mut s,ctx)=setup();
    d.paper=Some([12125,4337,17693,65535]);
    let (_,base,cache)=preview_cached(&d,&s,Settings::default(),192,CAP,None,&ctx).unwrap();
    assert_eq!(base[0],d.paper.unwrap());
    let ink=[41351,51025,20202,65535];stamp(&d,&mut s,ink,&ctx);
    let settings=Settings{blend:Blend::Multiply,..Default::default()};
    let (_,image,_)=preview_cached(&d,&s,settings,192,CAP,Some(cache),&ctx).unwrap();
    let (_,uncached)=preview(&d,&s,settings,192,CAP,&ctx).unwrap();
    assert_eq!(image,uncached);assert_eq!(image[0],ink);
}
#[test]
fn sparse_active_atlas_pages_keep_interpolation_across_destination_tiles(){
    let d=Document::new(1024,768,Depth::Sixteen).unwrap();
    let ctx=Context::standalone();
    let mut scene=Scene::default();
    scene.book.add(d.dimensions(),Some(square(0.,1024.,768.))).unwrap();
    let sample=InkPoint::new(0.5,0.5,1.,901);
    let trace=Trace{ink:Ink::Color,color:[739,9331,21173,65535],seed:4,healing:Healing::Off,
        samples:Arc::new(vec![sample]),up:InkPoint{time_us:914,..sample},clip:None,
        brush:Brush{size:18.,pressure_size:false,hardness:1.,..Default::default()}};
    scene.push(scene.book.active.clone(),Item::Paint(Box::new(trace))).unwrap();
    let out=apply(&d,&scene,Settings::default(),CAP,&ctx).unwrap();
    let t=&out.active_layer().pixels;
    assert_eq!(t.len(),4);
    for x in 511..=512{for y in 383..=384{assert_eq!(t.pixel(x,y)[3],65535);}}
}
