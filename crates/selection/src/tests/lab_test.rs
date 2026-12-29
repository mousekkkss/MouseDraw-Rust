use super::*;
use mousedraw_canvas::{Depth,Document,Color};
use lab::{Analysis,Kind,Sample,Stroke,Pen};

fn image(w:u32,h:u32,f:impl Fn(u32,u32)->Color)->Document{
    let mut d=Document::new(w,h,Depth::Sixteen).unwrap();
    d.paper=None;
    for y in 0..h{for x in 0..w{d.active_mut().pixels.row_mut(x,y,w)[0]=f(x,y);}}
    d
}
#[test]
fn exact_fuzz_and_negative_samples_keep_single_word_precision(){
    exercise(|w|{
        let d=image(3,1,|x,_|[1200+x as u16,0,0,65535]);
        let mut a=Analysis::new(Kind::Range);
        a.source=Source::Layer(d.active);a.fuzz=0.;
        a.samples.push(Sample{point:[0.5,0.5],color:[1200,0,0,FULL],negative:false});
        a.samples.push(Sample{point:[1.5,0.5],color:[1201,0,0,FULL],negative:false});
        a.samples.push(Sample{point:[0.5,0.5],color:[1200,0,0,FULL],negative:true});
        let m=lab::analyze(&d,&a,w).unwrap();
        assert_eq!(m.bounds(),Some([1,0,2,1]));
        a.samples.clear();a.tone=lab::Tone::Red;
        a.fuzz=f32::NAN;
        assert!(lab::analyze(&d,&a,w).is_err());
    });
}
#[test]
fn sky_follows_upper_connected_clouds_but_not_blue_floor(){
    exercise(|w|{
        let d=image(40,40,|_,y|if y<12 || y>20{[8000,38000,62000,FULL]}else{[10000,10000,0,FULL]});
        let mut o=Analysis::new(Kind::Sky);
        o.radius=0.;o.horizon=1.;
        let sky=lab::analyze(&d,&o,w).unwrap();
        assert_eq!(sky.value(3,5),FULL);
        assert_eq!(sky.value(3,23),0);
        assert_eq!(sky.value(3,15),0);
    });
}
#[test]
fn subject_keeps_soft_alpha_and_distinguishes_a_high_contrast_center(){
    exercise(|w|{
        let transparent=image(58,45,|x,y|if (9..35).contains(&x)&&(6..31).contains(&y){[1000,2231,9223,37121]}else{[0;4]});
        let mut options=Analysis::new(Kind::Subject);
        options.radius=0.;
        let alpha=lab::analyze(&transparent,&options,w).unwrap();
        assert_eq!(alpha.value(12,11),37121);
        let scene=image(60,54,|x,y|if (14..42).contains(&x)&&(12..42).contains(&y){[55500,1000,200,FULL]}else{[FULL;4]});
        let obj=lab::analyze(&scene,&options,w).unwrap();
        assert!(obj.value(20,18)>60000);
        assert_eq!(obj.value(1,18),0);
        let blank=image(43,43,|_,_|[FULL;4]);
        assert_eq!(lab::analyze(&blank,&options,w).unwrap().bounds(),None);
    });
}
#[test]
fn detailed_focus_rejects_smooth_regions(){
    exercise(|w|{
        let d=image(64,22,|x,y|if x<25&&(x+y)%2==0{[0,0,0,FULL]}else{[FULL;4]});
        let mut o=Analysis::new(Kind::Focus);
        o.radius=0.;
        let m=lab::analyze(&d,&o,w).unwrap();
        assert!(m.value(12,11)>60000);
        assert_eq!(m.value(58,11),0);
    });
}
#[test]
fn objects_are_separate_sorted_and_speckle_filtered(){
    exercise(|w|{
        let d=image(270,50,|x,y|{
            if ((122..136).contains(&x)&&(4..32).contains(&y))||
                ((206..225).contains(&x)&&(20..45).contains(&y))||(x==1&&y==1){[0,1200,13000,41555]}else{[0;4]}
        });
        let opts=Analysis::new(Kind::Objects);
        let raw=lab::analyze(&d,&opts,w).unwrap();
        let found=objects(&raw,10,1,false,false,w).unwrap();
        assert_eq!(found.len(),2);
        assert_eq!(found[0].bounds,[122,4,136,32]);
        assert_eq!(found[0].mask.value(128,20),41555);
        assert_eq!(found[1].mask.value(128,20),0);
        assert_eq!(objects(&raw,10,1,false,true,w).unwrap()[0].bounds,[206,20,225,45]);
        let mut background=image(28,25,|x,y|if (8..16).contains(&x)&&(10..19).contains(&y){[0,0,0,FULL]}else{[FULL;4]});
        background.selection=Some(Selection::rectangle([28,25],[3,4],[21,21]));
        let enclosed=lab::enclosed(&background,Source::Merged,background.selection.as_ref(),4.,false,w).unwrap();
        assert_eq!(enclosed.bounds(),Some([8,10,16,19]));
    });
}
#[test]
fn manual_matte_edges_and_erase_are_confined_to_their_shape(){
    exercise(|w|{
        let mut d=image(260,24,|x,_|if x<128{[12000,0,0,FULL]}else{[63000,63000,63000,FULL]});
        d.selection=Some(Selection::rectangle([260,24],[0,0],[127,24]));
        let mut o=Analysis::new(Kind::Refine);o.radius=4.;
        o.strokes.push(Stroke{pen:Pen::Remove,points:vec![[27.,9.],[43.,9.]],diameter:12.,hardness:1.,opacity:1.});
        let m=lab::analyze(&d,&o,w).unwrap();
        assert_eq!(m.value(36,9),0);
        assert_eq!(m.value(78,5),FULL);
        assert!(m.value(127,4)>32000);
        assert_eq!(m.value(135,5),0);
        let isolated=lab::cutout(&d,&o,&m,true,w).unwrap();
        assert_eq!(isolated.pixel(36,9),[0;4]);
        assert_eq!(isolated.pixel(78,5),[12000,0,0,FULL]);
    });
}
