use super::*;
use mousedraw_paths::{self as path,Align,Cap,Curve,Dash,Join,Paths,Point};
fn document(closed:bool)->(Document,Paths){
    let mut doc=Document::new(146,24,Depth::Sixteen).unwrap();
    doc.paper=None;
    let mut c=Curve::polyline("shape",[
        Point::new(110.25,4.),Point::new(128.5,2.5),Point::new(142.,17.),Point::new(112.,21.25)
    ],closed);
    c.stroked=true;c.width=3.25;
    c.nodes[1].enter=Point::new(117.,7.);
    c.nodes[1].exit=Point::new(132.25,1.5);
    c.style.stroke16=Some([32517,65510,21]);
    c.style.fill16=Some([65128,113,740]);
    c.color=path::hex(c.style.stroke16.unwrap());
    c.fill=path::hex(c.style.fill16.unwrap());
    c.style.cap=Cap::Round;
    c.style.join=Join::Bevel;
    if closed{c.style.align=Align::Outside;}else{
        c.style.dash=Dash::Dash;c.style.length=1.25;c.style.gap=0.75;
        c.style.extra=vec![3.,2.];c.style.offset=1.125;
    }
    let v=Paths::single(c);
    let raw=path::project(&v,doc.dimensions(),path::Work::new(&Context::standalone(),CAP)).unwrap();
    let l=doc.active_mut();l.pixels=raw;
    l.mask=Some(Tiles::default());l.mask_default=ONE;
    l.mask.as_mut().unwrap().row_mut_with(128,10,146,[0,0,0,ONE])[0][3]=2441;
    path::put_layer_vector(l,Some(&v)).unwrap();
    (doc,v)
}
fn check_pixels(d:&Document,r:&Document){
    assert!(path::layer_mask(r.active_layer()).unwrap().is_none());
    assert_eq!(r.active_layer().mask.as_ref().unwrap().pixel(128,10)[3],2441);
    let mut fractional=0;
    for y in 0..24{for x in 100..146{
        let src=d.active_layer().pixels.pixel(x,y);
        if src[3]!=0&&src[3]!=ONE{fractional+=1;}
        assert_eq!(src,r.active_layer().pixels.pixel(x,y));
        assert_eq!(mousedraw_canvas::sample(d,x,y,false),mousedraw_canvas::sample(r,x,y,false));
    }}
    assert!(fractional>0);
}
#[test]
fn stroke_and_solid_fill_survive_straight_alpha_masks_and_plain_adobe_records(){
    for closed in [false,true]{
        let (d,v)=document(closed);
        for f in [Format::Psd,Format::Psb]{
            let mut data=encode(&d,f);
            for key in [b"8BIMvstk",b"8BIMvsms",b"8BIMvscg"]{assert!(data.windows(8).any(|k|k==key));}
            let r=decode(&data,Mode::Layers);
            check_pixels(&d,&r);
            assert_eq!(path::layer_vector(r.active_layer()).unwrap().unwrap(),v);
            let i=data.windows(8).position(|k|k==b"8BIMmDob").unwrap();
            data[i+4]=b'X';
            let r=decode(&data,Mode::Layers);
            check_pixels(&d,&r);
            let shape=path::layer_vector(r.active_layer()).unwrap().unwrap();
            let c=&shape.items[0];let src=&v.items[0];
            assert_eq!(c.closed,closed);assert_eq!(c.filled,closed);assert!(c.stroked);
            assert_eq!(c.width,src.width);assert_eq!(c.style.cap,src.style.cap);
            assert_eq!(c.style.align,src.style.align);assert_eq!(c.style.stroke16,src.style.stroke16);
            assert_eq!(c.style.extra,src.style.extra);
            if closed{assert_eq!(c.style.fill16,src.style.fill16);}
            assert!((c.nodes[1].exit.x-src.nodes[1].exit.x).abs()<1e-5);
        }
    }
}
#[test]
fn modified_stroke_overrides_stale_private_recipe(){
    let (d,_)=document(true);
    let mut data=encode(&d,Format::Psd);
    let mut record=b"#Pxl".to_vec();record.extend_from_slice(&3.25f64.to_be_bytes());
    let i=data.windows(record.len()).position(|k|k==record).unwrap()+4;
    data[i..i+8].copy_from_slice(&6.75f64.to_be_bytes());
    let r=decode(&data,Mode::Layers);
    check_pixels(&d,&r);
    assert_eq!(path::layer_vector(r.active_layer()).unwrap().unwrap().items[0].width,6.75);
}
#[test]
fn pressure_profile_stays_editable_without_turning_into_a_fixed_width_stroke(){
    let (mut d,mut v)=document(false);
    v.items[0].style.dash=Dash::Solid;
    v.items[0].style.extra.clear();
    v.items[0].rest.insert("mousedrawWidth".into(),serde_json::json!([0.25,0.75,1.25,0.125]));
    path::put_layer_vector(d.active_mut(),Some(&v)).unwrap();
    let bytes=encode(&d,Format::Psb);
    assert!(!bytes.windows(8).any(|k|k==b"8BIMvstk"));
    let r=decode(&bytes,Mode::Layers);
    check_pixels(&d,&r);
    assert_eq!(path::layer_vector(r.active_layer()).unwrap().unwrap(),v);
}
