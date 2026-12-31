use super::*;
const HALF:Color=[51713,2157,913,32768];
const BLUE:Color=[11,22,57311,65535];
const CAP:usize=16<<20;

fn scene(w:u32,h:u32,points:&[(u32,u32,Color)])->Document{
    let mut d=Document::new(w,h,Depth::Sixteen).unwrap();
    for &(x,y,v) in points{d.active_mut().pixels.row_mut(x,y,w)[0]=v;}
    d
}
fn start(d:&Document,k:Kind)->(Source,Spec){
    let p=Source::read(d,&Context::standalone()).unwrap();
    let s=Spec::new(k,&p);
    (p,s)
}
fn pixel(d:&Document,x:u32,y:u32)->Color{d.active_layer().pixels.pixel(x,y)}
#[test]
fn radial_copies_do_not_feed_back_into_earlier_turns_and_undo_in_one_step(){
    let d=scene(11,11,&[(9,5,HALF)]);
    let token=d.active_layer().pixels.token();
    let (p,mut s)=start(&d,Kind::Symmetry);
    s.planes=4;
    let ctx=Context::standalone();
    let mut editor=mousedraw_canvas::Editor::new(d);
    editor.edit("对称",|d|{assert!(apply(d,&p,&s,CAP,&ctx)?);Ok(())}).unwrap();
    for (x,y) in [(9,5),(5,9),(1,5),(5,1)]{assert_eq!(pixel(editor.doc(),x,y),HALF);}
    assert!(editor.undo());
    assert!(token.matches(&editor.doc().active_layer().pixels));
    assert_eq!(pixel(editor.doc(),5,9),CLEAR);
    assert!(!editor.undo());
}
#[test]
fn reflection_respects_shifted_axis_and_a_single_soft_selection(){
    let mut d=scene(17,17,&[(1,4,BLUE)]);
    let (p,mut s)=start(&d,Kind::Symmetry);
    s.center=[3.,7.];s.planes=1;s.reflect=true;
    d.selection=Some(Selection::new(d.dimensions(),32768));
    assert!(apply(&mut d,&p,&s,CAP,&Context::standalone()).unwrap());
    assert_eq!(pixel(&d,1,4),BLUE);
    assert_eq!(pixel(&d,1,9),[11,22,57311,32768]);
    assert_eq!(pixel(&d,4,4),CLEAR);
}
#[test]
fn subquantum_soft_selection_keeps_hidden_colour_and_the_original_page(){
    let ctx=Context::standalone();
    for (depth,alpha) in [(Depth::Eight,257),(Depth::Sixteen,1)]{
        let tint=[65535,0,0,alpha];
        let hidden=[0,65535,0,0];
        let mut d=scene(17,17,&[(1,4,tint),(1,9,hidden)]);
        d.depth=depth;
        let (original,mut spec)=start(&d,Kind::Symmetry);
        spec.center=[3.,7.];spec.planes=1;spec.reflect=true;
        d.selection=Some(Selection::new(d.dimensions(),alpha));
        assert!(!apply(&mut d,&original,&spec,CAP,&ctx).unwrap());
        assert!(original.matches(&d));
        assert_eq!(pixel(&d,1,9),hidden);
        d.selection=None;
        assert!(apply(&mut d,&original,&spec,CAP,&ctx).unwrap());
        assert_eq!(pixel(&d,1,9),tint);
    }
}
#[test]
fn path_sampling_uses_distance_and_preserves_transparency_at_fractional_centres(){
    let path=[[1.,1.],[1.,1.],[1.,2.],[1.,7.],[5.,7.]];
    assert_eq!(paths(&path,3).unwrap(),vec![[1.,1.],[1.,6.],[5.,7.]]);
    let mut d=scene(22,17,&[(3,5,BLUE),(4,5,[65535,0,0,0])]);
    let (p,mut s)=start(&d,Kind::Path);
    s.path=vec![[11.,5.5],[15.,5.5]];s.copies=1;
    apply(&mut d,&p,&s,CAP,&Context::standalone()).unwrap();
    for x in [12,13]{assert_eq!(pixel(&d,x,5),[11,22,57311,32768]);}
    assert_eq!(pixel(&d,4,5),[65535,0,0,0]);
}
#[test]
fn stitch_is_bounded_and_mirrors_negative_as_well_as_positive_steps(){
    let mut d=scene(24,19,&[(8,6,HALF),(9,6,BLUE)]);
    let (p,mut s)=start(&d,Kind::Stitch);
    s.rectangle=Some([4,3,16,12]);s.spacing=[4,3];s.mirror[0]=true;
    let ctx=Context::standalone();
    let draft=preview(&d,&p,&s,64,CAP,&ctx).unwrap();
    assert_eq!(draft.pixels.pixel(8,6),CLEAR);
    assert!(apply(&mut d,&p,&s,CAP,&ctx).unwrap());
    for (x,y) in [(4,6),(12,9),(4,3)]{
        assert_eq!(pixel(&d,x,y),BLUE);
        assert_eq!(pixel(&d,x+1,y),HALF);
    }
    assert_eq!(pixel(&d,8,6),HALF);
    assert_eq!(pixel(&d,8,12),CLEAR);
    assert_eq!(pixel(&d,16,6),CLEAR);
}
#[test]
fn smaller_stitch_steps_accumulate_visible_copies_exactly_once(){
    let mut d=scene(12,9,&[(4,4,HALF),(5,4,HALF)]);
    let (p,mut s)=start(&d,Kind::Stitch);
    s.rectangle=Some([0,4,12,5]);s.spacing=[1,1];
    apply(&mut d,&p,&s,CAP,&Context::standalone()).unwrap();
    for x in 0..12{assert_eq!(pixel(&d,x,4),blend(HALF,HALF,FULL,Blend::Normal));}
}
#[test]
fn saved_alternating_unit_matches_the_unbounded_repeat_including_odd_sizes(){
    let mut d=scene(33,22,&[]);
    for y in 5..8{for x in 7..12{
        d.active_mut().pixels.row_mut(x,y,33)[0]=[x as u16*89,y as u16,511,65535];
    }}
    let (p,mut s)=start(&d,Kind::Tile);
    s.mirror=[true,true];s.skew=[true,true];
    let ctx=Context::standalone();
    let token=d.active_layer().pixels.token();
    let patch=unit(&d,&p,&s,CAP,&ctx).unwrap();
    assert!(token.matches(&d.active_layer().pixels));
    assert_eq!(patch.size,[10,6]);
    apply(&mut d,&p,&s,CAP,&ctx).unwrap();
    for y in 0..22{for x in 0..33{
        assert_eq!(pixel(&d,x,y),patch.pixels.pixel((x+3)%10,(y+1)%6));
    }}
}
#[test]
fn stale_and_protected_layers_are_never_modified(){
    let ctx=Context::standalone();
    let mut d=scene(280,193,&[(1,1,BLUE)]);
    let (p,s)=start(&d,Kind::Tile);
    let token=d.active_layer().pixels.token();
    assert!(apply(&mut d,&p,&s,tiles::BYTES*2,&ctx).is_err());
    assert!(token.matches(&d.active_layer().pixels));
    d.active_mut().alpha_lock=true;
    assert!(!apply(&mut d,&p,&s,CAP,&ctx).unwrap());
    d.active_mut().lock_pixels=true;
    assert!(apply(&mut d,&p,&s,CAP,&ctx).is_err());
    d.active_mut().lock_pixels=false;
    d.active_mut().pixels.row_mut(1,1,280)[0]=HALF;
    assert!(apply(&mut d,&p,&s,CAP,&ctx).is_err());
}
#[test]
fn mid_operation_budget_failure_is_atomic_and_eight_bit_is_quantized_only_on_publish(){
    let mut d=scene(276,64,&[(2,4,HALF)]);
    let ctx=Context::standalone();
    let (p,s)=start(&d,Kind::Tile);
    let token=d.active_layer().pixels.token();
    assert!(apply(&mut d,&p,&s,tiles::BYTES*3,&ctx).is_err());
    assert!(token.matches(&d.active_layer().pixels));
    d.depth=Depth::Eight;
    assert!(apply(&mut d,&p,&s,CAP,&ctx).unwrap());
    assert_eq!(pixel(&d,275,63),rgba16(rgba8(HALF)));
    assert_eq!(pixel(&d,2,4),HALF);
}

#[test]
fn sparse_repeats_read_indexed_source_and_leave_no_flat_copy() {
    let mut d = scene(259,259,&[(230,129,HALF)]);
    let page = Arc::new(d.active_layer().pixels.tile([1,1]).unwrap().compact_rows().unwrap());
    d.active_mut().pixels.set([1,1],Some(page.clone()));
    let (source,mut options) = start(&d,Kind::Symmetry);
    options.planes = 4;
    assert!(apply(&mut d,&source,&options,CAP,&Context::standalone()).unwrap());
    for (x,y) in [(230,129),(129,230),(28,129),(129,28)] {
        assert_eq!(pixel(&d,x,y),HALF);
    }
    assert!(page.contiguous_pixels().is_none());
}
