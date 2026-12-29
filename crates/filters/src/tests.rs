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
