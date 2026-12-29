use super::*;
use mousedraw_workset::Context;

fn image(width:u32,height:u32)->Document{
    let mut d=Document::new(width,height,Depth::Sixteen).unwrap();
    d.paper=None;
    for y in 0..height{
        for x in 0..width{d.active_mut().pixels.row_mut(x,y,width)[0]=[12345,45678,1111,FULL];}
    }
    d
}
fn exercise(f:impl FnOnce(&mut Work<'_>)){
    let c=Context::standalone();
    f(&mut Work::new(&c,64<<20));
}

#[test]
fn anchored_dimensions_drag_and_zero_overlap(){
    exercise(|w|{
        let d=image(100,50);
        let setup=inspect(&d,w).unwrap();
        let mut q=setup.start();
        q.linked=true;q.dimension(false,75.,true);
        assert_eq!(q.target.reference(4),[50.,25.]);
        assert_eq!([q.target.w,q.target.h],[75.,37.5]);
        q.relative=true;q.drag(4,[16.,-8.],true,false,true);
        assert_eq!(q.coordinate(),[16.,0.]);
        q.drag(8,[10.,6.],false,true,false);
        assert_eq!(q.coordinate(),[16.,0.]);
        q.shift(200.,0.);
        assert!(q.check(&setup).is_err());
    });
}
#[test]
fn protected_band_keeps_width_and_field_is_monotone_in_both_axes(){
    exercise(|w|{
        let mut d=image(80,40);
        d.selection=Some(Selection::rectangle([80,40],[31,0],[49,40]));
        let setup=inspect(&d,w).unwrap();
        let mut q=setup.start();
        q.use_scope(&setup,Scope::Canvas).unwrap();
        q.guard.source=Guard::Selection;
        q.target.w=60.;q.target.h=34.;
        let (field,_)=energy::analyze(&d,&q,false,w,&mut |_|{}).unwrap();
        let left=field.target([31./80.,0.5])[0];
        let right=field.target([49./80.,0.5])[0];
        assert!((right-left)*60.>16.5);
        for y in [0.,0.13,0.5,0.88,1.]{
            let mut prev= -1.;
            for x in 0..=100{
                let p=[x as f64/100.,y];
                let t=field.target(p);
                let back=field.source(t);
                assert!(t[0]>prev);prev=t[0];
                assert!((back[0]-p[0]).abs()<1e-5&&(back[1]-p[1]).abs()<1e-5);
            }
        }
    });
}
#[test]
fn reduction_and_eraser_change_only_manual_protection(){
    exercise(|w|{
        let d=image(24,20);
        let setup=inspect(&d,w).unwrap();
        let mut q=setup.start();
        q.guard.source=Guard::Opacity;
        let mut mark=Mark{pen:Pen::Reduce,size:8.,opacity:1.,points:vec![Dot{point:[12.,10.],pressure:1.}]};
        q.guard.add(mark.clone()).unwrap();
        let p=preview(&d,&setup,&q,96,w).unwrap();
        let i=(10*24+12)*4;
        assert!(p.overlay[i]<p.overlay[i+2]);
        mark.pen=Pen::Erase;q.guard.add(mark).unwrap();
        let p=preview(&d,&setup,&q,96,w).unwrap();
        assert!(p.overlay[i]>p.overlay[i+2]);
        assert_eq!(p.overlay[i+3],255);
        assert_eq!(p.base,p.result);
    });
}
#[test]
fn nearest_moves_cross_page_content_once_and_preserves_low_bytes(){
    exercise(|w|{
        let mut d=image(EDGE+20,4);
        let setup=inspect(&d,w).unwrap();
        let mut q=setup.start();q.kernel=Kernel::Nearest;q.amount=0.;q.anchor=0;
        q.dimension(false,0.5*(EDGE+20)as f64,false);
        q.shift(EDGE as f64-10.,0.);
        apply(&mut d,&setup,&q,w,|_|{}).unwrap();
        let p=&d.active_layer().pixels;
        assert_eq!(p.pixel(EDGE-11,2),CLEAR);
        assert_eq!(p.pixel(EDGE+1,2),[12345,45678,1111,FULL]);
    });
}
#[test]
fn partial_scale_leaves_the_exterior_and_moves_the_selection(){
    exercise(|w|{
        let mut d=image(20,10);
        d.selection=Some(Selection::rectangle([20,10],[2,1],[10,9]));
        let setup=inspect(&d,w).unwrap();let mut q=setup.start();
        assert_eq!(q.scope,Scope::Selection);
        q.anchor=0;q.dimension(false,50.,true);q.amount=0.;
        apply(&mut d,&setup,&q,w,|_|{}).unwrap();
        assert_eq!(d.active_layer().pixels.pixel(8,3),CLEAR);
        assert_eq!(d.active_layer().pixels.pixel(12,3),[12345,45678,1111,FULL]);
        assert_eq!(d.selection.unwrap().bounds(),Some([2,1,6,9]));
    });
}
#[test]
fn copies_retain_original_plane_and_undoable_visibility(){
    exercise(|w|{
        let mut d=image(22,12);
        let untouched=d.active_layer().pixels.clone();
        d.active_mut().metadata.insert("mousedraw.crop.pixels".into(),"{}".into());
        let setup=inspect(&d,w).unwrap();let mut q=setup.start();q.shift(2.,0.);
        assert!(q.copy);q.copy=false;
        assert!(apply(&mut d,&setup,&q,w,|_|{}).is_err());
        q.copy=true;
        apply(&mut d,&setup,&q,w,|_|{}).unwrap();
        assert_eq!(d.layers.len(),2);
        assert!(d.layers[0].pixels.same(&untouched));
        assert!(!d.layers[0].visible&&d.layers[1].visible);
        assert_eq!(d.layers[1].pixels.pixel(0,3),CLEAR);
        assert!(d.layers[0].metadata.contains_key("mousedraw.crop.pixels"));
    });
}
#[test]
fn graph_mask_link_controls_where_the_16_bit_mask_moves(){
    for linked in [true,false]{
        exercise(|w|{
            let mut d=image(23,17);
            let mut s=Selection::new([23,17],0);s.row_mut(7,7)[0]=1031;
            s.install_mask(d.active_mut());
            let setup=inspect(&d,w).unwrap();
            let mut q=setup.start();q.shift(3.,0.);q.linked_masks=linked;
            apply(&mut d,&setup,&q,w,|_|{}).unwrap();
            let mask=d.active_layer().mask.as_ref().unwrap();
            assert_eq!(mask.pixel(if linked{10}else{7},7)[3],1031);
        });
    }
}
#[test]
fn protection_only_writes_a_named_full_precision_channel(){
    exercise(|w|{
        let mut d=image(24,16);
        let mut s=Selection::new([24,16],0);s.row_mut(3,3)[0]=32769;
        d.selection=Some(s);
        let setup=inspect(&d,w).unwrap();let mut q=setup.start();
        q.guard.source=Guard::Selection;q.save_channel=true;
        let untouched=d.active_layer().pixels.clone();
        apply(&mut d,&setup,&q,w,|_|{}).unwrap();
        let list=sel::channels(&d).unwrap();
        assert_eq!(list.len(),1);
        let r=sel::Reader::new(&d,sel::Source::Channel(list[0].plane)).unwrap();
        assert_eq!(r.sample([3,3])[3],32769);
        assert!(untouched.same(&d.active_layer().pixels));
    });
}
#[test]
fn eight_bit_output_is_quantized_and_bad_inputs_leave_source_intact(){
    exercise(|w|{
        let mut d=image(27,17);d.depth=Depth::Eight;
        let setup=inspect(&d,w).unwrap();let mut q=setup.start();q.target.w=18.5;
        let original=d.active_layer().pixels.clone();
        let c=Context::standalone();
        assert!(apply(&mut d,&setup,&q,&mut Work::new(&c,128),|_|{}).is_err());
        assert!(d.active_layer().pixels.same(&original));
        let valid=q.target;
        q.target.x=f64::NAN;
        assert!(apply(&mut d,&setup,&q,w,|_|{}).is_err());
        q.target=valid;
        apply(&mut d,&setup,&q,w,|_|{}).unwrap();
        assert!(d.active_layer().pixels.pixel(3,4).into_iter().all(|v|v%257==0));
    });
}
