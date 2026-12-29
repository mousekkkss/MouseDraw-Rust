use super::*;
use crate::geometry::tests::{desk,settle};
use std::time::Instant;
fn panel(d:&Desk,cmd:u16)->Panel{
    let setup=Setup::scan(d.editor.doc(),d.selected_layers(),true,&WorkContext::standalone()).unwrap();
    let mut p=Panel::new(d,Target::new(d),cmd,setup).unwrap();
    p.view=d.view;p.zoom_fit=false;p.snap=false;
    p
}
fn input(p:&mut Panel,id:u64,source:Source,phase:Phase,at:Pos2){
    let pointer=Pointer{id,source,phase,x:at.x,y:at.y,pressure:0.7,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:100,buttons:1};
    assert!(p.pointer(pointer,at,Modifiers::default(),false));
}
#[test]
fn mirrored_slice_drag_is_draft_only_and_commits_to_one_undo(){
    for source in [Source::Mouse,Source::Pen,Source::Finger]{
        let mut d=desk();let mut p=panel(&d,66);
        let start=p.view.screen(pos2(30.,31.));let end=p.view.screen(pos2(134.,78.));
        input(&mut p,5,source,Phase::Down,start);
        input(&mut p,5,source,Phase::Move,end);
        assert_eq!(p.draft.current().unwrap().area,[30,31,104,47]);
        input(&mut p,5,source,Phase::Cancel,end);
        assert!(p.draft.book.items.is_empty()&&p.history.is_empty());
        input(&mut p,5,source,Phase::Down,start);
        input(&mut p,5,source,Phase::Up,end);
        assert_eq!(p.history.len(),1);
        p.undo(false);assert!(p.draft.current().is_none());
        p.undo(true);assert_eq!(p.draft.current().unwrap().area,[30,31,104,47]);
        p.split(true).unwrap();assert_eq!(p.draft.selected.len(),4);
        assert_eq!(d.editor.revision(),0);
        p.confirm(&mut d).unwrap();settle(&mut d);
        assert_eq!(Book::read(d.editor.doc(),Kind::Slices).unwrap().items.len(),4);
        d.undo();assert_eq!(d.editor.revision(),0);
    }
}
#[test]
fn two_finger_transition_does_not_leave_a_slice_or_change_the_main_camera(){
    let d=desk();let mut p=panel(&d,66);
    let a=d.view.screen(pos2(44.,30.));let b=d.view.screen(pos2(90.,80.));
    let c=d.view.screen(pos2(154.,110.));
    input(&mut p,1,Source::Finger,Phase::Down,a);
    input(&mut p,1,Source::Finger,Phase::Move,b);
    assert!(p.draft.current().is_some());
    input(&mut p,2,Source::Finger,Phase::Down,c);
    assert!(p.draft.current().is_none());
    input(&mut p,2,Source::Finger,Phase::Move,c.lerp(b,0.5));
    input(&mut p,2,Source::Finger,Phase::Up,c.lerp(b,0.5));
    input(&mut p,1,Source::Finger,Phase::Up,a);
    assert!((p.view.zoom-d.view.zoom*0.5).abs()<0.001);
    assert!(p.history.is_empty()&&p.draft.book.items.is_empty());
}
#[test]
fn layer_linked_slices_are_locked_and_refresh_from_pixels(){
    let mut d=desk();let mut p=panel(&d,66);
    p.new_from(2).unwrap();let b=p.draft.current().unwrap().area;
    assert_eq!(b,[76,30,111,80]);
    p.draft.move_by([5,6],p.size);
    assert_eq!(p.draft.current().unwrap().area,b);
    p.confirm(&mut d).unwrap();settle(&mut d);
    d.editor.edit("追加像素",|doc|{
        let w=doc.width;
        doc.active_mut().pixels.row_mut(2,1,w)[0]=[1,2,3,4];
        Ok(())
    }).unwrap();
    let next=panel(&d,66);
    assert_eq!(next.draft.current().unwrap().area,[2,1,185,109]);
}
#[test]
fn separate_region_and_manifest_exports_leave_editor_untouched(){
    let d=desk();let mut p=panel(&d,66);
    p.scale=Division{columns:2,rows:1,gap:7,margin:0,pixels:false};
    p.split(false).unwrap();
    p.draft.book.automatic=true;
    p.draft.book.items[0].format="none".into();
    p.draft.book.items[0].alt="图示".into();
    p.draft.book.items[1].scale=0.5;
    p.draft.book.items[1].background=Some([12,3,6]);
    let all=p.export_list(true).unwrap();assert_eq!(all.len(),3);
    let root=tempfile::tempdir().unwrap();
    let file=root.path().join("item.json");
    let a=output::Destination::File(file.clone());
    let ctx=WorkContext::standalone();
    let prepare=|i:usize,n:usize,ctx:&WorkContext|export::prepare(d.editor.doc(),&all[i],n,ctx);
    output::deliver_with(&a,1,96*MIB,&ctx,prepare,|_,_,_|{}).unwrap();
    let metadata:serde_json::Value=serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(metadata["files"][0]["alt"],"图示");
    let dest=output::Destination::Archive(root.path().join("batch.zip"),16<<20);
    let result=output::deliver_with(&dest,3,96*MIB,&ctx,prepare,|_,_,_|{}).unwrap();
    assert_eq!(result.count,3);
    assert!(output::deliver_with(&dest,3,96*MIB,&ctx,prepare,|_,_,_|{}).is_err());
    assert_eq!(d.editor.revision(),0);
}
#[test]
fn actual_mask_proof_and_commit_are_pixel_identical_on_rotated_content(){
    for shape in [picture::Shape::Rect,picture::Shape::Ellipse,picture::Shape::Original]{
        let mut d=desk();
        let mut p=panel(&d,170);
        p.draft.current_mut().unwrap().area=[30,20,148,96];
        let spec=p.draft.spec.as_mut().unwrap();
        spec.shape=shape;spec.hide_original=true;spec.fit=picture::Fit::Cover;
        spec.angle=28.;spec.radius=12.;spec.offset=[3.25,-3.75];
        let end=Instant::now()+Duration::from_secs(8);
        let spec=p.draft.spec().unwrap();
        loop{
            d.now+=0.03;
            p.proof.update(&d,&p.setup,spec.clone(),&p.draft.source,false);
            if p.proof.precise.is_some(){break;}
            assert!(!p.proof.failed()&&Instant::now()<end,"{}",p.proof.note);
            std::thread::yield_now();
        }
        let pixels=|doc:&Document|(0..2).flat_map(|y|(0..3).map(move|x|canvas::flatten_tile(doc,[x,y],false))).collect::<Vec<_>>();
        let exact=pixels(p.proof.precise.as_ref().unwrap());
        assert!(exact.iter().flatten().any(|p|p[3]>0&&p[3]<65535));
        p.confirm(&mut d).unwrap();settle(&mut d);
        assert!(picture::existing(d.editor.doc().active_layer()));
        assert_eq!(pixels(d.editor.doc()),exact);
        d.undo();assert_eq!(d.editor.revision(),0);
    }
}
impl Desk{
    pub(crate) fn zones_example(&mut self,cmd:u16){
        let mut p=panel(self,cmd);p.zoom_fit=true;p.snap=true;
        if cmd==170{
            let spec=p.draft.spec.as_mut().unwrap();
            spec.hide_original=true;spec.fit=picture::Fit::Cover;spec.angle=-11.;
            spec.shape=picture::Shape::Ellipse;
            p.draft.current_mut().unwrap().area=[425,201,1080,678];
        }else{
            p.scale=Division{columns:if cmd==66{3}else{2},rows:2,gap:if cmd==66{0}else{26},margin:32,pixels:false};
            p.split(false).unwrap();p.draft.select(Some(1));
            if cmd==66{p.draft.book.automatic=true;p.refresh();}
        }
        self.geometry.regions.panel=Some(Box::new(p));
    }
    pub(crate) fn frame_mask_ready(&self)->Result<bool>{
        let p=self.geometry.regions.panel.as_ref().ok_or("图框窗口未打开")?;
        if p.proof.failed(){return Err(p.proof.note.clone());}
        Ok(p.proof.precise.is_some())
    }
}
