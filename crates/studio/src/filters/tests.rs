use super::*;
use mousedraw_canvas::Selection;
fn desk()->Desk{
    let mut d=Desk::new(std::path::PathBuf::new(),false,None);
    d.gallery.open=false;
    d.editor.edit("样本",|doc|{
        doc.active_mut().pixels.row_mut(128,3,1920)[0]=[34112,13005,7,65001];Ok(())
    }).unwrap();
    d
}
#[test]
fn stale_guard_tracks_selection_tab_layer_and_revision(){
    let mut d=desk();
    let original=Origin::capture(&d);
    d.projects.current.key+=1;assert!(!original.matches(&d));
    d.projects.current.key-=1;assert!(original.matches(&d));
    d.editor.edit("选区",|doc|{doc.selection=Some(Selection::new(doc.dimensions(),32768));Ok(())}).unwrap();
    assert!(!original.matches(&d));
    let updated=Origin::capture(&d);
    d.editor.add_layer().unwrap();
    assert!(!updated.matches(&d));
}
#[test]
fn cancelling_a_draft_does_not_touch_pixels_or_history(){
    let mut d=desk();
    let rev=d.editor.revision();
    let pixels=d.editor.doc().active_layer().pixels.clone();
    assert!(d.filter_command(319));
    let p=d.filters.panel.as_mut().unwrap();
    assert_eq!(p.output,Output::Stack);
    p.step.op=Op::Filter(fx::definition(11).unwrap().defaults([0;3],[255;3]));
    assert!(d.cancel_filter());
    assert!(!d.filters.modal());
    assert!(pixels.same(&d.editor.doc().active_layer().pixels));
    assert_eq!(d.editor.revision(),rev);
}
#[test]
fn proof_matches_the_final_snapshot_when_not_reduced(){
    let d=desk();
    let mut p=Session::new(&d,Page::Browser).unwrap();
    p.step.op=Op::Filter(fx::definition(11).unwrap().defaults(d.color,d.background));
    let (j,n)=p.job(d.editor.doc()).unwrap();
    assert_eq!(n,0);assert_eq!(j.steps.len(),1);
    let mut compact=Document::new(129,4,mousedraw_canvas::Depth::Sixteen).unwrap();
    compact.active_mut().pixels=j.source.clone();
    let ctx=mousedraw_workset::Context::standalone();
    let budget=32<<20;
    let mut preview=fx::Preview::build(&compact,&j,640,budget,&ctx).unwrap();
    let proof=preview.render(&j,0,&ctx).unwrap();
    fx::render(&compact,&j,budget,&ctx).unwrap().apply(&mut compact).unwrap();
    assert_eq!(proof.after[3*129+128],mousedraw_canvas::rgba8(compact.active_layer().pixels.pixel(128,3)));
}
#[test]
fn adjustment_commands_open_real_models_and_cancel_cleanly(){
    let mut d=desk();
    for code in (78..=95).chain([112]){
        assert!(d.filter_command(code));assert!(d.filters.modal());
        assert!(d.filters.adjust.is_some());
        assert!(d.cancel_filter());assert!(!d.filters.modal());
    }
    assert!(!d.filter_file(&crate::Event::OpenCancelled));
}
#[test]
fn curve_layer_edits_respect_existing_identity(){
    let mut d=desk();
    d.editor.edit("样本调整层",|doc|{
        let mut l=mousedraw_canvas::Layer::empty(2,"曲线");
        effect::set_adjustment(&mut l,&mousedraw_tone::Adjustment::new(79,[0;3],[255;3])?)?;
        l.mask=Some(Default::default());l.mask_default=65535;
        doc.layers.push(l);doc.active=2;Ok(())
    }).unwrap();
    let original=d.editor.revision();
    assert!(d.edit_adjustment());
    assert!(d.cancel_filter());assert_eq!(d.editor.revision(),original)
}
