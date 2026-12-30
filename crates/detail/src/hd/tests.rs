use super::*;
const CAP:usize=48<<20;
fn scene(size:[u32;2],f:impl Fn(u32,u32)->Color)->Plane{
    let [w,h]=size;
    let mut pixels=Tiles::default();
    for y in 0..h{
        let row=(0..w).map(|x|f(x,y)).collect::<Vec<_>>();
        pixels.blit([0,y],[w,1],&row,w);
    }
    Plane{pixels,area:[0,0,w as i32,h as i32]}
}
fn plain()->Settings{Settings{model:Model::None,size:Size::X1,aa:0,sharpen:0,..Default::default()}}
fn run(p:&Plane,s:&Settings)->Output{render(p,s,false,Depth::Sixteen,CAP,&Context::standalone()).unwrap()}

#[test]
fn planning_matches_the_device_budget_and_legacy_controls(){
    let mut s=Settings::default();
    assert_eq!(plan([420,170],&s,false).unwrap().size,[1680,680]);
    assert_eq!(plan([1024,777],&s,false).unwrap().size,[2048,1554]);
    assert_eq!(plan([4096,3072],&s,false).unwrap().size,[4096,3072]);
    s.size=Size::X4;
    let mobile=plan([4000,4000],&s,true).unwrap();
    assert!(mobile.limited);
    assert_eq!(mobile.size,[4096,4096]);
    assert!(plan([0,64],&s,false).is_err());
    let mut loaded=Settings::from_value(&serde_json::json!({"style":"ink","scale":3.219,"lineDark":255,"size":2}));
    assert_eq!(loaded.style,Style::Ink);
    assert_eq!(loaded.line_dark,200);assert_eq!(loaded.ink,55);
    assert_eq!(loaded.scale,3.22);assert_eq!(loaded.size,Size::X2);
    loaded.apply_style(Style::Soft);
    assert_eq!(loaded.sharpen,0);
    assert_eq!(loaded,serde_json::from_value::<Settings>(serde_json::to_value(loaded).unwrap()).unwrap());
}

#[test]
fn untouched_sixteen_bit_pixels_and_hidden_rgb_remain_exact(){
    let p=scene([19,13],|x,y|[x as u16*993,1235,64513,y as u16*1311]);
    let image=run(&p,&plain()).image;
    assert!(p.pixels.token().matches(&image.pixels));
    let s=Settings{size:Size::X2,..plain()};
    let solid=scene([17,9],|_,_|[411,54021,61111,11777]);
    let result=run(&solid,&s);
    assert_eq!(result.image.pixels.pixel(9,8),[411,54021,61111,11777]);
    let eight=render(&solid,&s,false,Depth::Eight,CAP,&Context::standalone()).unwrap();
    assert!(eight.image.pixels.pixel(2,1).iter().all(|v|v%257==0));
}

#[test]
fn transparent_colours_cannot_contaminate_the_scaled_silhouette(){
    let p=scene([28,18],|x,_|if x<14{[65535,0,0,65535]}else{[0,0,65535,0]});
    for alpha in [Alpha::Protect,Alpha::Smooth,Alpha::Pixel]{
        let s=Settings{size:Size::X3,alpha,..plain()};
        let q=run(&p,&s);
        let mut mixed=false;
        for x in 0..84{
            let [r,_,b,a]=q.image.pixels.pixel(x,8);
            if a>0{assert_eq!([r,b],[65535,0]);}
            mixed|=a!=0&&a!=65535;
        }
        assert_eq!(mixed,alpha!=Alpha::Pixel);
    }
}

#[test]
fn steep_reduction_keeps_off_centre_hairline_coverage(){
    let p=scene([1536,96],|x,_|if x==6{[65005,32,16,65535]}else{[0;4]});
    let q=run(&p,&Settings{size:Size::Long,long_side:256,..plain()});
    assert_eq!(q.image.size(),[256,16]);
    let [r,g,b,a]=q.image.pixels.pixel(1,9);
    assert_eq!([r,g,b],[65005,32,16]);
    assert!(a.abs_diff(10923)<=1);
}
#[test]
fn coherent_stripes_are_reduced_without_smoothing_across_an_ink_line(){
    let p=scene([160,64],|x,y|{
        let v=if x==65{0}else if y%2==0{26000}else{27200};
        [v,v,v,65535]
    });
    let q=run(&p,&Settings{destripe:Stripe::Strong,..plain()});
    let a=q.image.pixels.pixel(31,14)[0];let b=q.image.pixels.pixel(31,15)[0];
    assert!(a.abs_diff(b)<80);
    assert!(q.image.pixels.pixel(65,14)[0]<1000);
    assert_eq!(p.pixels.pixel(31,14)[0],26000);
}

#[test]
fn filters_publish_the_same_pixels_at_every_tile_boundary(){
    let p=scene([177,97],|x,y|{
        let v=((x*257+y*2341)%65536)as u16;
        [v,v/2,!v,if (x+y)%43==0{0}else{65535}]
    });
    let s=Settings{model:Model::Bold,size:Size::X2,aa:3,texture:-20,ink:82,sharpen:68,line_width:80,..plain()};
    let ctx=Context::standalone();
    let planned=plan(p.size(),&s,false).unwrap();
    let job=Job{source:&p,s,planned,depth:Depth::Sixteen,budget:CAP,ctx:&ctx};
    let whole=job.software(Some(planned.size),None,&mut |_|{}).unwrap();
    let parts=job.software(Some([79,55]),None,&mut |_|{}).unwrap();
    assert_eq!(whole.tiles,1);
    assert!(parts.tiles>4);
    for y in 0..planned.size[1]{for x in 0..planned.size[0]{
        assert_eq!(whole.image.pixels.pixel(x,y),parts.image.pixels.pixel(x,y),"pixel {x},{y}");
    }}
}

#[test]
fn unselected_neural_model_is_reported_and_a_failed_budget_cannot_change_the_source(){
    let p=scene([32,22],|_,_|[111,113,117,65535]);
    let s=Settings{model:Model::Anime,size:Size::X2,..Default::default()};
    let r=run(&p,&s);
    assert_eq!(r.engine,Engine::Edge);assert!(r.fallback.is_some());
    let id=p.pixels.token();
    assert!(render(&p,&s,false,Depth::Sixteen,12,&Context::standalone()).is_err());
    assert!(id.matches(&p.pixels));
}
