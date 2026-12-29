use super::*;
use mousedraw_edits::FULL;
use mousedraw_canvas::{Depth,Editor,Selection,tiles::CLEAR};
use std::time::{Duration,Instant};

const V:[u16;4]=[730,3551,433,30001];
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    let mut doc=Document::new(140,13,Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(127,3,140)[0]=V;
    doc.active_mut().pixels.row_mut(128,3,140)[0]=V;
    doc.selection=Some(Selection::rectangle(doc.dimensions(),[127,3],[128,4]));
    d.editor=Editor::new(doc);
    d
}
fn complete(d:&mut Desk){
    let end=Instant::now()+Duration::from_secs(8);
    while d.edits.busy(){
        d.tick_edits();
        assert!(Instant::now()<end);
        std::thread::yield_now();
    }
}
fn go(d:&mut Desk,code:u16){
    assert!(d.run_command(code));
    complete(d);
}
#[test]
fn cut_undo_paste_and_redo_retain_the_same_samples(){
    let mut d=desk();
    go(&mut d,29);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),CLEAR);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(128,3),V);
    assert!(d.editor.undo());
    assert_eq!(d.editor.revision(),0);
    go(&mut d,34);
    let l=d.editor.doc().active_layer();
    assert_eq!(l.pixels.pixel(127,3),V);
    assert_eq!(l.pixels.pixel(128,3),CLEAR);
    assert_eq!(l.mask.as_ref().unwrap().pixel(127,3)[3],FULL);
    assert_eq!(d.editor.doc().layers.len(),2);
    assert!(d.editor.undo());
    assert!(d.editor.doc().selection.is_some());
    assert!(d.editor.redo());
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),V);
}
#[test]
fn cancelled_cut_does_not_overwrite_pixels_or_clipboard(){
    let mut d=desk();
    assert!(d.run_command(29));
    d.event(crate::Event::Back);
    complete(&mut d);
    assert!(!d.edits.modal());
    assert!(d.edits.clip.is_none());
    assert_eq!(d.editor.revision(),0);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),V);
    assert!(d.run_command(29));
    d.projects.current.key+=1;
    complete(&mut d);
    assert_eq!(d.editor.revision(),0);
    assert!(d.edits.clip.is_none());
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),V);
}
#[test]
fn selection_stroke_keeps_selection_and_locked_alpha_fill_is_local(){
    let mut d=desk();
    go(&mut d,40);
    let mut expected=d.color16();expected[3]=V[3];
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),expected);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(128,3),V);
    let s=d.editor.doc().selection.clone().unwrap();
    assert!(d.run_command(43));
    let (_,mut dialog)=d.edits.dialog.take().unwrap();
    dialog.opts.new_layer=true;
    dialog.apply(&mut d);
    complete(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    assert!(s.same(d.editor.doc().selection.as_ref().unwrap()));
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),d.color16());
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(),1);
}
#[test]
fn copying_and_rejecting_a_locked_cut_preserves_previous_clip(){
    let mut d=desk();
    go(&mut d,30);
    assert_eq!(d.editor.revision(),0);
    d.editor.edit("锁定",|doc|{
        doc.active_mut().pixels.row_mut(127,3,140)[0]=[10;4];
        doc.active_mut().locked=true;Ok(())
    }).unwrap();
    go(&mut d,29);
    assert_eq!(d.editor.revision(),1);
    assert_eq!(d.edits.clip.as_ref().unwrap().pixels.pixel(127,3),V);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),[10;4]);
}
#[test]
fn cancelling_fill_dialog_is_not_an_edit(){
    let mut d=desk();assert!(d.run_command(42));
    assert!(d.edits.modal());
    d.event(crate::Event::Back);
    assert!(!d.edits.modal());
    assert_eq!(d.editor.revision(),0);
}
