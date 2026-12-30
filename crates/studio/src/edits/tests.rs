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

#[derive(Default)]
struct SimulatedImages {
    seq:std::sync::atomic::AtomicU32,
    reads:std::sync::atomic::AtomicU32,
    published:std::sync::Arc<std::sync::Mutex<Vec<(system::ImageFormat,Vec<u8>)>>>,
    original:Vec<u8>,
}

impl system::ImageClipboard for SimulatedImages {
    fn sequence(&self)->u32 { self.seq.load(std::sync::atomic::Ordering::SeqCst) }
    fn read(&self,seq:u32,limit:usize)->Result<(system::ImageFormat,Vec<u8>)> {
        if seq!=self.sequence() || limit<self.original.len() {return Err("剪贴板已变化".into());}
        self.reads.fetch_add(1,std::sync::atomic::Ordering::SeqCst);
        Ok((system::ImageFormat::Png,self.original.clone()))
    }
    fn prepare(&self,seq:u32,images:Vec<(system::ImageFormat,Vec<u8>)>)->Result<system::Prepared>{
        if seq!=self.sequence(){return Err("剪贴板已变化".into());}
        let out=self.published.clone();
        Ok(Box::new(move||{*out.lock().unwrap()=images;Ok(())}))
    }
}

#[test]
fn regular_copy_is_local_and_only_a_committed_external_request_publishes() {
    let mut d=desk();
    let images=std::sync::Arc::new(SimulatedImages::default());
    d.edits.system=Some(images.clone());
    go(&mut d,30);
    assert!(images.published.lock().unwrap().is_empty());
    d.copy_system_image(false);
    assert!(d.cancel_edit());
    assert!(images.published.lock().unwrap().is_empty());
    d.copy_system_image(false);
    d.projects.current.key+=1;
    complete(&mut d);
    assert!(images.published.lock().unwrap().is_empty());
    d.copy_system_image(false);
    complete(&mut d);
    assert_eq!(d.editor.revision(),0);
    let formats=images.published.lock().unwrap();
    assert_eq!(formats.len(),2,"{}",d.message);
    assert_eq!(formats[0].0,system::ImageFormat::Png);
    assert_eq!(formats[1].0,system::ImageFormat::DibV5);
    let out=mousedraw_interchange::clipboard::decode(formats[0].0,&formats[0].1,32<<20,&Context::standalone()).unwrap();
    assert_eq!(out.pixels.pixel(127,3),V);
    assert_eq!(out.pixels.pixel(128,3),CLEAR);
    drop(formats);
    go(&mut d,32);
    assert_eq!(images.reads.load(std::sync::atomic::Ordering::SeqCst),0);
}

#[test]
fn system_paste_uses_a_separate_layer_preserving_the_internal_clip_and_undo() {
    use mousedraw_interchange::clipboard::{Format,encode};
    use std::sync::{Arc,atomic::Ordering};
    let mut d=desk();
    let mut foreign=Document::new(140,13,Depth::Sixteen).unwrap();
    let pixel=[437,3223,17481,25361];
    foreign.active_mut().pixels.row_mut(2,10,140)[0]=pixel;
    let original=encode(Format::Png,foreign.dimensions(),foreign.depth,
        &foreign.active_layer().pixels,32<<20,&Context::standalone()).unwrap();
    let images=Arc::new(SimulatedImages { original,..Default::default() });
    d.edits.system=Some(images.clone());
    go(&mut d,32);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(2,10),pixel);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,3),CLEAR);
    assert_eq!(images.reads.load(Ordering::SeqCst),1);
    assert!(d.edits.clip.is_none());
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(),1);
    go(&mut d,30);
    assert!(d.paste_system_image());
    complete(&mut d);
    assert_eq!(images.reads.load(Ordering::SeqCst),2);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(2,10),pixel);
    assert_eq!(d.edits.clipboard().unwrap().pixels.pixel(127,3),V);
    assert!(d.editor.undo());
    assert!(d.editor.redo());
}

#[test]
fn invalid_or_late_external_paste_cannot_change_a_different_project() {
    use std::sync::Arc;
    let mut d=desk();
    d.edits.system=Some(Arc::new(SimulatedImages{original:vec![1,9,2,9],..Default::default()}));
    go(&mut d,32);
    assert!(!d.message.is_empty());
    assert_eq!(d.editor.revision(),0);
    let mut source=Document::new(4,3,Depth::Eight).unwrap();
    source.active_mut().pixels.row_mut(0,1,4).fill([65535,0,0,65535]);
    let original=mousedraw_interchange::clipboard::encode(system::ImageFormat::Png,
        [4,3],source.depth,&source.active_layer().pixels,32<<20,&Context::standalone()).unwrap();
    d.edits.system=Some(Arc::new(SimulatedImages{original,..Default::default()}));
    assert!(d.paste_system_image());
    d.projects.current.key+=1;
    complete(&mut d);
    assert_eq!(d.editor.revision(),0);
    assert!(d.paste_system_image());
    complete(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    let row=&d.editor.doc().active_layer().pixels;
    assert_eq!(row.pixel(0,1),CLEAR);
    assert_eq!(row.pixel(69,6),[65535,0,0,65535]);
}
