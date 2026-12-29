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
#[test]
fn gallery_commands_retain_their_layer_target_and_close_without_history(){
    let mut d=desk();let revision=d.editor.revision();
    for command in 348..=353{
        assert!(d.filter_command(command));
        let s=d.filters.panel.as_ref().unwrap();
        let Op::Gallery(g)=&s.step.op else{panic!("missing gallery")};
        assert_eq!(Some(g.mode),fx::Mode::command(command));
        assert!(s.job(d.editor.doc()).is_ok());
        assert!(d.cancel_filter());
    }
    assert_eq!(d.editor.revision(),revision)
}
#[test]
fn destructive_and_editable_jobs_use_the_same_draft_step(){
    let d=desk();let mut session=Session::new(&d,Page::Browser).unwrap();
    let mut gallery=fx::Gallery::new(fx::Mode::Lens,d.editor.doc().dimensions());
    gallery.lens.depth=fx::LensSource::Alpha;
    session.step.op=Op::Gallery(gallery.into());
    session.step.depth=Some(Mask::Plane(d.editor.doc().active_layer().pixels.clone(),0));
    session.step.blend=Blend::Screen;
    session.step.opacity=13601;
    for output in [Output::Replace,Output::New,Output::Stack]{
        session.output=output;
        let (job,at)=session.job(d.editor.doc()).unwrap();
        assert_eq!(job.steps[at].blend,Blend::Screen);
        assert_eq!(job.steps[at].opacity,13601);
        assert!(job.steps[at].depth.is_some())
    }
}
#[test]
fn matting_opens_on_the_original_pixels_even_while_editing_mask(){
    let mut d=desk();
    d.editor.edit("样本蒙版",|doc|{
        doc.active_mut().mask=Some(Default::default());
        doc.active_mut().mask_default=65535;
        doc.edit_mask=true;Ok(())
    }).unwrap();
    for k in 147..=150{
        assert!(d.filter_command(k));
        let panel=d.filters.panel.as_ref().unwrap();
        let (job,_)=panel.job(d.editor.doc()).unwrap();
        assert!(matches!(job.steps[0].op,Op::Matting(_)));
        assert_eq!(job.output,Output::New);
        assert!(!job.target_mask);
        assert!(job.source.same(&d.editor.doc().active_layer().pixels));
        assert!(d.cancel_filter());
        assert!(d.editor.doc().edit_mask)
    }
}
#[test]
fn develop_is_an_editable_step_with_reopen_and_cancel(){
    let mut d=desk();
    let rev=d.editor.revision();
    let mut s=Session::development(&d).unwrap();
    assert_eq!(s.output,Output::Stack);
    let mut model=fx::Develop::default();model.light.shadows=32.;
    s.step.op=Op::Develop(model.into());
    let (j,k)=s.job(d.editor.doc()).unwrap();
    assert_eq!(k,0);
    let ctx=mousedraw_workset::Context::standalone();
    let result=fx::render(d.editor.doc(),&j,64<<20,&ctx).unwrap();
    d.editor.edit("显影",|doc|result.apply(doc)).unwrap();
    assert!(d.editor.revision()>rev);
    assert!(d.filter_command(287));
    let s=d.filters.panel.as_ref().unwrap();
    assert_eq!(s.edit,Some(0));
    assert!(matches!(&s.step.op,Op::Develop(v) if v.light.shadows==32.));
    assert_eq!(s.job(d.editor.doc()).unwrap().0.steps.len(),1);
    let current=d.editor.revision();assert!(d.cancel_filter());assert_eq!(d.editor.revision(),current)
}
#[test]
fn screen_proof_toggles_are_independent_of_document_and_undo(){
    let mut d=desk();
    let rev=d.editor.revision();
    let pixel=d.editor.doc().active_layer().pixels.clone();
    let metadata=d.editor.doc().metadata.clone();
    for code in [399,400,400,399]{
        assert!(d.filter_command(code));
        assert!(!d.filters.modal());
    }
    assert_eq!(d.editor.revision(),rev);
    assert_eq!(d.editor.doc().metadata,metadata);
    assert!(d.editor.doc().active_layer().pixels.same(&pixel));
}
