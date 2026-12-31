use super::*;
use mousedraw_canvas::{Blend,Depth,Document,Editor,Selection,effect};
use mousedraw_workset::Context;
const BUDGET:usize=32<<20;
fn doc()->Document{
    let mut d=Document::new(259,3,Depth::Sixteen).unwrap();
    for x in [0,1,127,128,129,258]{
        d.active_mut().pixels.row_mut(x,1,259)[0]=[32100+x as u16,20067,60001,45789];
    }
    d
}
fn filter(code:u16)->Op{Op::Filter(definition(code).unwrap().defaults([2,4,6],[230,220,200]))}
fn execute(d:&mut Document,j:&Job){
    render(d,j,BUDGET,&Context::standalone()).unwrap().apply(d).unwrap()
}
#[test]
fn all_registered_recipes_have_a_word_precision_path(){
    let mut identifiers=std::collections::BTreeSet::new();
    for (n,def) in catalog().iter().enumerate(){
        assert_eq!(n+1,def.code as usize);
        assert!(identifiers.insert(def.key));
        assert_eq!(from_key(def.key).unwrap().code,def.code);
        let mut d=doc();
        let j=Job::single(&d,filter(def.code),Output::Replace,false).unwrap();
        execute(&mut d,&j);
        if def.code<=17{assert_eq!(d.active_layer().pixels.pixel(128,1)[3],45789)}
    }
    assert!(definition(0).is_none());
}
#[test]
fn invert_across_a_seam_is_reversible_to_the_last_bit(){
    let mut d=doc();
    let original=d.clone();
    for _ in 0..2{
        let j=Job::single(&d,filter(11),Output::Replace,false).unwrap();
        execute(&mut d,&j)
    }
    for x in 0..d.width{assert_eq!(original.active_layer().pixels.pixel(x,1),d.active_layer().pixels.pixel(x,1))}
}
#[test]
fn non_destructive_edit_freezes_coverage_and_reverts_with_one_history_record(){
    let mut d=doc();
    let mut s=Selection::new(d.dimensions(),0);
    s.row_mut(127,1)[0]=32768;s.row_mut(128,1)[0]=65535;
    d.selection=Some(s);
    let first=d.active_layer().pixels.clone();
    let mut e=Editor::new(d);
    let j=Job::single(e.doc(),filter(11),Output::Stack,false).unwrap();
    let p=render(e.doc(),&j,BUDGET,&Context::standalone()).unwrap();
    e.edit("反相",|d|p.apply(d)).unwrap();
    let l=e.doc().active_layer();
    assert!(effect::protected(l));
    assert_eq!(l.pixels.pixel(129,1),first.pixel(129,1));
    assert_eq!(l.pixels.pixel(128,1)[0],65535-32228);
    assert_eq!(l.pixels.pixel(127,1)[0],32768);
    assert_eq!(e.history().count(),1);
    e.edit("取消选区",|d|{d.selection=None;Ok(())}).unwrap();
    let mut s=Stack::read(e.doc(),1).unwrap().unwrap();
    assert!(s.base.same(&first));
    assert_eq!(s.steps[0].mask.as_ref().unwrap().value(127,1),32768);
    s.steps.clear();
    let result=render(e.doc(),&Job::stack(e.doc(),&s),BUDGET,&Context::standalone()).unwrap();
    e.edit("移除",|d|result.apply(d)).unwrap();
    assert!(e.doc().active_layer().pixels.same(&first));
    assert!(e.doc().planes.is_empty()&&!effect::protected(e.doc().active_layer()));
}
#[test]
fn source_edit_and_bake_have_different_ownership(){
    let mut d=doc();
    let j=Job::single(&d,filter(11),Output::Stack,false).unwrap();
    execute(&mut d,&j);
    edit_source(&mut d).unwrap();
    d.active_mut().pixels.row_mut(128,1,259)[0]=[6,4,2,65535];
    let s=Stack::read(&d,1).unwrap().unwrap();
    let update=Job::stack(&d,&s);execute(&mut d,&update);
    assert_eq!(d.active_layer().pixels.pixel(128,1)[0],65529);
    bake(&mut d).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(128,1)[0],65529);
    assert!(d.planes.is_empty()&&!effect::protected(d.active_layer()))
}
#[test]
fn mask_output_never_changes_layer_rgb(){
    let mut d=doc();
    let first=d.active_layer().pixels.clone();
    d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=57081;
    d.edit_mask=true;
    assert!(Job::single(&d,filter(11),Output::Stack,false).is_err());
    let j=Job::single(&d,filter(11),Output::Replace,false).unwrap();
    execute(&mut d,&j);
    assert!(d.active_layer().pixels.same(&first));
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(258,2)[3],65535-57081);
}
#[test]
fn invalid_inputs_never_reach_render(){
    let d=doc();
    let mut op=definition(6).unwrap().defaults([0;3],[0;3]);
    op.values[0]=f64::NAN;
    assert!(Job::single(&d,Op::Filter(op),Output::Replace,false).is_err());
    let mut j=Job::single(&d,filter(2),Output::Stack,false).unwrap();
    assert!(render(&d,&j,256,&Context::standalone()).is_err());
    j.steps.resize(STEPS+1,j.steps[0].clone());assert!(j.validate(&d).is_err());
}
#[test]
fn preview_rejects_changed_input_and_respects_associated_alpha(){
    let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(0,0,2).copy_from_slice(&[[65535,0,0,65535],[0,65535,65535,0]]);
    let j=Job::single(&d,filter(11),Output::Stack,false).unwrap();
    let ctx=Context::standalone();
    let mut session=Preview::build(&d,&j,1,BUDGET,&ctx).unwrap();
    let p=session.render(&j,0,&ctx).unwrap();
    assert_eq!(p.before,vec![[255,0,0,128]]);
    assert_eq!(p.after,vec![[0,255,255,128]]);
    d.active_mut().pixels.row_mut(0,0,2)[0][0]=1;
    assert!(!session.accepts(&Job::single(&d,filter(11),Output::Stack,false).unwrap()))
}
#[test]
fn alpha_mix_and_step_visibility(){
    let mut d=doc();
    let before=d.active_layer().pixels.clone();
    let mut j=Job::single(&d,filter(7),Output::Stack,false).unwrap();
    j.steps[0].enabled=false;execute(&mut d,&j);
    assert!(d.active_layer().pixels.same(&before));
    let p=[62000,12000,2131,20000];let q=[1,2,3,10000];
    let mixed=render::mix(p,q,32768,Blend::Screen,1,2,259);
    assert_eq!(mixed[3],15000);
    assert_eq!(render::mix(p,q,65535,Blend::Dissolve,1,1,259),q);
}
#[test]
fn legacy_stack_read_is_lossless_until_explicit_conversion(){
    let mut d=doc();let old=d.active_layer().pixels.clone();
    d.planes.insert("mds1.plane.3".into(),old.clone());
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),r#"{"filterBase":3,"filters":[{"id":"invert","values":[]}],"custom":22}"#.into());
    let s=Stack::read(&d,1).unwrap().unwrap();
    assert!(s.base.same(&old));
    assert!(d.planes.contains_key("mds1.plane.3"));
    let j=Job::stack(&d,&s);execute(&mut d,&j);
    let value:serde_json::Value=serde_json::from_str(&d.active_layer().metadata[effect::OLD_ROW]).unwrap();
    assert_eq!(value["custom"],22);
    assert!(!d.planes.contains_key("mds1.plane.3"));
    assert!(d.planes.contains_key(&effect::source_key(1)))
}
#[test]
fn gaussian_respects_alpha_and_is_symmetric_at_processing_group_seam(){
    let mut d=Document::new(1025,1,Depth::Sixteen).unwrap();
    let t=&mut d.active_mut().pixels;
    t.row_mut(511,0,1025)[0]=[1,65535,65535,0];
    t.row_mut(512,0,1025)[0]=[65535,33212,1,65535];
    let j=Job::single(&d,filter(18),Output::Replace,false).unwrap();
    execute(&mut d,&j);
    let t=&d.active_layer().pixels;
    for dx in 1..=13{
        let a=t.pixel(512-dx,0);
        assert_eq!(a,t.pixel(512+dx,0));assert!(a[3]>0);
        assert_eq!(&a[..3],&[65535,33212,1]);
    }
    assert_eq!(t.pixel(470,0),[0;4]);
}
#[test]
fn box_blur_matches_direct_weighted_reference_at_every_tile_edge(){
    let mut d=Document::new(273,3,Depth::Sixteen).unwrap();
    for y in 0..3{for x in 0..273{
        let k=13*x+211*y;
        d.active_mut().pixels.row_mut(x,y,273)[0]=[(k*7) as u16,(k*3) as u16,1027,(1+k*11) as u16];
    }}
    let src=d.active_layer().pixels.clone();
    let mut r=definition(19).unwrap().defaults([0;3],[0;3]);r.values[0]=2.;
    let j=Job::single(&d,Op::Filter(r),Output::Replace,false).unwrap();execute(&mut d,&j);
    for y in 0..3_i32{for x in [0_i32,1,126,127,128,129,255,256,271,272]{
        let mut sum=[0u64;4];
        for dy in -2..=2{for dx in -2..=2{
            let q=src.pixel((x+dx).clamp(0,272) as u32,(y+dy).clamp(0,2) as u32);
            for i in 0..3{sum[i]+=u64::from(q[i])*u64::from(q[3])}sum[3]+=u64::from(q[3])
        }}
        let expected=std::array::from_fn(|i|if i==3{((sum[3]+12)/25) as u16}else{((sum[i]+sum[3]/2)/sum[3]) as u16});
        assert_eq!(d.active_layer().pixels.pixel(x as u32,y as u32),expected)
    }}
}
#[test]
fn identity_warps_keep_invisible_rgb_and_fractional_alpha(){
    let mut d=doc();
    d.active_mut().pixels.row_mut(81,1,259)[0]=[87,11,12,0];
    let old=d.active_layer().pixels.clone();
    for k in [44,45,46,47,48]{
        let mut r=definition(k).unwrap().defaults([0;3],[0;3]);r.values[0]=0.;
        if k==48{r.values[1]=0.}
        let j=Job::single(&d,Op::Filter(r),Output::Replace,false).unwrap();execute(&mut d,&j);
        for x in 0..259{assert_eq!(old.pixel(x,1),d.active_layer().pixels.pixel(x,1))}
    }
}
#[test]
fn all_spatial_defaults_are_constant_on_uniform_color_when_required(){
    for code in [18,19,20,21,22,23,24,25,27,28,29,34,44,45,46,47,48,49]{
        let mut d=Document::new(3,1,Depth::Sixteen).unwrap();
        let value=[62344,2072,117,21915];d.active_mut().pixels.row_mut(0,0,3).fill(value);
        let j=Job::single(&d,filter(code),Output::Replace,false).unwrap();execute(&mut d,&j);
        assert_eq!(d.active_layer().pixels.pixel(1,0),value,"filter {code}")
    }
}
#[test]
fn custom_matrix_identity_and_shadow_preserve_low_alpha(){
    let mut d=doc();
    let original=d.active_layer().pixels.clone();
    let mut op=definition(89).unwrap().defaults([0;3],[0;3]);op.values.fill(0.);op.values[4]=1.;
    let j=Job::single(&d,Op::Filter(op),Output::Replace,false).unwrap();execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(127,1),original.pixel(127,1));
    let mut d=Document::new(258,4,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(127,2,258)[0]=[1,3,9,15];
    let mut op=definition(91).unwrap().defaults([170,20,12],[255;3]);
    op.values=vec![1.,0.,0.1,100.];
    let j=Job::single(&d,Op::Filter(op),Output::Replace,false).unwrap();execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(128,2),[43690,5140,3084,15]);
    assert_eq!(d.active_layer().pixels.pixel(127,2),[0;4]);
}
#[test]
fn aperture_and_deformation_keep_uniform_straight_pixels(){
    for k in [50,51,52,53,54,56,63,64,82,88,98,99]{
        let mut d=Document::new(4,3,Depth::Sixteen).unwrap();
        let value=[1,253,4209,30015];for y in 0..3{d.active_mut().pixels.row_mut(0,y,4).fill(value)}
        let j=Job::single(&d,filter(k),Output::Replace,false).unwrap();execute(&mut d,&j);
        assert_eq!(d.active_layer().pixels.pixel(1,1),value,"F{k:03}");
    }
}
#[test]
fn style_expansion_uses_associated_channels_and_independent_radii(){
    let mut d=Document::new(259,6,Depth::Sixteen).unwrap();
    let value=[1,253,4209,30015];d.active_mut().pixels.row_mut(127,3,259)[0]=value;
    d.active_mut().pixels.row_mut(128,3,259)[0]=[65535,65535,65535,0];
    let mut r=definition(98).unwrap().defaults([0;3],[0;3]);r.values=vec![2.,0.];
    let j=Job::single(&d,Op::Filter(r),Output::Replace,false).unwrap();execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(129,3),value);
    assert_eq!(d.active_layer().pixels.pixel(128,2),[0;4])
}
#[test]
fn stylization_mattes_and_identity_transforms(){
    for code in [100,103,109,112,116,117,120,121,122,123,124,125]{
        let mut d=doc();
        d.active_mut().pixels.row_mut(127,1,259)[0]=[6210,27401,9,1];
        let j=Job::single(&d,filter(code),Output::Replace,false).unwrap();execute(&mut d,&j);
        assert_eq!(d.active_layer().pixels.pixel(127,1)[3],1,"F{code}");
        assert_eq!(d.active_layer().pixels.pixel(126,1)[3],0,"F{code}");
    }
    for code in [118,127,128,130]{
        let mut d=doc();let original=d.active_layer().pixels.clone();
        let mut r=definition(code).unwrap().defaults([0;3],[0;3]);
        r.values[if code==118{2}else{0}]=0.;
        let j=Job::single(&d,Op::Filter(r),Output::Replace,false).unwrap();execute(&mut d,&j);
        for x in 0..259{assert_eq!(d.active_layer().pixels.pixel(x,1),original.pixel(x,1),"F{code}")}
    }
}
#[test]
fn cells_use_original_document_origin_and_premultiplication(){
    let mut d=Document::new(130,1,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(127,0,130)[0]=[1001,1,201,101];
    d.active_mut().pixels.row_mut(128,0,130)[0]=[2001,3,101,303];
    let mut r=definition(122).unwrap().defaults([0;3],[0;3]);r.values[0]=10.;
    let j=Job::single(&d,Op::Filter(r),Output::Replace,false).unwrap();execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(127,0),[1751,3,126,101]);
    assert_eq!(d.active_layer().pixels.pixel(128,0),[1751,3,126,303]);
    assert_eq!(d.active_layer().pixels.pixel(129,0),[0;4]);
}
#[test]
fn edge_detectors_ignore_invisible_color_on_a_constant_surface(){
    for code in 134..=139{
        let mut d=Document::new(130,5,Depth::Sixteen).unwrap();
        for y in 0..5{
            d.active_mut().pixels.row_mut(0,y,130).fill([15274,30002,11337,26492]);
            d.active_mut().pixels.row_mut(127,y,130)[0]=[15274,30002,11337,1];
            d.active_mut().pixels.row_mut(128,y,130)[0]=[0,65535,0,0];
            d.active_mut().pixels.row_mut(129,y,130)[0]=[15274,30002,11337,63000]
        }
        let j=Job::single(&d,filter(code),Output::Replace,false).unwrap();execute(&mut d,&j);
        assert_eq!(d.active_layer().pixels.pixel(127,2),[0,0,0,1],"F{code}");
        assert_eq!(d.active_layer().pixels.pixel(128,2),[0,65535,0,0],"F{code}");
        assert_eq!(d.active_layer().pixels.pixel(129,2),[0,0,0,63000],"F{code}");
    }
}
#[test]
fn recursive_guides_reset_on_gaps_and_preserve_single_channel_bits(){
    for code in [150,151]{
        let mut d=Document::new(131,1,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0,0,131).fill([31001,21997,42799,49121]);
        d.active_mut().pixels.row_mut(128,0,131)[0]=[31001,21997,42799,49121];
        d.active_mut().pixels.row_mut(129,0,131)[0]=[4670,0,65535,0];
        d.active_mut().pixels.row_mut(130,0,131)[0]=[31038,21876,42700,1];
        let j=Job::single(&d,filter(code),Output::Replace,false).unwrap();execute(&mut d,&j);
        assert_eq!(d.active_layer().pixels.pixel(128,0),[31001,21997,42799,49121]);
        assert_eq!(d.active_layer().pixels.pixel(129,0),[4670,0,65535,0]);
        assert_eq!(d.active_layer().pixels.pixel(130,0),[31038,21876,42700,1]);
    }
}
#[test]
fn crosstile_thinning_does_not_break_a_straight_line(){
    let mut d=Document::new(260,9,Depth::Sixteen).unwrap();
    for y in 0..9{
        let c=if (3..=5).contains(&y){[21,31,39,4679]}else{[65535,65535,65535,4679]};
        for x in [0,128,256]{d.active_mut().pixels.row_mut(x,y,260).fill(c)}
    }
    let j=Job::single(&d,filter(161),Output::Replace,false).unwrap();execute(&mut d,&j);
    for x in [126,127,128,129,255,256]{
        let n=(0..9).filter(|&y|d.active_layer().pixels.pixel(x,y)==[0,0,0,4679]).count();
        assert_eq!(n,1,"column {x}")
    }
}
#[test]
fn color_families_use_all_word_bits(){
    let mut d=Document::new(260,1,Depth::Sixteen).unwrap();
    for (x,v) in [(127,1000),(128,1001),(129,1002)]{
        d.active_mut().pixels.row_mut(x,0,260)[0]=[v,v,v,4127];
    }
    let j=Job::single(&d,filter(182),Output::Replace,false).unwrap();execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(127,0),[0,0,0,4127]);
    assert_eq!(d.active_layer().pixels.pixel(128,0),[32768,32768,32768,4127]);
    assert_eq!(d.active_layer().pixels.pixel(129,0),[65535,65535,65535,4127]);
}
#[test]
fn camera_effects_preserve_transparency_and_flat_retinex_is_identity(){
    for code in 162..=190{
        let mut d=Document::new(130,1,Depth::Sixteen).unwrap();
        let p=[15275,29007,12398,13907];
        d.active_mut().pixels.row_mut(127,0,130)[0]=p;
        d.active_mut().pixels.row_mut(128,0,130)[0]=[0,65535,0,0];
        let j=Job::single(&d,filter(code),Output::Replace,false).unwrap();execute(&mut d,&j);
        let c=d.active_layer().pixels.pixel(127,0);
        assert_eq!(c[3],p[3],"F{code}");
        assert_eq!(d.active_layer().pixels.pixel(128,0),[0,65535,0,0],"F{code}");
        if code==186{assert_eq!(c,p)}
    }
}
#[test]
fn gallery_covers_six_modes_and_preserves_flat_linear_channels(){
    for code in 348..=353{
        let mut d=Document::new(13,5,Depth::Sixteen).unwrap();
        let p=[39,577,49321,19322];
        for y in 0..5{d.active_mut().pixels.row_mut(0,y,13).fill(p)}
        let g=Gallery::new(Mode::command(code).unwrap(),d.dimensions());
        let j=Job::single(&d,Op::Gallery(g.into()),Output::Replace,false).unwrap();
        execute(&mut d,&j);
        for x in 0..13{assert_eq!(d.active_layer().pixels.pixel(x,2),p,"C{code} column {x}")}
    }
}
#[test]
fn depth_snapshot_roundtrips_and_is_independent_of_the_document_selection(){
    let mut d=doc();
    let mut g=Gallery::new(Mode::Lens,d.dimensions());
    g.lens.depth=LensSource::Selection;g.lens.focus=255.;
    let mut job=Job::single(&d,Op::Gallery(g.into()),Output::Stack,false).unwrap();
    let ctx=Context::standalone();
    assert!(render(&d,&job,BUDGET,&ctx).is_err());
    job.steps[0].depth=Some(Mask::Coverage(Selection::new(d.dimensions(),65535)));
    let prior=d.active_layer().pixels.clone();
    execute(&mut d,&job);
    let data=Stack::read(&d,d.active).unwrap().unwrap();
    assert_eq!(job.steps[0].op,data.steps[0].op);
    d.selection=Some(Selection::new(d.dimensions(),0));
    assert_eq!(data.steps[0].depth.as_ref().unwrap().value(127,1),65535);
    assert_eq!(d.active_layer().pixels.pixel(127,1),prior.pixel(127,1));
    let map=gallery_map(&data.steps[0],d.dimensions(),false,&ctx).unwrap();
    assert_eq!(map.pixel(127,1)[3],0)
}
#[test]
fn field_interpolation_and_independent_paths_are_bounded(){
    let mut g=Gallery::new(Mode::Field,[259,3]);
    g.field[0].x=0.5/259.;g.field[0].radius=0.;
    g.field.push(Pin::at(Mode::Field,[258.5/259.,0.5]));
    let s=Step::new(Op::Gallery(g.clone().into()),None);
    let field=gallery_map(&s,[259,3],false,&Context::standalone()).unwrap();
    assert_eq!(field.pixel(0,1)[3],0);
    assert!(field.pixel(129,1)[3].abs_diff(32768)<=1);
    assert_eq!(field.pixel(258,1)[3],65535);
    g.path[0].points[0].bend=f64::NAN;assert!(g.validate().is_err());
    g.path[0].points=vec![MotionNode::default();MAX_NODES+1];assert!(g.validate().is_err());
    g.path.clear();g.field=vec![Pin::default();MAX_PINS+1];assert!(g.validate().is_err())
}
#[test]
fn lens_luma_is_alpha_weighted_at_word_precision(){
    let mut d=doc();
    d.active_mut().pixels.row_mut(127,1,259)[0]=[65535,65535,65535,157];
    d.active_mut().pixels.row_mut(128,1,259)[0]=[65535,65535,65535,0];
    let depth=Mask::Luma(d.active_layer().pixels.clone());
    assert_eq!(depth.value(127,1),157);
    assert_eq!(depth.value(128,1),0);
    assert_eq!(depth.tiles().pixel(127,1)[3],157)
}
#[test]
fn matting_crosses_tiles_without_stealing_color_from_an_isolated_stroke(){
    let mut d=Document::new(133,5,Depth::Sixteen).unwrap();
    let core=[1531,9023,1102,65535];let edge=[65535,60031,63551,43002];
    for y in 0..5{
        d.active_mut().pixels.row_mut(0,y,133).fill(core);
        d.active_mut().pixels.row_mut(128,y,133)[0]=edge;
    }
    d.active_mut().pixels.row_mut(130,2,133)[0]=edge;
    let j=Job::single(&d,Op::Matting(Matting::new(MatteMode::Defringe)),Output::Replace,false).unwrap();
    execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(128,2),[1531,9023,1102,43002]);
    assert_eq!(d.active_layer().pixels.pixel(130,2),edge)
}
#[test]
fn unmatte_respects_virtual_masks_selection_and_copy_visibility(){
    let mut d=Document::new(1,1,Depth::Sixteen).unwrap();
    let p=[12001,8002,3001,65535];
    d.active_mut().pixels.row_mut(0,0,1)[0]=p;
    d.active_mut().mask=Some(Default::default());
    d.active_mut().mask_default=32768;d.active_mut().opacity=49171;
    d.selection=Some(Selection::new([1,1],32768));
    let mut j=Job::single(&d,Op::Matting(Matting::new(MatteMode::Black)),Output::New,false).unwrap();
    j.steps[0].depth=Some(Mask::Plane(Default::default(),32768));
    execute(&mut d,&j);
    assert_eq!(d.layers.len(),2);
    assert!(!d.layers[0].visible&&d.active_layer().visible);
    assert_eq!(d.layers[0].pixels.pixel(0,0),p);
    assert_eq!(d.active_layer().mask_default,32768);
    assert_eq!(d.active_layer().opacity,49171);
    let result=d.active_layer().pixels.pixel(0,0);
    assert_eq!(result[3],65535);
    for i in 0..3{assert!(result[i].abs_diff((p[i] as f64*1.5).round() as u16)<=1)}
}
#[test]
fn solid_canvas_does_not_gain_an_artificial_exterior_fringe(){
    let mut d=Document::new(4,4,Depth::Sixteen).unwrap();
    for y in 0..4{for x in 0..4{d.active_mut().pixels.row_mut(x,y,4)[0]=[x as u16,y as u16,38917,65535]}}
    for mode in [MatteMode::Defringe,MatteMode::Black,MatteMode::White,MatteMode::Custom]{
        let j=Job::single(&d,Op::Matting(Matting::new(mode)),Output::New,false).unwrap();
        assert!(render(&d,&j,BUDGET,&Context::standalone()).is_err());
        assert_eq!(d.layers.len(),1)
    }
}
#[test]
fn development_keeps_linear_low_bits_and_persists_editable_masks(){
    let mut d=doc();
    for x in 127..=128{d.active_mut().pixels.row_mut(x,1,259)[0]=[1,37,301,37513]}
    let original=d.active_layer().pixels.clone();
    let raw=Job::single(&d,Op::Develop(Develop::default().into()),Output::Replace,false).unwrap();
    execute(&mut d,&raw);
    assert!(d.active_layer().pixels.same(&original));
    let mut v=Develop::default();
    let mut mask=LocalMask::new(0,LocalShape::Linear);
    mask.light.exposure=1.;
    mask.parts[0].x=128.5/259.;mask.parts[0].u=129.5/259.;
    mask.parts[0].y=0.5;mask.parts[0].v=0.5;
    v.masks.push(mask);
    let j=Job::single(&d,Op::Develop(v.into()),Output::Stack,false).unwrap();
    let ctx=Context::standalone();
    let mut preview=Preview::build(&d,&j,512,BUDGET,&ctx).unwrap();
    let overlay=preview.render_mask(&j,0,Some(0),&ctx).unwrap();
    let rendered=preview.render(&j,0,&ctx).unwrap();
    assert_ne!(overlay.after,rendered.after);
    execute(&mut d,&j);
    for x in 127..=128{assert_eq!(d.active_layer().pixels.pixel(x,1),[2,74,602,37513])}
    assert_eq!(d.active_layer().pixels.pixel(129,1),original.pixel(129,1));
    let reload=Stack::read(&d,d.active).unwrap().unwrap();
    assert_eq!(reload.steps[0].op,j.steps[0].op);
    assert!(reload.base.same(&original))
}
#[test]
fn painted_development_mask_flow_is_independent_of_event_rate(){
    let paint=|multiple:bool|{
        let mut d=Document::new(11,11,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0,5,11).fill([321,107,15,34009]);
        let mut v=Develop::default();
        let mut mask=LocalMask::new(0,LocalShape::Brush);
        let mid=[0.5,0.5,1.];
        let points=if multiple{vec![mid;64]}else{vec![mid]};
        mask.parts[0].strokes.push(LocalStroke{points:points.into(),flow:0.5,radius:0.2,..Default::default()});
        mask.light.exposure=1.;v.masks.push(mask);
        let j=Job::single(&d,Op::Develop(v.into()),Output::Replace,false).unwrap();
        execute(&mut d,&j);
        let p=d.active_layer().pixels.pixel(5,5);
        assert_eq!(p[3],34009);
        assert!(p[0].abs_diff(482)<=1);
        assert_eq!(d.active_layer().pixels.pixel(0,5),[321,107,15,34009]);
        p
    };
    assert_eq!(paint(false),paint(true))
}
#[test]
fn detail_filters_are_alpha_weighted_across_tile_boundaries(){
    let mut d=doc();
    let original=[37,301,13377,33421];
    for x in [127,128,129]{d.active_mut().pixels.row_mut(x,1,259)[0]=original}
    d.active_mut().pixels.row_mut(126,1,259)[0]=[65535,2,3,0];
    let mut v=Develop{sharpen:135.,noise:50.,chroma:25.,..Develop::default()};
    v.light.clarity=98.;v.light.texture=30.;
    let j=Job::single(&d,Op::Develop(v.into()),Output::Replace,false).unwrap();
    execute(&mut d,&j);
    assert_eq!(d.active_layer().pixels.pixel(126,1),[65535,2,3,0]);
    for x in [127,128,129]{assert_eq!(d.active_layer().pixels.pixel(x,1),original)}
}
#[test]
fn invalid_development_strokes_and_curves_are_rejected_before_render(){
    let mut d=Develop::default();
    d.curve.insert(1,[0.,0.2]);assert!(d.validate().is_err());
    d.curve[1]=[0.3,0.1];assert!(d.validate().is_ok());
    assert!(d.curve_samples(257).windows(2).all(|w|w[1]>=w[0]));
    d.masks.push(LocalMask::new(0,LocalShape::Brush));
    d.masks[0].parts[0].strokes.push(LocalStroke{points:vec![[0.1,0.1,f64::NAN]].into(),..Default::default()});
    assert!(d.validate().is_err())
}
#[test]
fn refreshing_locked_object_copies_is_atomic_and_keeps_the_active_layer(){
    let mut d=doc();
    let j=Job::single(&d,filter(11),Output::Stack,false).unwrap();
    execute(&mut d,&j);
    let id=d.active;
    d.active_mut().visible=false;
    d.active_mut().lock_pixels=true;
    d.active_mut().metadata.insert(effect::SMART.into(),"{}".into());
    let old=d.active_layer().pixels.clone();let source=d.planes[&effect::source_key(id)].clone();
    let other=d.next_id();d.layers.push(Layer::empty(other,"编辑层"));d.active=other;
    let mut next=Tiles::default();
    next.row_mut(1,1,259)[0]=[199,3987,371,65535];
    let ctx=Context::standalone();
    assert!(replace_base(&mut d,id,next.clone(),1,&ctx).is_err());
    assert!(d.planes[&effect::source_key(id)].same(&source)&&d.layer(id).unwrap().pixels.same(&old));
    replace_base(&mut d,id,next.clone(),BUDGET,&ctx).unwrap();
    let layer=d.layer(id).unwrap();
    assert!(layer.lock_pixels&&!layer.visible&&effect::smart(layer));
    assert_eq!(layer.pixels.pixel(1,1),[65336,61548,65164,65535]);
    assert!(d.planes[&effect::source_key(id)].same(&next));
    assert_eq!(d.active,other);
}

