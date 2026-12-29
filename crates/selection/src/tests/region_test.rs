use super::*;
use mousedraw_canvas::{Document,Depth};
#[test]
fn filled_runs_link_across_pages_and_split_at_one_pixel_barriers(){
    exercise(|w|{
        let mut candidate=Selection::new([32768,421],FULL);
        for y in 0..421{candidate.row_mut(128,y)[0]=0;}
        let left=connected(&candidate,&[[2,0]],None,false,w).unwrap();
        assert_eq!(left.bounds(),Some([0,0,128,421]));
        assert_eq!(left.value(127,128),FULL);
        let right=connected(&candidate,&[[32767,420]],None,false,w).unwrap();
        assert_eq!(right.value(0,0),0);
        assert_eq!(right.value(129,128),FULL);
        assert_eq!(right.base(),FULL);
        assert!(right.bytes()<=PAGE_BYTES*8);
    });
}
#[test]
fn diagonal_contact_is_optional_and_soft_alpha_is_retained(){
    exercise(|w|{
        let mut a=Selection::new([261,261],0);
        for x in 0..261{a.row_mut(x,x)[0]=419;}
        let one=connected(&a,&[[128,128]],None,false,w).unwrap();
        assert_eq!(one.bounds(),Some([128,128,129,129]));
        let all=connected(&a,&[[0,0]],None,true,w).unwrap();
        assert_eq!(all.value(260,260),419);
        let seed=Selection::rectangle([261;2],[127,127],[130,130]);
        let middle=connected(&a,&[],Some(&seed),false,w).unwrap();
        assert_eq!(middle.bounds(),Some([127,127,130,130]));
    });
}
#[test]
fn transparent_wand_and_exact_tolerance_do_not_join_separate_areas(){
    exercise(|w|{
        let mut d=Document::new(259,9,Depth::Sixteen).unwrap();
        let opt=Match{source:Source::Layer(d.active),tolerance:0.,..Default::default()};
        for y in 0..9{
            d.active_mut().pixels.row_mut(128,y,259)[0]=[1024,0,0,FULL];
        }
        d.active_mut().pixels.row_mut(127,3,259)[0]=[1025,0,0,FULL];
        let left=wand(&d,&[[3,5]],opt,w).unwrap();
        assert_eq!(left.value(126,3),FULL);
        assert_eq!(left.value(129,3),0);
        let line=wand(&d,&[[128,3]],opt,w).unwrap();
        assert_eq!(line.value(128,7),FULL);
        assert_eq!(line.value(127,3),0);
        assert_eq!(wand(&d,&[[128,3]],Match{tolerance:0.01,..opt},w).unwrap().value(127,3),FULL);
    });
}
#[test]
fn grow_and_similar_respect_disjoint_colors_and_old_partial_edges(){
    exercise(|w|{
        let mut d=Document::new(401,2,Depth::Sixteen).unwrap();
        let source=Source::Layer(d.active);
        for x in 0..400{
            d.active_mut().pixels.row_mut(x,0,401)[0]=[(x%128) as u16+1,552,13,FULL];
        }
        d.active_mut().pixels.row_mut(156,0,401)[0]=[0,552,13,FULL];
        let mut sel=Selection::rectangle(d.dimensions(),[0;2],[128,1]);
        sel.row_mut(67,0)[0]=44000;
        d.selection=Some(sel);
        let opt=Match{source,tolerance:0.,..Default::default()};
        let grown=similar(&d,opt,w).unwrap();
        let all=similar(&d,Match{contiguous:false,..opt},w).unwrap();
        assert_eq!(grown.value(155,0),FULL);
        assert_eq!(grown.value(157,0),0);
        assert_eq!(all.value(157,0),FULL);
        assert_eq!(all.value(156,0),0);
        assert_eq!(all.value(67,0),44000);
        assert_eq!(all.value(195,0),FULL);
    });
}
