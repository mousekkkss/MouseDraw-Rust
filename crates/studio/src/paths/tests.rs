use super::*;
use mousedraw_canvas::{Depth,Editor};
use std::time::{Duration,Instant};

fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[800,580];
    d.editor=Editor::new(Document::new(258,146,Depth::Sixteen).unwrap());
    d.view=View::new([258,146]);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,580.)));
    d.view.zoom=2.;d.view.fitted=false;
    d.tick_paths();d
}
fn wait(d:&mut Desk){
    let started=Instant::now();
    loop{
        d.tick_paths();
        if !d.paths.busy()&&d.paths.reading.is_none(){break;}
        assert!(started.elapsed()<Duration::from_secs(10),"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn raw(d:&mut Desk,phase:Phase,at:[f32;2],t:u64){
    let pos=d.view.screen(pos2(at[0],at[1]));
    let p=Pointer{source:Source::Pen,phase,id:6,x:pos.x,y:pos.y,pressure:0.85,tilt_x:0.,tilt_y:0.,
        azimuth:0.,buttons:1,time_us:t};
    assert!(d.paths_pointer(p,pos),"{}",d.message);
}
fn draw(d:&mut Desk,a:[f32;2],b:[f32;2]){
    raw(d,Phase::Down,a,5000);raw(d,Phase::Up,b,15000);wait(d);
}

#[test]
fn path_commands_only_cover_the_owned_tools(){
    for id in [106,107,108,134,151,191,274,285,288,289,290,291,292,293,294,295,299,339,340,341,342,343,413,414,415,416,417,418,419,420]{
        assert!(Desk::paths_supports(id));
    }
    for id in [131,137,150,183,190,192,273,275,286,287,296,298,300,338,344,412,421]{
        assert!(!Desk::paths_supports(id));
    }
}
#[test]
fn native_shape_undo_and_rasterization_leave_the_same_pixels(){
    let mut d=desk();
    assert!(d.paths_command(274));
    draw(&mut d,[120.,8.],[144.,118.]);
    let l=d.editor.doc().active_layer();
    let pixels=l.pixels.clone();let id=l.id;
    assert_eq!(l.pixels.pixel(131,38)[3],65535,"{}",d.message);
    assert!(path::layer_vector(l).unwrap().is_some());
    d.rasterize_path(id);assert!(d.paths.modal());assert!(d.paths_cancel());
    assert!(path::layer_vector(d.editor.doc().active_layer()).unwrap().is_some());
    d.flatten_path(id);wait(&mut d);
    assert!(path::layer_vector(d.editor.doc().active_layer()).unwrap().is_none());
    assert!(pixels.same(&d.editor.doc().active_layer().pixels));
    d.undo();
    assert!(path::layer_vector(d.editor.doc().active_layer()).unwrap().is_some());
}
#[test]
fn pen_draft_undo_redo_finish_and_load_selection(){
    let mut d=desk();
    assert!(d.paths_command(288));wait(&mut d);
    for (i,at) in [[20.,20.],[80.,20.],[80.,70.],[20.,70.]].into_iter().enumerate(){
        raw(&mut d,Phase::Down,at,i as u64*500000+1);
        raw(&mut d,Phase::Up,at,i as u64*500000+2000);
    }
    assert!(!d.paths_finish());
    assert!(d.paths_history(false));assert_eq!(d.paths.draft.as_ref().unwrap().curve.nodes.len(),3);
    assert!(d.paths_history(true));d.commit_pen(true);wait(&mut d);
    assert!(d.paths.draft.is_none(),"{}",d.message);
    assert!(d.paths_command(191));wait(&mut d);
    let s=d.editor.doc().selection.as_ref().unwrap();
    assert_eq!(s.value(21,24),65535);assert_eq!(s.value(21,74),0);
    assert!(d.editor.doc().active_layer().pixels.is_empty());
}
#[test]
fn interrupted_drag_and_escaped_settings_do_not_change_the_document(){
    let mut d=desk();let rev=d.editor.revision();
    d.paths_command(340);raw(&mut d,Phase::Down,[6.,7.],1);
    raw(&mut d,Phase::Cancel,[9.,20.],1600);
    assert!(!d.paths_captured());assert_eq!(d.editor.revision(),rev);
    d.paths_command(295);
    let saved=d.paths.preferences().clone();
    d.paths.prefs.sides=80;assert_eq!(d.paths.preferences(),&saved);
    assert!(d.paths_cancel());assert_eq!(d.paths.prefs,saved);
}
#[test]
fn selection_and_path_mask_remain_distinct_and_can_be_disabled(){
    let mut d=desk();let size=d.editor.doc().dimensions();
    let current=Selection::rectangle(size,[14,20],[37,49]);
    d.editor.edit("测试选区",|v|{v.selection=Some(current);Ok(())}).unwrap();
    d.trace_path(0.5,32768);wait(&mut d);d.mask_from_path(0);wait(&mut d);
    let orig=d.editor.doc().active_layer();
    let mut m=path::layer_mask(orig).unwrap().unwrap();
    assert!(orig.mask.is_none());assert!(d.editor.doc().selection.is_some());
    assert_eq!(mousedraw_canvas::vector_mask::weight(d.editor.doc(),orig,19,21),65535);
    let id=orig.id;
    m.enabled=false;d.commit_vector_mask(id,Some(m));wait(&mut d);
    assert!(mousedraw_canvas::vector_mask::get(d.editor.doc(),id).is_none());
    assert!(!path::layer_mask(d.editor.doc().active_layer()).unwrap().unwrap().enabled);
}
#[test]
fn dialog_grid_and_preview_are_dismissible_on_narrow_views(){
    let mut d=desk();
    d.paths.shelf.ready=true;
    for (code,size) in [(106,[390,800]),(413,[1216,694]),(295,[416,853]),(416,[420,310])]{
        d.size=size;
        assert!(d.paths_command(code));
        for i in 1..=2{let _=d.run(Duration::from_millis(i*17+u64::from(code)*100));}
        assert!(d.paths_cancel());
    }
}
#[test]
fn unrelated_file_callbacks_are_not_consumed(){
    let mut d=desk();
    assert!(!d.paths_file(&Event::OpenCancelled));
    assert!(!d.paths_file(&Event::SavePath(None)));
    d.paths.shelf.ready=true;
    d.import_presets();
    assert!(!d.paths_file(&Event::SavePath(None)));
    assert!(d.paths_file(&Event::OpenCancelled));
    assert!(!d.paths_file(&Event::OpenCancelled));
}
