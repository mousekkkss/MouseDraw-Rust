use super::*;
use crate::{Gallery,LensSource,Mode};
use mousedraw_canvas::{Depth,Editor};
use serde_json::json;

fn name(n:u64)->String {format!("mds1.plane.{n}")}
fn imported()->Document {
    let mut d=Document::new(8,5,Depth::Sixteen).unwrap();
    let mut gallery=Gallery::new(Mode::Lens,d.dimensions());
    gallery.lens.depth=LensSource::Alpha;
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),json!({
        "id":"owner","image":0,"filterBase":1,"future":{"stroke":31},
        "filters":[{"id":"lensBlur","gallery":gallery,"mask":2,"depthMap":3,"values":[]}]
    }).to_string().into());
    for i in 1u16..=3 {
        let mut pixels=Tiles::default();
        pixels.row_mut(3,1,8)[0]=[i*20,30001,65521,i*7];
        d.planes.insert(name(i.into()),pixels);
    }
    d
}

fn check(d:&Document,id:u64,source:&Document){
    let opened=Stack::read(d,id).unwrap().unwrap();
    assert!(opened.base.same(&source.planes[&name(1)]));
    let step=&opened.steps[0];
    assert_eq!(step.mask.as_ref().unwrap().value(3,1),14);
    assert_eq!(step.depth.as_ref().unwrap().value(3,1),21);
    assert_eq!(step.depth.as_ref().unwrap().tiles().pixel(3,1),[60,30001,65521,21]);
}

#[test]
fn changing_a_copy_preserves_the_original_filter_surfaces_across_history(){
    let original=imported();
    let mut editor=Editor::new(original.clone());
    let id=editor.duplicate_layers(&[1]).unwrap()[0];
    let d=editor.doc();
    assert_ne!(d.layer(id).unwrap().metadata[effect::OLD_ROW],d.layer(1).unwrap().metadata[effect::OLD_ROW]);
    let mut stack=Stack::read(d,id).unwrap().unwrap();
    stack.steps[0].opacity=103;
    editor.edit("convert one",|doc|stack.store(doc,id)).unwrap();
    check(editor.doc(),1,&original);
    check(editor.doc(),id,&original);
    assert_eq!(editor.doc().planes.len(),6);
    let row:Value=serde_json::from_str(&editor.doc().layer(id).unwrap().metadata[effect::OLD_ROW]).unwrap();
    assert!(row.get("filterBase").is_none());
    assert_eq!(row["future"]["stroke"],31);
    assert!(editor.undo());
    check(editor.doc(),1,&original);
    check(editor.doc(),id,&original);
    assert_eq!(editor.doc().planes.len(),3);
    assert!(editor.redo());
    editor.edit("bake original",|doc|clear(doc,1)).unwrap();
    assert_eq!(editor.doc().planes.len(),3);
    assert!((1..=3).all(|n|!editor.doc().planes.contains_key(&name(n))));
    check(editor.doc(),id,&original);
    assert!(editor.undo());
    check(editor.doc(),1,&original);
}

