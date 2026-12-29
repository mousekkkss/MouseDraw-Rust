use super::*;
use mousedraw_canvas::Selection;
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);d.gallery.open=false;
    d.editor.edit("样本",|doc|{
        let width=doc.width;
        doc.active_mut().pixels.row_mut(97,70,width)[0]=[19714,153,341,65535];
        doc.selection=Some(Selection::rectangle(doc.dimensions(),[60,20],[180,190]));Ok(())
    }).unwrap();
    d
}
#[test]
fn only_mesh_history_changes_inside_liquify_and_cancel_is_atomic(){
    let mut d=desk();
    let revision=d.editor.revision();let pixels=d.editor.doc().active_layer().pixels.clone();
    assert!(d.filter_command(284));assert!(d.filters.paints_mask());
    let p=d.filters.panel.as_mut().unwrap();
    assert!(p.liquid.limit);assert!(p.liquid.scope.is_some());
    assert!(matches!(p.step.op,Op::Liquify(_)));
    assert!(d.cancel_filter());
    assert_eq!(revision,d.editor.revision());assert!(pixels.same(&d.editor.doc().active_layer().pixels));
}
#[test]
fn undo_shared_blocks_restores_a_prior_mesh_without_cloning_its_pixels(){
    let size=[314,212];
    let base=Liquify::new(Grid::blank(size,false).unwrap());let mut model=base.clone();
    let mut history=History::default();
    let mut grid=model.resolve().unwrap();
    let op=Operation::Brush(Tool::Warp,Brush::default(),vec![Motion{from:Point{xy:[113.,82.],pressure:0.2},
        to:Point{xy:[162.,44.],pressure:1.},seconds:0.12,reverse:false}],None);
    grid.apply(size,op,&mousedraw_workset::Context::standalone()).unwrap();
    assert!(grid.active());model.set_grid(grid.clone());history.push(base.clone(),&model,false);
    assert!(history.step(&mut model,false));assert!(model.grid().unwrap().same(base.grid().unwrap()));
    assert!(history.step(&mut model,true));assert!(model.grid().unwrap().same(&grid));
}
#[test]
fn raw_pen_packets_take_one_worker_transaction_even_when_delivered_in_batches(){
    let mut d=desk();
    let mut panel=Panel::default();
    let mut model=Liquify::new(Grid::blank(d.editor.doc().dimensions(),false).unwrap());
    let area=Rect::from_min_size(egui::Pos2::ZERO,vec2(500.,380.));
    for (n,phase)in [Phase::Down,Phase::Move,Phase::Move,Phase::Up].into_iter().enumerate(){
        let xy=pos2(150.+n as f32*9.,120.);
        let p=crate::Pointer{id:4,source:Source::Pen,phase,pressure:0.83,buttons:1,x:xy.x,y:xy.y,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:5000*n as u64};
        panel.packet(&d,xy,p,area,false,&mut model).unwrap();
        panel.submit(&d,&mut model).unwrap();
    }
    let start=std::time::Instant::now();
    while panel.queue.busy(){
        panel.poll(&mut d,&mut model).unwrap();panel.submit(&d,&mut model).unwrap();
        assert!(start.elapsed().as_secs()<14);std::thread::sleep(Duration::from_millis(1));
    }
    assert!(model.grid().unwrap().active());
    assert!(panel.history.step(&mut model,false));assert!(!panel.history.can(false));
    assert!(!model.grid().unwrap().active());
}
