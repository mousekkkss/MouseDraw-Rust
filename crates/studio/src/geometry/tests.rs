use super::*;
use canvas::{Editor,Layer,Selection,vector_mask,tiles::CLEAR};
use std::time::{Duration,Instant};
const INK:canvas::Color=[173,44001,735,32222];
pub(super) fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[1024,780];
    let mut doc=Document::new(264,142,Depth::Sixteen).unwrap();
    for y in 30..110{
        doc.active_mut().pixels.row_mut(76,y,264).fill(INK);
        doc.active_mut().pixels.row_mut(128,y,264)[..59].fill(INK);
    }
    d.view=View::new(doc.dimensions());
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1024.,780.)));
    d.view.fitted=false;d.view.zoom=2.25;d.view.mirror=true;d.view.radians=0.23;
    d.editor=Editor::new(doc);d
}
pub(super) fn settle(d:&mut Desk){
    let end=Instant::now()+Duration::from_secs(10);
    while d.edits.busy()||d.geometry.begin.is_some()||d.geometry.session.as_ref().is_some_and(|s|s.committing){
        d.tick_edits();d.tick_geometry();
        assert!(Instant::now()<end,"{}",d.message);
        std::thread::yield_now();
    }
}
fn event(d:&mut Desk,source:Source,phase:Phase,x:f32,y:f32){
    let p=d.view.screen(pos2(x,y));
    d.now+=0.016;
    d.pointer(Pointer{id:7,phase,source,x:p.x,y:p.y,pressure:0.68,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:(d.now*1e6) as u64,buttons:1});
}
#[test]
fn pivot_changes_and_scaled_handles_do_not_slide_the_opposite_corner(){
    let b=[11.,12.,154.,120.];
    let mut f=Frame::new(Mode::Free,b);
    f.affine=Affine{shift:[19.,-31.],size:[-1.32,0.68],turn:33.,shear:-11.,..Default::default()};
    let q=f.quad();
    f.affine.pivot_to(b,[1.,0.]);
    for (a,v) in q.into_iter().zip(f.quad()){assert!(frame::len(tx::sub(a,v))<1e-8);}
    let after=f.drag(Handle::Scale(0),q[0],tx::add(q[0],[17.,-150.]),Modifiers{lock:true,..Default::default()});
    assert!(frame::len(tx::sub(after.quad()[2],q[2]))<1e-7);
    let [x,y]=after.affine.size;
    assert!((x/y+1.32/0.68).abs()<1e-7);
}
#[test]
fn move_up_before_the_range_job_returns_is_not_lost(){
    for source in [Source::Mouse,Source::Pen,Source::Finger]{
        let mut d=desk();d.finger_paint=true;
        assert!(d.run_command(264));
        event(&mut d,source,Phase::Down,125.,67.);
        event(&mut d,source,Phase::Move,137.,66.);
        event(&mut d,source,Phase::Up,148.,69.);
        assert!(!d.editor.drawing());assert!(d.geometry.active());
        settle(&mut d);
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(76,30),CLEAR,"{}",d.message);
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(99,32),INK);
        assert!(d.editor.undo());assert_eq!(d.editor.revision(),0);
        assert!(!d.editor.undo());
    }
}
#[test]
fn transform_cancel_and_local_history_do_not_consume_document_history(){
    let mut d=desk();assert!(d.run_command(45));settle(&mut d);
    assert!(d.geometry.session.is_some());
    assert!(!d.run_command(36));
    event(&mut d,Source::Pen,Phase::Down,128.,58.);
    event(&mut d,Source::Pen,Phase::Up,138.,58.);
    assert_eq!(d.geometry.session.as_ref().unwrap().frame.affine.shift,[10.,0.]);
    d.undo();assert!(!d.geometry.session.as_ref().unwrap().frame.modified());
    d.redo();assert!(d.geometry.session.as_ref().unwrap().frame.modified());
    assert!(d.geometry_cancel());assert_eq!(d.editor.revision(),0);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(76,30),INK);
    assert!(d.run_command(264));
    event(&mut d,Source::Mouse,Phase::Down,130.,70.);
    event(&mut d,Source::Mouse,Phase::Move,140.,76.);
    d.event(crate::Event::Focus(false));settle(&mut d);
    assert!(!d.geometry.active());assert_eq!(d.editor.revision(),0);
}
#[test]
fn selection_only_transform_does_not_move_paint_or_the_layer_mask(){
    let mut d=desk();
    d.editor.edit("选区",|doc|{
        doc.selection=Some(Selection::rectangle(doc.dimensions(),[74,32],[177,90]));
        Selection::new(doc.dimensions(),12345).install_mask(doc.active_mut());Ok(())
    }).unwrap();
    let ink=d.editor.doc().active_layer().pixels.clone();
    let mask=d.editor.doc().active_layer().mask.clone().unwrap();
    assert!(d.run_command(203));settle(&mut d);
    assert!(d.transform_key("ArrowRight",false,egui::Modifiers::SHIFT));
    assert!(d.run_command(55));settle(&mut d);
    let doc=d.editor.doc();
    assert_eq!(doc.selection.as_ref().unwrap().bounds(),Some([84,32,187,90]));
    assert!(doc.active_layer().pixels.same(&ink)&&doc.active_layer().mask.as_ref().unwrap().same(&mask));
}
#[test]
fn pick_layer_accounts_for_opacity_visibility_masks_groups_and_locks(){
    let mut d=desk();
    d.editor.edit("叠层",|doc|{
        let mut g=Layer::empty(3,"组");g.group=true;
        let mut l=Layer::empty(2,"上层");
        l.parent=Some(3);l.pixels=doc.active_layer().pixels.clone();l.lock_position=true;
        doc.layers.extend([l,g]);
        let s=Selection::rectangle(doc.dimensions(),[115,32],[150,82]);
        vector_mask::set(doc,2,Some(&s))
    }).unwrap();
    let opts=Settings{locked:true,..Default::default()};
    let doc=d.editor.doc();
    assert_eq!(input::hit_layer(doc,[132.,50.],opts),Some(2));
    assert_eq!(input::hit_layer(doc,[132.,50.],Settings{group:true,..opts}),Some(3));
    assert_eq!(input::hit_layer(doc,[113.,50.],opts),Some(1));
    assert_eq!(input::hit_layer(doc,[132.,50.],Settings::default()),Some(1));
    assert_eq!(input::hit_layer(doc,[132.,50.],Settings{threshold:236,..opts}),None);
}
#[test]
fn six_warp_modes_match_preview_vertices_and_round_trip_control_points(){
    let b=[21.,22.,276.,195.];
    for mode in Mode::MODES{
        let mut f=Frame::new(mode,b);
        let handle=f.hit([21.,22.],2.,Modifiers::default());
        let after=f.drag(handle,[21.,22.],[39.,28.],Modifiers::default());
        assert!(after.modified());
        let grid=after.mesh().unwrap();
        let field=after.field().unwrap();
        for (&old,&next) in grid.source.iter().zip(&grid.destination){
            assert!(frame::len(tx::sub(field.map_point(old),next))<1e-6,"{mode:?}");
            let back=field.source_at(next).unwrap_or_else(||panic!("{mode:?} lost {old:?} at {next:?}"));
            assert!(frame::len(tx::sub(back,old))<1e-5,"{mode:?} {old:?} at {next:?} returned {back:?}");
        }
    }
}
#[test]
fn repeat_and_copy_use_the_last_successful_affine_parameters(){
    let mut d=desk();
    assert!(d.run_command(45));settle(&mut d);
    assert!(d.transform_key("ArrowRight",false,egui::Modifiers::SHIFT));
    assert!(d.transform_accept());settle(&mut d);
    assert!(d.run_command(54));settle(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(94,30),CLEAR);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(96,30),INK);
    assert_eq!(d.editor.doc().layers[0].pixels.pixel(86,30),INK);
    assert!(d.run_command(46));settle(&mut d);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(96,30),CLEAR);
}
#[test]
fn page_commands_are_one_transaction_and_restore_outside_pixels(){
    let mut d=desk();
    d.editor.edit("选择范围",|doc|{
        doc.selection=Some(Selection::rectangle(doc.dimensions(),[127,54],[164,80]));Ok(())
    }).unwrap();
    assert!(d.run_command(70));settle(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[37,26]);
    assert!(d.run_command(67));settle(&mut d);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(76,30),INK);
    assert!(d.run_command(73));settle(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[142,264]);
    assert!(d.run_command(58));settle(&mut d);
    assert_eq!(d.editor.doc().depth,Depth::Eight);
    d.undo();assert_eq!(d.editor.doc().depth,Depth::Sixteen);
}
impl Desk{
    pub(crate) fn geometry_example(&mut self,code:u16){
        assert!(self.run_command(code));settle(self);
        let s=self.geometry.session.as_mut().expect("transform session");
        match code{
            45=>{s.frame.affine.turn=-12.;s.frame.affine.size=[0.92,0.92];}
            49=>{s.frame.grid.destination[5][1]-=125.;s.selected=Some(5);}
            _=>{}
        }
        s.changed(self.now);
        let until=Instant::now()+Duration::from_secs(15);
        while self.geometry.session.as_ref().is_some_and(|s|s.draft.is_none()){
            self.tick_geometry();
            assert!(Instant::now()<until);
            if let Some(s)=&self.geometry.session{assert!(s.error.is_empty(),"{}",s.error);}
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
fn finger(d:&mut Desk,id:u64,phase:Phase,x:f32,y:f32){
    let p=d.view.screen(pos2(x,y));d.now+=0.008;
    d.pointer(Pointer{id,phase,source:Source::Finger,x:p.x,y:p.y,pressure:1.,
        tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:(d.now*1e6) as u64,buttons:1});
}
#[test]
fn early_input_keeps_handle_and_last_position_without_confirming_free_transform(){
    let mut d=desk();
    assert!(d.run_command(45));
    event(&mut d,Source::Pen,Phase::Down,125.,67.);
    for i in 0..100{event(&mut d,Source::Pen,Phase::Move,125.+i as f32*0.2,67.);}
    assert_eq!(d.geometry.begin.as_ref().unwrap().input.len(),2);
    event(&mut d,Source::Pen,Phase::Up,146.,71.);
    settle(&mut d);
    let s=d.geometry.session.as_ref().unwrap();
    assert_eq!(s.frame.affine.shift,[21.,4.]);
    assert!(s.drag.is_none()&&!s.move_tool);
    assert_eq!(s.past.len(),1);
    assert_eq!(d.editor.revision(),0);
    assert!(d.geometry_cancel());
}
#[test]
fn pinch_tracks_both_contacts_then_the_survivor_with_one_history_entry(){
    for early in [true,false]{
        for release_first in [false,true]{
            let mut d=desk();d.finger_paint=false;
            assert!(d.run_command(45));if !early{settle(&mut d);}
            finger(&mut d,3,Phase::Down,106.,70.);
            finger(&mut d,5,Phase::Down,156.,70.);
            finger(&mut d,3,Phase::Move,130.,28.);
            finger(&mut d,5,Phase::Move,130.,108.);
            if release_first{
                finger(&mut d,3,Phase::Up,130.,28.);
                finger(&mut d,5,Phase::Up,135.,110.);
            }else{
                finger(&mut d,5,Phase::Up,130.,108.);
                finger(&mut d,3,Phase::Up,135.,30.);
            }
            settle(&mut d);
            let s=d.geometry.session.as_ref().unwrap();
            assert_eq!(s.past.len(),1);
            let map=s.frame.affine.matrix(s.frame.rect);
            for (source,target) in [([106.,70.],[135.,30.]),([156.,70.],[135.,110.])]{
                assert!(frame::len(tx::sub(map.map(source),target))<0.01,"{:?}",map.map(source));
            }
            assert!(s.drag.is_none());
            d.undo();
            assert!(!d.geometry.session.as_ref().unwrap().frame.modified());
            assert_eq!(d.editor.revision(),0);
        }
    }
}
#[test]
fn cancelling_second_contact_unwinds_the_whole_gesture(){
    let mut d=desk();assert!(d.run_command(45));settle(&mut d);
    finger(&mut d,13,Phase::Down,112.,76.);
    finger(&mut d,15,Phase::Down,149.,76.);
    finger(&mut d,15,Phase::Move,177.,57.);
    finger(&mut d,99,Phase::Cancel,0.,0.);
    assert!(d.geometry.captured());
    finger(&mut d,15,Phase::Cancel,177.,57.);
    let s=d.geometry.session.as_ref().unwrap();
    assert!(s.drag.is_none()&&!s.frame.modified()&&s.past.is_empty());
}
#[test]
fn measurement_rotation_expands_canvas_and_can_be_undone(){
    let mut d=desk();let old=d.editor.doc().active_layer().pixels.clone();
    assert!(!d.straighten_canvas(f64::NAN));
    assert!(d.straighten_canvas(90.));settle(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[142,264],"{}",d.message);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(111,76),INK);
    assert!(d.editor.undo());assert!(old.same(&d.editor.doc().active_layer().pixels));
}

#[test]
fn whole_page_turns_keep_hidden_layers_selection_and_low_bits_in_one_undo() {
    for (basis, xy, hidden, bounds) in [
        (Basis::FlipY, [4, 131], [202, 139], [2, 133, 6, 139]),
        (Basis::Half, [259, 131], [61, 139], [258, 133, 262, 139]),
    ] {
        let mut d = desk();
        let mut doc = Document::new(264, 142, Depth::Sixteen).unwrap();
        let mut second = Layer::empty(doc.next_id(), "背面");
        second.visible = false;
        second.locked = true;
        second.pixels.row_mut(202, 2, 264)[0] = INK;
        doc.layers.push(second);
        doc.active_mut().pixels.row_mut(4, 10, 264)[0] = INK;
        doc.selection = Some(Selection::rectangle([264, 142], [2, 3], [6, 9]));
        d.editor = Editor::new(doc);
        assert!(d.turn_image(basis));
        assert!(!d.turn_image(basis));
        settle(&mut d);
        let page = d.editor.doc();
        assert_eq!(page.active_layer().pixels.pixel(xy[0], xy[1]), INK, "{}", d.message);
        assert_eq!(page.layers[1].pixels.pixel(hidden[0], hidden[1]), INK);
        assert!(!page.layers[1].visible && page.layers[1].locked);
        assert_eq!(page.selection.as_ref().unwrap().bounds(), Some(bounds));
        assert!(d.editor.undo());
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(4, 10), INK);
        assert_eq!(d.editor.doc().layers[1].pixels.pixel(202, 2), INK);
        assert_eq!(d.editor.doc().selection.as_ref().unwrap().bounds(), Some([2, 3, 6, 9]));
        assert!(!d.editor.can_undo());
        assert!(d.editor.redo());
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(xy[0], xy[1]), INK);
    }
}
