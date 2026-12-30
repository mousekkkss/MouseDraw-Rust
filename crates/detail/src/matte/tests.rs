use super::*;
const CAP:usize=32<<20;
const WHITE:Color=[65535;4];
const RED:Color=[65535,0,0,65535];
const EMPTY:Color=[0;4];
fn image([w,h]:[u32;2],mut f:impl FnMut(u32,u32)->Color)->Plane{
    let mut pixels=Tiles::default();
    for y in 0..h{
        let line=(0..w).map(|x|f(x,y)).collect::<Vec<_>>();
        pixels.blit([0,y],[w,1],&line,w);
    }
    Plane{area:[0,0,w as i32,h as i32],pixels}
}
fn edge(clean:bool)->(Plane,Plane){
    let p=image([36,22],|x,_|match x{
        8 if !clean=>[65535,32767,32767,65535],
        8..=18=>RED,
        _=>WHITE,
    });
    let mask=image([36,22],|x,_|match x{8=>[0,0,0,32768],9..=18=>[0,0,0,65535],_=>EMPTY});
    (p,mask)
}
fn masked(p:&Plane,m:&Plane,o:Options)->Plane{
    apply_mask(p,m,&o,Depth::Sixteen,CAP,&Context::standalone()).unwrap()
}

#[test]
fn opaque_luminance_masks_use_full_precision_and_partial_masks_stay_shared(){
    let ctx=Context::standalone();
    let mut p=image([EDGE+5,7],|x,_|{
        if x==0{return RED;}
        let level=if x==1{65535}else{x as u16*27};
        [level,level,level,65535]
    });
    p.area[0]=21;p.area[1]=48;
    let c=coverage(&p,CAP,&ctx).unwrap();
    assert_eq!(c.area,p.area);
    assert_eq!(c.pixels.pixel(0,0)[3],13933);
    assert_eq!(c.pixels.pixel(1,0)[3],65535);
    assert_eq!(c.pixels.pixel(EDGE+1,4)[3],(EDGE+1)as u16*27);
    assert_eq!(p.pixels.pixel(0,0),RED);
    assert!(coverage(&p,0,&ctx).is_err());
    p.pixels.row_mut(EDGE+4,6,EDGE+5)[0][3]=65534;
    let same=coverage(&p,0,&ctx).unwrap();
    assert!(p.pixels.token().matches(&same.pixels));
    assert_eq!(same.pixels.pixel(0,0),RED);
}

#[test]
fn a_user_mask_multiplies_intrinsic_alpha_only_once_even_at_one_code(){
    let p=image([7,5],|_,_|[111,113,119,32768]);
    let m=image([7,5],|x,_|[0,0,0,match x{0=>1,1=>32768,_=>65535}]);
    let opt=Options{outline:Outline::Source,decontaminate:false,..Default::default()};
    let out=masked(&p,&m,opt);
    assert_eq!(out.pixels.pixel(0,0),[111,113,119,1]);
    assert_eq!(out.pixels.pixel(1,0),[111,113,119,16384]);
    assert_eq!(out.pixels.pixel(2,0),[111,113,119,32768]);
    let self_copy=render(&p,&p,References::default(),&Options::default(),Depth::Sixteen,CAP,&Context::standalone()).unwrap();
    assert!(p.pixels.token().matches(&self_copy.pixels));
}

