use super::*;

#[test]
fn tiling_bounds_the_device_plane_and_covers_every_output_pixel(){
    for (input,total) in [(1,12288),(37,59),(173,173),(175,784),(4800,14000),(16384,16384),(1000,970)]{
        for side in [64,96,128,160]{
            let band=Band::new(input,total,side,352);
            let mut n=0;
            for x in (0..total).step_by(band.step as usize){
                let core=band.step.min(total-x);
                let size=core+band.extra(x,core);
                let (start,w)=band.support(x,size,side);
                assert!(w<=side&&start+w<=input&&w>0);
                assert!(start*total<=x*input);
                assert!((start+w)*total>=(x+size)*input);
                assert!(size<=352);
                n+=core;
            }
            assert_eq!(n,total);
        }
    }
}
#[test]
fn a_four_way_join_is_a_partition_of_unity_in_both_directions(){
    let band=Band{step:3,input:6,total:6,fade:2,context:1};
    let grid=Grid{x:band,y:band,side:8,border:0};
    let mut seam=Seam::new(grid).unwrap();
    for core in Rect::each([6,6],[3,3]){
        let (area,_)=grid.piece(core);
        let x=core.x as f32/3.;
        let y=core.y as f32/3.;
        let mut data=vec![[x,y,x*y,0.789];area.count()];
        seam.join(core,area,area,&mut data);
        if x*y>0.{
            let amount=0.5*(1.-std::f32::consts::FRAC_PI_4.cos());
            assert!((data[0][0]-amount).abs()<1e-6);
            assert!((data[0][1]-amount).abs()<1e-6);
            assert!((data[0][2]-amount*amount).abs()<1e-6);
            assert_eq!(data[0][3],0.789);
        }
    }
}
#[test]
fn invisible_colours_cannot_leak_and_prediction_keeps_exact_alpha(){
    let mut pixels=[[0.,1.,0.,0.];15];
    assert!(!extend_rgb(&mut pixels,5).unwrap());
    pixels[6]=[1.,0.4,0.3,0.4];
    assert!(extend_rgb(&mut pixels,5).unwrap());
    assert!(pixels.into_iter().all(|p|p==[1.,0.4,0.3,0.]));
    let ctx=Context::standalone();
    let area=Rect{x:0,y:0,w:16,h:8};
    let input=Rect{x:0,y:0,w:4,h:2};
    let projection=sample::Projection::new([4,2],[16,8],&ctx).unwrap();
    let mut base=vec![[0.,0.25,0.125,1.];area.count()];
    let transparent=[0.8,0.9,0.2,0.];
    base[0]=transparent;
    let predicted=vec![[1.,0.,0.,1.];area.count()];
    projection.apply(&mut base,area,&predicted,input,false,&ctx).unwrap();
    assert_eq!(base[0],transparent);
    assert_eq!(base[2],[0.,0.25,0.125,1.]);
    assert_eq!(base[3],[1.,0.,0.,1.]);
    let mut flat=vec![[0.25,0.5,0.,0.75];area.count()];
    projection.apply(&mut flat,area,&predicted,input,true,&ctx).unwrap();
    assert!(flat.iter().all(|p|*p==[0.25,0.5,0.,0.75]));
}
#[test]
fn global_filter_taps_are_invariant_under_overlapping_prediction_crops(){
    let ctx=Context::standalone();
    let transform=sample::Projection::new([36,27],[81,50],&ctx).unwrap();
    let area=Rect{x:23,y:16,w:33,h:17};
    let run=|input:Rect|{
        let mut data=Vec::new();
        for y in input.y*4..(input.y+input.h)*4{
            for x in input.x*4..(input.x+input.w)*4{
                data.push([(x%7)as f32/6.,(y%13)as f32/12.,0.33,1.]);
            }
        }
        let mut base=vec![[0.,0.,0.,1.];area.count()];
        transform.apply(&mut base,area,&data,input,true,&ctx).unwrap();
        base
    };
    assert_eq!(run(Rect{x:0,y:0,w:36,h:27}),run(Rect{x:4,y:4,w:26,h:20}));
}
