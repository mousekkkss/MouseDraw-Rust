use super::*;
fn exercise(f:impl FnOnce(Work<'_>)){let ctx=Context::standalone();f(Work::new(&ctx,16<<20));}
mod channels_test;
mod region_test;
mod lab_test;
mod sparse;
#[cfg(target_os = "linux")]
mod inverse;

#[cfg(target_os = "linux")]
fn invert_task(s: &Selection, work: Work<'_>) -> Result<Selection> {
    remap(s, |v| !v, work)
}
fn sum(m:&Selection)->u64{
    let [w,h]=m.size();
    (0..h).map(|y|(0..w).map(|x|u64::from(m.value(x,y))).sum::<u64>()).sum()
}
#[test]
fn subpixel_shapes_preserve_area_and_cross_tiles(){
    exercise(|w|{
        let a=[127.25,127.5]; let b=[130.75,129.25];
        let rect=rasterize([257;2],&Shape::rect(a,b),true,w).unwrap();
        assert_eq!(rect.value(127,127),24576);
        assert_eq!(rect.value(129,128),FULL);
        assert_eq!(rect.value(130,129),12288);
        assert_eq!(rect.bytes(),PAGE_BYTES*4);
        let poly=rasterize([257;2],&Shape::Polygon(vec![a,[b[0],a[1]],b,[a[0],b[1]]]),true,w).unwrap();
        assert_eq!(sum(&rect),sum(&poly));
        let circle=rasterize([3;2],&Shape::Ellipse{a:[0.;2],b:[2.;2]},true,w).unwrap();
        assert_eq!(circle.value(0,0),word(65535.*std::f64::consts::FRAC_PI_4));
        let rounded=rasterize([4;2],&Shape::Rect{a:[0.;2],b:[4.;2],radius:1.},true,w).unwrap();
        assert_eq!(rounded.value(3,3),circle.value(0,0));
        assert_eq!(rounded.value(1,1),FULL);
    });
}

#[test]
fn even_odd_lasso_keeps_crossing_and_tiny_slivers(){
    exercise(|w|{
        let s=Shape::Polygon(vec![[0.,0.],[1.,1.],[0.,1.],[1.,0.]]);
        assert_eq!(rasterize([1;2],&s,true,w).unwrap().value(0,0),32768);
        let hair=Shape::Polygon(vec![[0.,0.],[1.,0.],[1.,1./4096.]]);
        assert_eq!(rasterize([1;2],&hair,true,w).unwrap().value(0,0),8);
        assert_eq!(rasterize([1;2],&hair,false,w).unwrap().value(0,0),0);
        let clipped=Shape::Polygon(vec![[-20.,-20.],[1.,-20.],[1.,1.],[-20.,1.]]);
        assert_eq!(rasterize([1;2],&clipped,true,w).unwrap().value(0,0),FULL);
    });
}

#[test]
fn limited_work_refuses_dense_allocations_but_accepts_uniform_masks(){
    exercise(|w|{
        let tiny=Work::new(w.ctx,1);
        let s=rasterize([65536;2],&Shape::rect([0.;2],[65536.;2]),true,tiny).unwrap();
        assert_eq!(s.bytes(),0);
        assert_eq!(s.base(),FULL);
        assert!(rasterize([65536;2],&Shape::rect([12.;2],[65536.;2]),false,tiny).is_err());
        assert!(rasterize([2;2],&Shape::rect([0.;2],[f32::NAN;2]),false,w).is_err());
        assert!(modify(&s,Modify::Feather,f32::NAN,false,Corner::Sharp,w).is_err());
        assert!(transform(&s,Transform{scale:[0.;2],..Default::default()},w).is_err());
    });
}

#[test]
fn compositing_keeps_partial_precision_and_inverted_base(){
    exercise(|w|{
        let mut a=Selection::new([1024;2],FULL);
        a.row_mut(150,191)[0]=32651;
        let mut b=Selection::new(a.size(),0);
        b.row_mut(150,191)[0]=45;
        b.row_mut(830,71)[0]=7162;
        for mode in [Mode::Replace,Mode::Add,Mode::Subtract,Mode::Intersect]{
            let r=combine(Some(&a),&b,mode,w).unwrap();
            assert_eq!(r.value(0,0),mode.apply(FULL,0));
            assert_eq!(r.value(150,191),mode.apply(32651,45));
            assert_eq!(r.value(830,71),mode.apply(FULL,7162));
        }
        assert_eq!(Mode::Add.apply(32768,32768),49152);
        assert_eq!(Mode::Subtract.apply(32768,32768),16384);
        assert!(combine(None,&b,Mode::Intersect,w).is_err());
    });
}

#[test]
fn transform_uses_pixel_centers_and_preserves_exact_integer_moves(){
    exercise(|w|{
        let mut a=Selection::new([267;2],FULL);
        a.row_mut(128,128)[0]=1001;
        let s=transform(&a,Transform{offset:[-1.,1.],..Default::default()},w).unwrap();
        assert_eq!(s.base(),FULL);
        assert_eq!(s.value(127,129),1001);
        assert_eq!(s.value(266,128),0);
        assert_eq!(s.value(127,0),0);
        let mut mark=Selection::new([5;2],0);
        mark.row_mut(2,1)[0]=60123;
        let rotated=transform(&mark,Transform{center:[2.5;2],radians:std::f32::consts::FRAC_PI_2,..Default::default()},w).unwrap();
        assert_eq!(rotated.value(3,2),60123);
        let shifted=transform(&mark,Transform{offset:[0.5,0.],..Default::default()},w).unwrap();
        assert_eq!(shifted.value(2,1),30062);
        assert_eq!(shifted.value(3,1),30062);
    });
}

#[test]
fn disk_and_square_match_brute_force_on_soft_masks(){
    exercise(|work|{
        let mut mask=Selection::new([17,13],0);
        for y in 0..13{
            for x in 0..17{
                mask.row_mut(x,y)[0]=((x*17871+y*11715+1)%65535) as u16;
            }
        }
        for variant in [Modify::Expand,Modify::Contract]{
            for corner in [Corner::Round,Corner::Sharp]{
                for keep in [false,true]{
                    let dst=modify(&mask,variant,3.,keep,corner,work).unwrap();
                    for y in 0..13i32{
                        for x in 0..17i32{
                            let mut values=Vec::new();
                            for j in -3..=3{for i in -3..=3{
                                if corner==Corner::Round&&i*i+j*j>9{continue;}
                                let outside=(x+i<0||x+i>=17)||(y+j<0||y+j>=13);
                                if !outside||!keep{values.push(mask.value((x+i) as u32,(y+j) as u32));}
                            }}
                            let expected=if variant==Modify::Expand{values.iter().max()}else{values.iter().min()};
                            assert_eq!(dst.value(x as u32,y as u32),*expected.unwrap());
                        }
                    }
                }
            }
        }
    });
}

#[test]
fn feather_has_no_window_seams_and_preserves_edges_on_request(){
    exercise(|w|{
        let mut mask=Selection::new([1024,17],0);
        mask.row_mut(511,8)[0]=FULL;
        mask.row_mut(512,8)[0]=FULL;
        for r in [1.25,7.75]{
            let out=modify(&mask,Modify::Feather,r,false,Corner::Sharp,w).unwrap();
            assert!(out.value(511,8)>0);
            for d in 0..24{assert_eq!(out.value(511-d,8),out.value(512+d,8));}
        }
        let full=Selection::new([256,5],FULL);
        assert_eq!(modify(&full,Modify::Feather,3.,true,Corner::Sharp,w).unwrap().bytes(),0);
        assert!(modify(&full,Modify::Feather,3.,false,Corner::Sharp,w).unwrap().value(0,0)<32768);
    });
}

#[test]
fn border_is_inside_for_width_one_and_low_alpha_smoothing_is_stable(){
    exercise(|w|{
        let mut mask=Selection::rectangle([31;2],[5;2],[25;2]);
        let outline=modify(&mask,Modify::Border,1.,false,Corner::Round,w).unwrap();
        assert_eq!(outline.value(5,5),FULL);
        assert_eq!(outline.value(4,5),0);
        assert_eq!(outline.value(6,6),0);
        mask=remap(&mask,|v|v.min(1371),w).unwrap();
        let soft=modify(&mask,Modify::Smooth,3.,false,Corner::Sharp,w).unwrap();
        assert_eq!(soft.value(12,12),1371);
        assert_eq!(soft.value(1,1),0);
    });
}
#[test]
fn sparse_and_dense_mask_products_match_one_pixel_operations(){
    exercise(|work|{
        for paper in [0,21837,FULL]{
            for ink in [0,43810,FULL]{
                let mut left=Selection::new([385,11],paper);
                let mut right=Selection::new([385,11],ink);
                for x in 0..256{
                    left.row_mut(x,0)[0]=(x*1249)as u16;
                    right.row_mut(x+128,0)[0]=(x*7919)as u16;
                }
                for mode in [Mode::Add,Mode::Subtract,Mode::Intersect]{
                    let out=combine(Some(&left),&right,mode,work).unwrap();
                    for y in 0..2{
                        for x in 0..385{
                            assert_eq!(out.value(x,y),mode.apply(left.value(x,y),right.value(x,y)),
                                       "{mode:?} {paper} {ink} x={x}");
                        }
                    }
                }
            }
        }
    });
}
