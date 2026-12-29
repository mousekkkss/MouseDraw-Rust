use super::*;
use mousedraw_paths::{self as path,Curve,Paths,Point,Book,Clip};
fn fixture()->(Document,Book,Paths){
    let mut d=Document::new(137,45,Depth::Eight).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(0,0,137)[0]=[65535;4];
    let mut book=Book::default();
    for (i,name) in ["Path 2","前景","背景"].into_iter().enumerate(){
        let mut curve=Curve::polyline(format!("shape-{i}"),[
            Point::new(-1.,6.),Point::new(9.,4.),Point::new(18.,11.),Point::new(5.,15.)
        ],true);
        curve.nodes[1].exit=Point::new(11.123456,4.);
        curve.style.rule=path::Rule::Evenodd;
        curve.opacity=0.75;
        let id=book.add(name,Paths::single(curve)).unwrap();
        if i==2{book.clip=Some(Clip{id,flatness:0.625,rest:Default::default()});}
    }
    let mut work=Paths::single(Curve::polyline("work",[
        Point::new(5.25,11.),Point::new(142.,40.)
    ],false));
    work.items[0].nodes[0].smooth=true;
    path::set_book(&mut d,&book).unwrap();
    path::set_work(&mut d,Some(&work)).unwrap();
    (d,book,work)
}
fn resource(bytes:&[u8],id:u16)->(&[u8],usize){
    let mut key=*b"8BIM\0\0";
    key[4..].copy_from_slice(&id.to_be_bytes());
    let i=bytes.windows(6).position(|v|v==key).unwrap()+6;
    let n=bytes[i]as usize;
    (&bytes[i+1..i+1+n],i+(1+n).next_multiple_of(2)+4)
}
#[test]
fn work_and_named_paths_keep_clip_selection_when_pascal_names_collide(){
    let (doc,book,work)=fixture();
    for format in [Format::Psb,Format::Psd]{
        let mut bytes=encode(&doc,format);
        let names=(2000..2003).map(|id|resource(&bytes,id).0.to_vec()).collect::<Vec<_>>();
        assert!(names.iter().all(|n|n.is_ascii()));
        assert_ne!(names[0],names[1]);assert_ne!(names[0],names[2]);assert_ne!(names[1],names[2]);
        let clip=resource(&bytes,2999).1;
        assert_eq!(&bytes[clip+1..clip+1+bytes[clip]as usize],&names[2]);
        let read=decode(&bytes,Mode::Layers);
        assert_eq!(path::book(&read).unwrap(),book);
        assert_eq!(path::work_path(&read).unwrap(),Some(work.clone()));
        let i=bytes.windows(8).position(|v|v==b"8BIMmDph").unwrap();
        bytes[i+4]=b'X';
        let plain=decode(&bytes,Mode::Layers);
        let b=path::book(&plain).unwrap();
        assert_eq!(b.items.iter().map(|k|k.name.as_str()).collect::<Vec<_>>(),["Path 2","前景","背景"]);
        let clip=b.clip.as_ref().unwrap();
        assert_eq!(clip.id,b.items[2].id);assert_eq!(clip.flatness,0.625);
        let c=&b.items[0].vector.items[0];
        assert_eq!(c.style.rule,path::Rule::Evenodd);
        assert!((c.nodes[1].exit.x-11.123456).abs()<0.00001);
        let current=path::work_path(&plain).unwrap().unwrap();
        assert!(!current.items[0].closed);assert!(current.items[0].nodes[0].smooth);
        assert!((current.items[0].nodes[1].at.x-142.).abs()<0.00001);
        let merged=decode(&bytes,Mode::Merged);
        assert!(path::book(&merged).unwrap().items.is_empty());
        assert!(path::work_path(&merged).unwrap().is_none());
    }
}
#[test]
fn origin_resource_only_affects_the_matching_saved_path(){
    let (mut d,mut book,_)=fixture();
    let mut rect=path::Primitive::new(path::Kind::Rect,Point::new(0.,1.),Point::new(20.,15.));
    rect.corners=[0.5,1.,2.,4.];
    book.items[1].vector=Paths::single(rect.build("round").unwrap());
    path::set_book(&mut d,&book).unwrap();
    let mut bytes=encode(&d,Format::Psb);
    assert!(resource(&bytes,3000).0.is_empty());
    let i=bytes.windows(8).position(|v|v==b"8BIMmDph").unwrap();
    bytes[i+4]=b'X';
    let out=decode(&bytes,Mode::Layers);
    let rows=path::book(&out).unwrap().items;
    assert!(rows[0].vector.items[0].shape.is_none());
    assert_eq!(rows[1].vector.items[0].shape.as_ref(),Some(&rect));
    assert!(rows[2].vector.items[0].shape.is_none());
}
#[test]
fn one_bad_resource_does_not_hide_other_paths_or_shift_their_names(){
    let (doc,_,_)=fixture();
    let mut bytes=encode(&doc,Format::Psd);
    let i=resource(&bytes,2001).1;
    bytes[i]=255;
    let output=read(Cursor::new(bytes),Mode::Layers,CAP,&Context::standalone()).unwrap();
    assert!(!output.warnings.is_empty());
    let book=path::book(&output.doc).unwrap();
    assert_eq!(book.items.len(),2);
    assert_eq!(book.items[1].name,"背景");
    assert_eq!(book.clip.as_ref().unwrap().id,book.items[1].id);
    assert_eq!(output.doc.active_layer().pixels.pixel(0,0),[65535;4]);
}
#[test]
fn updated_clip_flatness_and_removal_do_not_resurrect_old_paths(){
    let (doc,_,_)=fixture();
    let mut bytes=encode(&doc,Format::Psb);
    let at=resource(&bytes,2999).1;
    let n=at+1+bytes[at]as usize;
    bytes[n..n+4].copy_from_slice(&81920u32.to_be_bytes());
    let mut edit=decode(&bytes,Mode::Layers);
    assert_eq!(path::book(&edit).unwrap().clip.unwrap().flatness,1.25);
    path::set_book(&mut edit,&Book::default()).unwrap();
    path::set_work(&mut edit,None).unwrap();
    let empty=encode(&edit,Format::Psd);
    assert!(!empty.windows(8).any(|v|v==b"8BIMpths"));
    let reopened=decode(&empty,Mode::Layers);
    assert!(path::book(&reopened).unwrap().items.is_empty());
    assert!(path::work_path(&reopened).unwrap().is_none());
}