#[test]
fn nonidentical_rows_keep_only_the_planes_they_still_reference(){
    let mut d=imported();
    let mut other=Layer::empty(2,"Other");
    other.metadata.insert(effect::OLD_ROW.into(),json!({
        "id":"other","filterBase":4,"filters":[{"id":"invert","mask":2,"values":[]}],
        "smart":{"source":3}
    }).to_string().into());
    d.planes.insert(name(4),Tiles::default());
    d.layers.push(other);
    clear(&mut d,1).unwrap();
    assert!(!d.planes.contains_key(&name(1)));
    assert!(d.planes.contains_key(&name(2))&&d.planes.contains_key(&name(3)));
    clear(&mut d,2).unwrap();
    assert_eq!(d.planes.keys().cloned().collect::<Vec<_>>(),vec![name(3)]);

    let mut d=imported();
    d.metadata.insert("mds1.root".into(),json!({"channels":[{"id":"user","mask":2}]}).to_string().into());
    let mut other=Layer::empty(2,"Warp");
    other.metadata.insert(effect::OLD_ROW.into(),r#"{"id":"warp","warpSelection":3}"#.into());
    d.layers.push(other);
    clear(&mut d,1).unwrap();
    assert_eq!(d.planes.keys().cloned().collect::<Vec<_>>(),vec![name(2),name(3)]);
}

#[test]
fn budget_or_directory_errors_do_not_clear_an_existing_stack(){
    let mut d=imported();
    let mut next=Stack::read(&d,1).unwrap().unwrap();
    next.steps.push(next.steps[0].clone());
    for i in 0..4093 {d.planes.insert(format!("aux.{i}"),Tiles::default());}
    let before=d.active_layer().metadata.clone();
    assert!(next.store(&mut d,1).is_err());
    assert_eq!(d.active_layer().metadata,before);
    assert_eq!(d.planes.len(),4096);
    assert!(Stack::read(&d,1).unwrap().is_some());

    let mut d=imported();
    let current=Stack::read(&d,1).unwrap().unwrap();
    current.store(&mut d,1).unwrap();
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),r#"{"filterBase":9,"filters":{}}"#.into());
    let before=d.active_layer().metadata.clone();
    assert!(clear(&mut d,1).is_err());
    assert_eq!(d.active_layer().metadata,before);
    assert!(d.planes[&effect::source_key(1)].same(&current.base));
    assert_eq!(d.planes.len(),3);
}

#[test]
fn ambiguous_third_party_metadata_cannot_trigger_deletion(){
    let mut d=imported();
    let mut other=Layer::empty(2,"Ambiguous");
    other.metadata.insert(effect::OLD_ROW.into(),r#"{"id":"next","filters":"future"}"#.into());
    d.layers.push(other);
    clear(&mut d,1).unwrap();
    assert_eq!(d.planes.len(),3);
}

#[test]
fn direct_source_edit_and_render_commit_leave_no_partial_result_when_full(){
    use crate::{Job,Output,edit_source,render};
    use mousedraw_workset::Context;
    let mut d=imported();
    d.active_mut().pixels.row_mut(3,1,8)[0]=[57321,1,9494,21442];
    let mut other=Layer::empty(2,"Copy");
    let raw=&d.active_layer().metadata[effect::OLD_ROW];
    other.metadata.insert(effect::OLD_ROW.into(),raw.replace("owner","copy").into());
    d.layers.push(other);
    for i in 0..4093 {d.planes.insert(format!("aux.{i}"),Tiles::default());}
    let before=d.clone();
    let unchanged=|d:&Document|{
        assert_eq!(d.active,1);
        assert_eq!(d.layers.len(),2);
        assert!(d.active_layer().visible&&!effect::editing(d.active_layer()));
        assert!(d.active_layer().pixels.same(&before.active_layer().pixels));
        assert_eq!(d.active_layer().metadata,before.active_layer().metadata);
        assert_eq!(d.planes.len(),4096);
        check(d,1,&before);
        check(d,2,&before);
    };
    assert!(edit_source(&mut d).unwrap_err().contains("工程容量"));
    unchanged(&d);
    let mut stack=Stack::read(&d,1).unwrap().unwrap();
    stack.steps[0].enabled=false;
    for output in [Output::Stack,Output::NewStack] {
        let mut job=Job::stack(&d,&stack);
        job.output=output;
        let prepared=render(&d,&job,32<<20,&Context::standalone()).unwrap();
        assert!(prepared.apply(&mut d).unwrap_err().contains("工程容量"));
        unchanged(&d);
    }
    for i in 0..3 {d.planes.remove(&format!("aux.{i}"));}
    edit_source(&mut d).unwrap();
    assert!(effect::editing(d.active_layer()));
    assert!(d.active_layer().pixels.same(&stack.base));
    check(&d,2,&before);
}
