use super::*;
const R:Color=[65535,0,0,65535];
const G:Color=[0,65535,0,65535];
const B:Color=[0,0,65535,65535];

#[test]
fn streamed_decode_and_tiled_resizing_match_at_every_16_bit_channel(){
    let area=[3,6,139,11];
    let raw=plane::generate(area,ROOM,&ctx(),|x,y|{
        let a=match (x*7+y)%8{0=>0,1=>1,2=>65535,_=>(x*283+y*3317) as u16};
        [(x*731)as u16,(y*4007)as u16,(x*553+y*991)as u16,a]
    }).unwrap();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let encoded=raw.png(depth,ROOM,&ctx()).unwrap();
        let original=Plane::decode(&encoded,area,ROOM,&ctx()).unwrap();
        for (w,h) in [(1,1),(5,3),(181,8),(138,61),(141,19),(139,2),(191,11)]{
            let out=[11,17,w,h];
            let direct=Plane::decode(&encoded,out,ROOM,&ctx()).unwrap();
            let reference=original.resized(out,ROOM,&ctx()).unwrap();
            for y in 17..17+h{for x in 11..11+w{
                assert_eq!(direct.sample(x,y),reference.sample(x,y),"{w}×{h} at {x},{y}");
            }}
        }
    }
}

#[test]
fn link_decode_requires_the_recorded_crop_extent_before_resizing(){
    let size=[8,8];
    let mut link=Link::new("layer".into(),size,[2,2,4,4],png(&solid([0,0,1,1],R)));
    assert!(Edits::detect(&Tiles::default(),size,&link,ROOM,&ctx()).is_err());
    link.area=[2,2,1,1];
    link.paint=Some(Mask::new(png(&solid([0,0,2,1],G)),[2,2,1,1]));
    assert!(Edits::detect(&Tiles::default(),size,&link,ROOM,&ctx()).is_err());
}

#[test]
fn exact_coverage_and_linear_reconstruction_never_bleed_hidden_rgb(){
    let mut plane=solid([18,11,3,1],R);
    plane.pixels.row_mut(1,0,3)[0]=[0,0,65535,0];
    plane.pixels.row_mut(2,0,3)[0]=G;
    let tiny=plane.resized([0,0,1,1],ROOM,&ctx()).unwrap();
    assert_eq!(tiny.sample(0,0),[32768,32768,0,43690]);
    let view=View{size:[1,1],..plane.view()};
    assert_eq!(plane.rgba8(view,ROOM,&ctx()).unwrap(),[128,128,0,170]);
    let two=plane.resized([0,0,2,1],ROOM,&ctx()).unwrap();
    assert_eq!(two.sample(0,0),[65535,0,0,43690]);
    assert_eq!(two.sample(1,0),[0,65535,0,43690]);
    let bigger=plane.crop([18,11,2,1],ROOM,&ctx()).unwrap().resized([0,0,3,3],ROOM,&ctx()).unwrap();
    assert_eq!(bigger.sample(1,1),[65535,0,0,32768]);
}

#[test]
fn single_pixel_frame_remains_visible_even_when_off_the_sample_centre(){
    let mut b=board([8,2],CLEAR);
    b.boxes.push(frame([1,0,1,2],R));
    let scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    let tiny=View::fit(b.size,1);
    let result=scene.render(tiny,ROOM,&ctx()).unwrap();
    assert_eq!(result.sample(0,0),[65535,0,0,8192]);
    check_stage(&scene,&scene.stage(tiny,ROOM,&ctx()).unwrap());
    let big=View{size:[16,2],..View::full(b.size)};
    let result=scene.render(big,ROOM,&ctx()).unwrap();
    assert_eq!(result.sample(0,0),CLEAR);
    assert_eq!(result.sample(1,0),[65535,0,0,16384]);
    assert_eq!(result.sample(2,0),[65535,0,0,49151]);
    assert_eq!(result.sample(4,0),[65535,0,0,16384]);
    assert_eq!(result.sample(5,0),CLEAR);
    check_stage(&scene,&scene.stage(big,ROOM,&ctx()).unwrap());
}

#[test]
fn intrinsic_alpha_mattes_and_protection_are_sampled_together(){
    let a=[0,0,2,1];
    let mut b=board([2,1],CLEAR);
    let mut f=frame(a,R);
    let mut colors=solid(a,G);
    colors.pixels.row_mut(0,0,2)[0]=[65535,0,0,32768];
    f.push(Candidate::new(png(&colors),a)).unwrap();
    let l=[0,0,1,1];
    f.mask=Some(Mask::new(png(&solid(l,[65535;4])),l));
    f.lock_area=Some(Mask::new(png(&solid(l,[65535;4])),l));
    f.lock_image=Some(Mask::new(png(&solid(l,B)),l));
    let id=f.id.clone();
    b.boxes.push(f);
    let mut scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    let tiny=View::fit(b.size,1);
    let stage=scene.stage(tiny,ROOM,&ctx()).unwrap();
    assert_eq!(scene.render(tiny,ROOM,&ctx()).unwrap().sample(0,0),[0,0,65535,32768]);
    check_stage(&scene,&stage);
    scene.set_protected(&id,false).unwrap();
    assert_eq!(scene.render(tiny,ROOM,&ctx()).unwrap().sample(0,0),[65535,0,0,16384]);
    check_stage(&scene,&stage);
}

#[test]
fn handwritten_pixels_and_manual_erasures_are_not_lost_at_thumbnail_size(){
    let a=[0,0,4,1];
    let mut b=board([4,1],CLEAR);
    b.boxes.push(frame(a,B));
    let mut scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    let mut current=solid(a,B);
    let link=Link::new("layer".into(),b.size,a,png(&current));
    current.pixels.row_mut(0,0,4)[0]=R;
    current.pixels.row_mut(1,0,4)[0]=CLEAR;
    let edits=Edits::detect(&current.pixels,b.size,&link,ROOM,&ctx()).unwrap();
    scene.set_edits(&b.boxes[0].id,edits).unwrap();
    let tiny=View::fit(b.size,1);
    let px=scene.render(tiny,ROOM,&ctx()).unwrap().sample(0,0);
    assert_eq!(px,[21845,0,43690,49152]);
    let mut stage=scene.stage(tiny,ROOM,&ctx()).unwrap();
    check_stage(&scene,&stage);
    stage.set_compare(Some(1.));
    check_stage(&scene,&stage);
    assert_eq!(stage.cpu(&scene,ROOM,&ctx()).unwrap(),[0;4]);
}

#[test]
fn every_tap_set_is_monotonic_in_range_and_normalized(){
    use crate::sampling::Kernel;
    for (input,output) in [(1,16384),(16384,1),(16384,16383),(16383,16384),
        (337,17),(11,139),(431,431),(429,128),(10,4)]{
        let mut previous=37;
        for i in 0..output{
            let f=Kernel::new(37,input,output,i);
            assert!(f.first>=previous && f.last>=f.first && f.last<37+input as i32);
            assert_eq!((f.first..=f.last).map(|k|f.weight(k)).sum::<u32>(),f.total);
            previous=f.first;
        }
    }
}
