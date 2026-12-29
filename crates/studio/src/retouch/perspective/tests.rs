use super::*;
use mousedraw_canvas::{Editor,Depth,Tiles};
use std::time::{Instant,Duration};
use motion::Modifiers;
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.gallery.open=false;
    let mut doc=Document::new(128,72,Depth::Sixteen).unwrap();
    for x in 0..128{doc.active_mut().pixels.row_mut(x,21,128)[0]=[1735+x as u16,537,22117,65535];}
    d.editor=Editor::new(doc);
    d.tick_retouch();assert!(d.retouch_command(286));d
}
fn face(x:f64)->[Point;4]{CORNERS.map(|v|Point::new(x+v.x*64.,v.y*72.))}
fn wait(d:&mut Desk){
    let start=Instant::now();
    while d.retouch.busy(){
        d.now+=0.1;d.tick_retouch();assert!(start.elapsed().as_secs()<15,"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn packet(panel:&mut Panel,d:&Desk,phase:Phase,x:f32,time_us:u64){
    let p=Pointer{id:7,source:Source::Pen,phase,x,y:25.,tilt_x:0.12,tilt_y:0.22,azimuth:0.83,
        pressure:if phase==Phase::Up{0.}else{0.61},time_us,buttons:1};
    panel.packet(d,pos2(x,25.),Point::new(x as f64,25.),p,Modifiers::default()).unwrap()
}
#[test]
fn scene_edit_and_ruler_commit_in_one_history_entry(){
    let mut d=desk();wait(&mut d);
    assert!(d.retouch.perspective_preview_ready().unwrap());
    let mut p=d.retouch.plane.take().unwrap();
    p.history.edit.scene.book.add(p.size,Some(face(0.))).unwrap();
    p.settings.grid=true;p.ruler=true;
    p.submit(&d,Task::Commit).unwrap();d.retouch.plane=Some(p);wait(&mut d);
    assert!(!d.retouch.modal());
    assert_eq!(Book::load(d.editor.doc()).unwrap().items.len(),1);
    let marks=mousedraw_guides::State::load(d.editor.doc()).unwrap();
    assert_eq!(marks.rulers.items[0].kind,mousedraw_guides::Kind::Grid);
    assert_eq!(d.editor.doc().layers.len(),2);
    assert!(d.editor.undo());
    assert!(Book::load(d.editor.doc()).unwrap().items.is_empty());
    assert!(mousedraw_guides::State::load(d.editor.doc()).unwrap().rulers.items.is_empty());
    assert_eq!(d.editor.doc().layers.len(),1);
}
#[test]
fn sparse_pen_packets_bridge_both_sides_and_remain_one_local_undo(){
    let mut d=desk();
    let mut panel=d.retouch.plane.take().unwrap();
    for x in [0.,64.]{panel.history.edit.scene.book.add(panel.size,Some(face(x))).unwrap();}
    panel.history.edit.scene.book.multi=true;panel.select(Tool::Paint);
    packet(&mut panel,&d,Phase::Down,21.,100);
    packet(&mut panel,&d,Phase::Move,99.,111);
    packet(&mut panel,&d,Phase::Up,106.,127);
    let strokes=panel.history.edit.scene.art.iter().filter_map(|a|match &a.item{Item::Paint(p)=>Some(p),_=>None}).collect::<Vec<_>>();
    assert_eq!(strokes.len(),2);
    assert!(strokes[0].up.x>0.999);
    assert!(strokes[1].samples[0].x<0.001);
    assert_eq!(strokes[1].up.pressure,0.);
    assert_eq!(strokes[1].up.time_us,127);
    assert_eq!(strokes[1].samples[0].tilt_y,0.22);
    panel.step(&d,false);assert!(panel.history.edit.scene.art.is_empty());
    panel.step(&d,true);assert_eq!(panel.history.edit.scene.art.len(),2);
    d.retouch.plane=Some(panel);assert!(d.retouch_cancel());
    assert!(Book::load(d.editor.doc()).unwrap().items.is_empty());
}
#[test]
fn local_marquee_float_and_repeat_track_last_translation(){
    let mut d=desk();let mut panel=d.retouch.plane.take().unwrap();
    let edit=&mut panel.history.edit;
    edit.scene.book.add(panel.size,Some(face(0.))).unwrap();
    let area=Area::new(Point::new(0.2,0.2),Point::new(0.6,0.4)).unwrap();
    edit.area=Some((edit.scene.book.active.clone(),area));
    panel.float_area(&d).unwrap();
    let base=panel.history.edit.scene.paste(0).unwrap().center;
    panel.duplicate_paste(&d);
    let delta=Point::new(0.19,0.04);
    panel.history.edit.scene.paste_mut(1).unwrap().center=base+delta;
    panel.duplicate_paste(&d);
    assert!((panel.history.edit.scene.paste(2).unwrap().center-base-delta*2.).len()<1e-8);
}
#[test]
fn stale_worker_does_not_override_newer_pixels(){
    let mut d=desk();let mut p=d.retouch.plane.take().unwrap();
    p.history.edit.scene.book.add(p.size,None).unwrap();p.settings.grid=true;
    p.submit(&d,Task::Commit).unwrap();d.retouch.plane=Some(p);
    d.editor.edit("图层已更新",|doc|{doc.active_mut().pixels=Tiles::default();Ok(())}).unwrap();
    d.tick_retouch();
    assert!(!d.retouch.modal());assert!(d.editor.doc().active_layer().pixels.is_empty());
    assert!(Book::load(d.editor.doc()).unwrap().items.is_empty());
}
#[test]
fn cancellation_or_existing_path_never_overwrites_a_file(){
    let mut d=desk();
    d.retouch.plane.as_mut().unwrap().intent=true;
    assert!(d.retouch_file(&crate::Event::SavePath(None)));
    assert!(!d.retouch_file(&crate::Event::OpenCancelled));
    let tmp=tempfile::tempdir().unwrap();
    let path=tmp.path().join("sheet.csv");
    std::fs::write(&path,b"original").unwrap();
    let result=file::write_new(path.clone(),Format::Csv,&mousedraw_workset::Context::standalone(),|_|Ok(()));
    assert!(result.is_err());
    assert_eq!(std::fs::read(path).unwrap(),b"original");
}