#[test]
fn foreground_colour_is_unmixed_before_the_matte_is_tightened(){
    let (p,m)=edge(false);
    let normal=masked(&p,&m,Options::default());
    let tight=masked(&p,&m,Options{choke:0.25,..Default::default()});
    let a=normal.pixels.pixel(8,7);
    let b=tight.pixels.pixel(8,7);
    assert_eq!(a[0],65535);assert!(a[1]<3&&a[2]<3);
    assert_eq!(a[3],32768);assert!(b[3].abs_diff(21846)<=1);
    assert_eq!(a[..3],b[..3]);
    assert_eq!(normal.pixels.pixel(1,1),EMPTY);
    assert_eq!(normal.pixels.pixel(13,7),RED);
    assert_eq!(p.pixels.pixel(8,7),[65535,32767,32767,65535]);
}
#[test]
fn straight_edge_colours_and_colour_only_alpha_survive_cleanup(){
    let (p,m)=edge(true);
    let cleaned=masked(&p,&m,Options::default());
    assert_eq!(cleaned.pixels.pixel(8,4),[65535,0,0,32768]);
    let (p,m)=edge(false);
    let corrected=masked(&p,&m,Options{colour_only:true,..Default::default()});
    assert_eq!(corrected.pixels.pixel(8,4)[3],65535);
    assert!(corrected.pixels.pixel(8,4)[1]<3);
    assert_eq!(corrected.pixels.pixel(1,4),WHITE);
}
#[test]
fn the_result_outline_can_follow_a_connected_strand_without_picking_up_specks(){
    let size=[40,30];
    let original=image(size,|x,_|if (8..=18).contains(&x){RED}else{EMPTY});
    let result=image(size,|x,y|if (8..=18).contains(&x)||y==10&&(19..=22).contains(&x)||x==25&&y==3{RED}else{WHITE});
    let draw=|outline,strands|{
        render(&original,&result,References::default(),&Options{outline,strands,..Default::default()},
            Depth::Sixteen,CAP,&Context::standalone()).unwrap()
    };
    let lifted=draw(Outline::Result,true);
    assert_eq!(lifted.pixels.pixel(21,10),RED);
    assert_eq!(lifted.pixels.pixel(25,3),EMPTY);
    assert_eq!(draw(Outline::Source,true).pixels.pixel(21,10),EMPTY);
    assert_eq!(draw(Outline::Result,false).pixels.pixel(21,10),EMPTY);
}
#[test]
fn painted_subject_masks_take_priority_and_sample_pixel_centres(){
    let p=image([4,1],|_,_|RED);
    let small=image([2,1],|x,_|if x==0{WHITE}else{EMPTY});
    let options=Options{source:Source::Subject,outline:Outline::Source,decontaminate:false,..Default::default()};
    let ctx=Context::standalone();
    assert!(render(&p,&p,References::default(),&options,Depth::Sixteen,CAP,&ctx).is_err());
    let refs=References{subject:Some(&small),..Default::default()};
    let output=render(&p,&p,refs,&options,Depth::Sixteen,CAP,&ctx).unwrap();
    assert_eq!([0,1,2,3].map(|x|output.pixels.pixel(x,0)[3]),[65535,49151,16384,0]);
    assert!(render(&p,&p,refs,&options,Depth::Sixteen,100,&ctx).is_err());
}
#[test]
fn requested_subject_uses_local_selection_and_a_uniform_frame_never_goes_silently_blank(){
    let p=image([76,57],|x,y|if (17..61).contains(&x)&&(10..47).contains(&y){
        [52200,5123,450,33971]
    }else{WHITE});
    let ctx=Context::standalone();
    let options=Options{source:Source::Subject,outline:Outline::Source,decontaminate:false,..Default::default()};
    let token=p.pixels.token();
    let mut progress=Vec::new();
    let output=render_progress(&p,&p,References::default(),&options,Depth::Sixteen,CAP,&ctx,
        |v|progress.push(v)).unwrap();
    assert!(progress.windows(2).all(|pair|pair[0]<=pair[1]));
    assert_eq!(progress.last(),Some(&1.));
    assert!(token.matches(&p.pixels));
    assert_eq!(output.pixels.pixel(37,21),[52200,5123,450,33971]);
    assert_eq!(output.pixels.pixel(1,2)[3],0);
    let blank=image([32,32],|_,_|WHITE);
    assert!(subject(&blank,CAP,&ctx).is_err());
    assert!(subject(&p,900,&ctx).is_err());
}
#[test]
fn recovery_field_and_contour_search_have_no_tile_seams(){
    let size=[291,162];
    let original=image(size,|x,y|if x>80+y/12&&x<211{RED}else{EMPTY});
    let result=image(size,|x,y|{
        if x>77+y/12&&x<212||y==82&&x<218&&x>=211{RED}
        else{[57000+(x*12)as u16,64000,60500+(y*8)as u16,65535]}
    });
    let ctx=Context::standalone();
    let config=Options{outline:Outline::Result,..Default::default()};
    let mut inputs=Inputs::new(&original,&result,References::default(),config,CAP,&ctx).unwrap();
    let full=inputs.run(Depth::Sixteen,Some(size),&mut |_|{}).unwrap();
    let tiled=inputs.run(Depth::Sixteen,Some([68,41]),&mut |_|{}).unwrap();
    for y in 0..size[1]{for x in 0..size[0]{
        assert_eq!(full.pixels.pixel(x,y),tiled.pixels.pixel(x,y),"pixel {x},{y}");
    }}
}
#[test]
fn options_only_deserialize_control_values(){
    let loaded=Options::from_value(&serde_json::json!({"outline":"source","source":"cutout","reach":99,"choke":2,
        "colourOnly":true,"strands":false,"path":"ignored","subject":"invalid"}));
    assert_eq!(loaded.outline,Outline::Source);
    assert_eq!(loaded.source,Source::Cutout);
    assert!(loaded.colour_only&&!loaded.strands);
    assert_eq!(loaded.reach,2.5);assert_eq!(loaded.choke,0.6);
    assert!(serde_json::to_value(loaded).unwrap().get("path").is_none());
}
