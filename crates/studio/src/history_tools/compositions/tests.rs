use super::*;
use canvas::{Depth,Editor};
use std::time::Instant;

fn desk()->Desk{
    let mut d=Desk::new(PathBuf::new(),false,None);
    let mut doc=Document::new(19,11,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(3,4,19)[0]=[9,6,3,12000];
    d.editor=Editor::new(doc);d.tick_history_tools();
    d
}
fn wait(d:&mut Desk){
    let start=Instant::now();
    while d.history_tools.busy(){
        assert!(start.elapsed()<Duration::from_secs(15));
        d.tick_history_tools();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(d.history_tools.problem.is_none(),"{:?}",d.history_tools.problem);
}
fn send(d:&mut Desk,c:Command){
    let mut h=std::mem::take(&mut d.history_tools);
    h.action(d,Action::Comp(c)).unwrap();
    d.history_tools=h;
    wait(d);
}
fn sample(d:&mut Desk)->[i32;2]{
    d.history_command(407);wait(d);
    assert!(d.history_tools.comps.browser.as_ref().unwrap().edit.is_some());
    send(d,Command::Save(Draft::new(0)));
    d.history_back();
    d.editor.edit("第二方案",|doc|{doc.active_mut().opacity=753;Ok(())}).unwrap();
    send(d,Command::Save(Draft::new(1)));
    d.history_back();
    let b=Library::load(d.editor.doc()).unwrap();
    [b.items[0].id,b.items[1].id]
}
#[test]
fn cycling_previous_and_updates_keep_pixels_and_other_properties(){
    let mut d=desk();
    let pixels=d.editor.doc().current_plane().clone();
    let [first,second]=sample(&mut d);
    d.editor.edit("临时",|doc|{doc.active_mut().opacity=652;Ok(())}).unwrap();
    for (command,active,opacity) in [(408,Some(first),65535),(409,Some(second),753),(411,None,652)]{
        d.history_command(command);wait(&mut d);
        assert_eq!(d.editor.doc().active_layer().opacity,opacity);
        assert_eq!(Library::load(d.editor.doc()).unwrap().active,active);
        assert!(d.editor.doc().current_plane().same(&pixels));
    }
    assert!(d.history_tools.book().previous.is_none());
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().active_layer().opacity,753);
    d.editor.edit("重设",|doc|{doc.active_mut().opacity=195;Ok(())}).unwrap();
    d.history_command(410);wait(&mut d);
    let b=Library::load(d.editor.doc()).unwrap();
    assert_eq!((b.find(second).unwrap().rows[0].look.as_ref().unwrap().opacity*65535.).round() as u16,195);
}
#[test]
fn preview_and_zip_do_not_modify_the_live_revision(){
    let mut d=desk();
    sample(&mut d);
    d.history_command(406);wait(&mut d);
    let ctx=d.context.clone();
    let before=d.editor.revision();
    for dim in [vec2(360.,740.),vec2(740.,356.),vec2(1440.,920.)]{
        let output=ctx.run(egui::RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,dim)),..Default::default()},
            |ctx|d.history_ui(ctx));
        assert!(!output.shapes.is_empty());
    }
    let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("archive.zip");
    send(&mut d,Command::Export);
    assert!(matches!(d.requests.pop(),Some(crate::Request::SaveAs{name})if name.ends_with(".zip")));
    assert!(d.interchange_save(None));
    assert!(!path.exists());
    assert_eq!(before,d.editor.revision());
    send(&mut d,Command::Export);
    assert!(d.interchange_save(Some(path.clone())));
    wait(&mut d);
    let bytes=std::fs::read(path).unwrap();
    assert!(bytes.starts_with(b"PK"));
    for label in ["manifest.json","001_图层复合 1.png","002_图层复合 2.png"]{
        assert!(bytes.windows(label.len()).any(|s|s==label.as_bytes()));
    }
    assert_eq!(before,d.editor.revision());
    assert!(!d.history_tools.modal());
}
#[test]
fn stale_document_cannot_accept_a_new_comp_or_write_over_a_changed_target(){
    let mut d=desk();
    sample(&mut d);
    send(&mut d,Command::Open(false));
    send(&mut d,Command::Export);
    let dir=tempfile::tempdir().unwrap();
    let path=dir.path().join("snapshot.zip");
    d.editor.add_layer().unwrap();
    assert!(d.interchange_save(Some(path.clone())));
    assert!(d.history_tools.problem.is_some());
    assert!(!path.exists());
    assert_eq!(d.editor.doc().layers.len(),2);
}