#[test]
fn focus_falloff_intersects_coverage_and_survives_editable_replay(){
    for code in [11,18]{
        let mut d=Document::new(67,41,Depth::Sixteen).unwrap();
        for y in 0..41{
            let span=d.active_mut().pixels.row_mut(0,y,67);
            for (x,p)in span.iter_mut().enumerate(){
                *p=if (x+y as usize)%2==0{[131,32001,1919,65535]}else{[42136,78,45021,65535]};
            }
        }
        let original=d.active_layer().pixels.clone();
        d.selection=Some(Selection::new([67,41],30100));
        let mut job=Job::single(&d,filter(code),Output::Stack,false).unwrap();
        let mut plain=d.clone();execute(&mut plain,&job);
        let focus=Focus{inner:0.20,outer:0.4,..Default::default()};
        job.steps[0].focus=Some(focus);
        execute(&mut d,&job);
        let origin=original.pixel(33,20);
        let result=d.active_layer().pixels.clone();
        assert_eq!(result.pixel(33,20),origin);
        assert_eq!(result.pixel(65,20),plain.active_layer().pixels.pixel(65,20));
        assert_ne!(result.pixel(65,20),original.pixel(65,20));
        assert_ne!(result.pixel(45,20),original.pixel(45,20));
        assert_ne!(result.pixel(45,20),plain.active_layer().pixels.pixel(45,20));
        let stack=Stack::read(&d,d.active).unwrap().unwrap();
        assert_eq!(stack.steps[0].focus,Some(focus));
        let replay=Job::stack(&d,&stack);
        execute(&mut d,&replay);
        for y in 0..41{for x in 0..67{
            assert_eq!(result.pixel(x,y),d.active_layer().pixels.pixel(x,y));
        }}
        job.steps[0].focus=Some(Focus{inner:7.,outer:1.,..focus});
        assert!(job.validate(&d).is_err());
    }
}

#[test]
fn registered_filters_return_identical_pixels_without_inflating_their_source() {
    let raw = doc();
    let mut packed = raw.clone();
    for (key, tile) in raw.active_layer().pixels.iter() {
        let page = std::sync::Arc::new(tile.compact_rows().unwrap());
        packed.active_mut().pixels.set(key,Some(page));
    }
    for def in catalog() {
        let apply = |mut image: Document| {
            let job = Job::single(&image,filter(def.code),Output::Replace,false).unwrap();
            execute(&mut image,&job);
            image
        };
        let a = apply(raw.clone());
        let b = apply(packed.clone());
        let expected = &a.active_layer().pixels;
        let actual = &b.active_layer().pixels;
        assert_eq!(actual.len(),expected.len(),"{}",def.key);
        for (key,tile) in expected.iter() {
            assert!(tile.same_pixels(actual.tile(key).unwrap()),"{} at {key:?}",def.key);
        }
        for (_,tile) in packed.active_layer().pixels.iter() {
            assert!(tile.contiguous_pixels().is_none(),"retained expansion in {}",def.key);
        }
    }
}
