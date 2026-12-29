use super::*;

fn image()->Document{
    let mut d=Document::new(266,97,Depth::Sixteen).unwrap();
    d.paper=None;
    for y in 9..78u32{
        for x in 0..266u32{
            if (22..77).contains(&x)||(105..154).contains(&x){
                d.active_mut().pixels.row_mut(x,y,266)[0]=[24015,54112,865,FULL];
            }
        }
    }
    d
}
const FULL:u16=65535;
#[test]
fn preview_and_final_result_preserve_native_values_without_modifying_the_source(){
    let d=image();
    let ctx=mousedraw_workset::Context::standalone();
    let work=Work::new(&ctx,64<<20);
    let mut opts=Analysis::new(Kind::Range);
    opts.tone=Tone::Opaque;
    let preview=preview::render(&d,opts.clone(),ViewMode::Overlay,0.5,512,work).unwrap();
    assert_eq!(preview.scale,1);
    assert_eq!(preview.colors[266*35+121],[24015,54112,865,FULL]);
    let next=output::apply(&d,opts,Scope::Visible,&[],Output::Selection,work).unwrap();
    let Answer::Selection(Some(m))=next else{panic!("expected selection")};
    let selected=104.*69.;
    assert!((preview.area-selected/(266.*97.)).abs()<0.00002);
    assert_eq!(m.value(121,35),FULL);
    assert_eq!(m.value(210,35),0);
    assert!(d.selection.is_none());
}
#[test]
fn each_object_can_make_a_group_with_a_shared_copy_or_a_channel(){
    let d=image();
    let ctx=mousedraw_workset::Context::standalone();
    let work=Work::new(&ctx,64<<20);
    let opts=Analysis::new(Kind::Objects);
    for output in [Output::Groups,Output::Copies,Output::Channels]{
        let Answer::Document(doc,_)=output::apply(&d,opts.clone(),Scope::Visible,&[],output,work).unwrap()else{panic!("expected document")};
        doc.validate().unwrap();
        if output==Output::Channels{assert_eq!(mask::channels(&doc).unwrap().len(),2);}
        else{
            assert_eq!(doc.layers.iter().filter(|l|l.group&&l.mask.is_some()).count(),2);
            let children:Vec<_>=doc.layers.iter().filter(|l|l.parent.is_some()).collect();
            if output==Output::Copies{assert!(children[0].pixels.same(&children[1].pixels));}
            else{assert!(children.is_empty());}
        }
    }
    assert_eq!(d.layers.len(),1);assert!(d.planes.is_empty());
}
#[test]
fn isolated_outputs_have_fresh_documents_without_embedded_extras(){
    let mut d=image();
    d.metadata.insert("synthetic".into(),"[]".into());
    let ctx=mousedraw_workset::Context::standalone();
    let work=Work::new(&ctx,64<<20);
    for output in [Output::Project,Output::MaskedProject]{
        let mut opts=Analysis::new(Kind::Refine);
        opts.origin=Some(Input::new(Source::Layer(d.active),Component::Alpha));
        let Answer::Open(doc,_)=output::apply(&d,opts,Scope::Active,&[],output,work).unwrap()else{panic!("expected new project")};
        assert_eq!(doc.dimensions(),d.dimensions());
        assert!(doc.metadata.is_empty());
        assert_eq!(doc.layers.len(),1);
        assert_eq!(doc.active_layer().mask.is_some(),output==Output::MaskedProject);
    }
}
#[test]
fn subpixel_guides_survive_reduced_preview_and_hidden_outputs(){
    let d=image();
    let ctx=mousedraw_workset::Context::standalone();
    let work=Work::new(&ctx,64<<20);
    let mut opts=Analysis::new(Kind::Refine);
    opts.strokes.push(Mark{pen:Pen::Remove,points:vec![[32.5,14.5],[55.5,62.5]],diameter:14.,hardness:0.9,opacity:1.});
    let thumb=preview::render(&d,opts.clone(),ViewMode::Bw,0.5,128,work).unwrap();
    assert_eq!(thumb.scale,3);
    let Answer::Selection(Some(mask))=output::apply(&d,opts,Scope::Active,&[],Output::Selection,work).unwrap()else{panic!("expected mask")};
    assert_eq!(mask.value(32,14),0);
    assert_eq!(mask.value(121,35),FULL);
}
