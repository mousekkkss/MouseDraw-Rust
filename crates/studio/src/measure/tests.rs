use super::*;
use mousedraw_canvas::{Depth,Editor};
use std::time::{Duration,Instant};

fn studio()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[820,640];d.editor=Editor::new(Document::new(256,160,Depth::Sixteen).unwrap());
    d.view=View::new([256,160]);d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(820.,640.)));
    d.view.zoom=2.;d.view.fitted=false;d.tick_measure();d
}
fn event(d:&mut Desk,phase:Phase,point:[f32;2]){
    let at=d.view.screen(pos2(point[0],point[1]));
    let p=Pointer{phase,source:Device::Pen,id:5,x:at.x,y:at.y,pressure:0.8,tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us:20000};
    assert!(d.measure_pointer(p,at),"{}",d.message);
}
fn drag(d:&mut Desk,a:[f32;2],b:[f32;2]){
    event(d,Phase::Down,a);event(d,Phase::Up,b);
}
fn wait(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(10);
    while d.measures.busy(){
        assert!(Instant::now()<until,"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));d.tick_measure();
    }
}
#[test]
fn cancelled_and_completed_angle_gestures_use_a_single_edit_each(){
    let mut d=studio();assert!(d.measure_command(244));
    let rev=d.editor.revision();
    event(&mut d,Phase::Down,[12.,18.]);event(&mut d,Phase::Move,[102.,18.]);
    assert!(d.measure_captured());
    assert_eq!(d.editor.revision(),rev);
    event(&mut d,Phase::Cancel,[102.,18.]);assert_eq!(d.editor.revision(),rev);
    drag(&mut d,[12.,18.],[102.,18.]);
    assert_eq!(d.measures.book.line.unwrap().read(&Scale::default()).length,90.);
    d.measures.add_leg=true;drag(&mut d,[12.,18.],[12.,84.]);
    assert_eq!(d.measures.book.line.unwrap().read(&Scale::default()).angle,90.);
    assert!(d.editor.undo());d.tick_measure();
    assert!(d.measures.book.line.unwrap().c.is_none());
    assert!(d.editor.undo());d.tick_measure();assert!(d.measures.book.line.is_none());
}
#[test]
fn notes_open_with_private_draft_and_cancel_does_not_write_any_metadata(){
    let mut d=studio();d.measure_command(245);
    let before=d.editor.revision();
    drag(&mut d,[31.,22.],[31.,22.]);
    let panel=d.measures.dialog.as_mut().unwrap();
    panel.book.notes[0].text="临时文字".into();
    assert_eq!(d.editor.revision(),before);
    assert!(d.measure_cancel());
    assert!(d.measures.book.notes.is_empty());assert!(!d.editor.doc().metadata.contains_key(ROOT));
}
#[test]
fn grouping_nudging_and_sampler_clipping_share_the_selected_tool(){
    let mut d=studio();d.measure_command(246);
    drag(&mut d,[44.,30.],[44.,30.]);drag(&mut d,[96.,82.],[96.,82.]);
    assert_eq!(d.measures.book.count(),2);
    assert!(d.measure_key(Key::ArrowRight,Modifiers{shift:true,..Default::default()}));
    assert_eq!(d.measures.book.group().points[1].x,106.);
    assert!(d.measure_key(Key::Delete,Modifiers::default()));
    assert_eq!(d.measures.book.count(),1);
    d.measure_command(243);
    drag(&mut d,[44.9,32.2],[44.9,32.2]);
    assert_eq!(d.measures.book.samples[0].at,Point::new(44.5,32.5));
    drag(&mut d,[44.,32.],[-1.,10.]);assert!(d.measures.book.samples.is_empty());
}
#[test]
fn measuring_a_replaced_selection_cannot_commit_stale_statistics(){
    let mut d=studio();let size=d.editor.doc().dimensions();
    d.editor.edit("选区",|doc|{doc.selection=Some(Selection::rectangle(size,[4,8],[130,151]));Ok(())}).unwrap();
    d.measure_command(248);
    assert!(d.measures.job.is_some(),"{}",d.message);
    d.editor.edit("更新选区",|doc|{doc.selection=Some(Selection::rectangle(size,[1,1],[9,10]));Ok(())}).unwrap();
    wait(&mut d);assert!(d.measures.book.log.is_empty());
    d.measure_command(248);wait(&mut d);
    assert_eq!(d.measures.book.log.len(),1,"{}",d.message);
    assert_eq!(d.measures.book.log[0].numeric(Column::Area),Some(72.));
}
#[test]
fn small_and_large_panels_cancel_cleanly_and_keep_the_original_pixels(){
    let mut d=studio();let version=d.editor.revision();
    for (id,size) in [(249,[970,650]),(250,[420,771]),(251,[1032,660]),(252,[371,717]),(253,[770,480]),(254,[436,819])]{
        d.size=size;
        if id==250{d.measure_example();}else{assert!(d.measure_command(id));}
        for i in 1..=2{let _=d.run(Duration::from_millis((id as u64)*100+i*16));}
        assert!(d.measures.modal());assert!(d.measure_cancel());
        assert_eq!(d.editor.revision(),version);assert!(d.editor.doc().active_layer().pixels.is_empty());
    }
}
