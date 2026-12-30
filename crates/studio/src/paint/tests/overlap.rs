use super::*;

fn spec()->StrokeSpec{
    StrokeSpec{tool:Tool::Brush,seed:36,color:[2211,32412,9972,65535],
        brush:Brush{size:13.,opacity:0.79,pressure_size:false,stabilization:0.,
            ..Brush::studio_default(Tool::Brush)}}
}
fn sample(i:u64)->InkPoint{InkPoint::new(8.+(i as f32)*8.,12.25,0.65,i*4167)}

#[test]
fn partial_work_can_land_while_the_surface_or_ui_is_prepared_without_a_mid_layout_commit(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut editor=Editor::new(Document::new(128,24,depth).unwrap());
        let mut worker=Editor::new(editor.doc().clone());
        let mut timing=Timing::default();
        let (tx,work)=sync_channel(2);
        let (reply,rx)=sync_channel(2);
        let mut p=Paint::default();
        p.lane=Some(Lane{tx,rx,redirect:None});
        p.sharing=true;
        assert!(p.start(&mut editor,spec(),sample(0)));
        let first=work.try_recv().unwrap();
        let id=first.id;
        assert!(worker.begin(first.init.unwrap().1));
        worker.push(first.points[0]);
        let respond=|editor:&mut Editor,ack,sealed|{
            let r=Packet{id,ack,pixels:editor.doc().current_plane().clone(),
                change:editor.take_change(),sealed,completed:Instant::now()};
            assert!(reply.try_send(r).is_ok());
        };
        // The pen clock is ahead of the worker. The two pending moves
        // have not yet met the coalescing threshold.
        p.point(&mut editor,sample(1));
        p.point(&mut editor,sample(2));
        assert!(work.try_recv().is_err());
        p.before_acquire(&mut editor,&mut timing);
        let moves=work.try_recv().unwrap();
        assert_eq!(moves.points,[sample(1),sample(2)]);
        assert_eq!(moves.offset,1);
        assert_eq!(p.backlog(),3);
        respond(&mut worker,1,None);
        p.poll(&mut editor,&mut timing);
        assert_eq!(p.backlog(),2);
        assert_eq!(p.trails[0].ack,1);
        for m in moves.points{worker.push(m);}
        respond(&mut worker,3,None);
        p.before_canvas(&mut editor,&mut timing);
        assert_eq!(p.backlog(),0);
        assert!(editor.drawing());
        assert_eq!(editor.history_cursor(),0);
        assert_eq!(p.trails[0].ack,3);
        assert!(!p.trails[0].display.predict);
        for y in 0..24{
            assert_eq!(worker.doc().current_plane().row(0,y,128),editor.doc().current_plane().row(0,y,128));
        }
        p.release_at(&mut editor,sample(3),Instant::now());
        let end=work.try_recv().unwrap();
        assert!(end.end&&end.points.is_empty());
        assert!(worker.end_at(end.up.unwrap()));
        respond(&mut worker,3,Some(true));
        p.before_canvas(&mut editor,&mut timing);
        assert!(editor.drawing()&&p.busy());
        assert_eq!(p.committed,0);
        assert_eq!(editor.history_cursor(),0);
        assert!(p.recorded.is_empty());
        p.before_acquire(&mut editor,&mut timing);
        p.poll(&mut editor,&mut timing);
        assert!(!editor.drawing()&&!p.busy());
        assert_eq!(p.recorded.len(),1);
        assert_eq!(p.committed,1);
        assert_eq!(editor.history_cursor(),1);
        assert_eq!(timing.commit.count(),1);
        for y in 0..24{
            assert_eq!(worker.doc().current_plane().row(0,y,128),editor.doc().current_plane().row(0,y,128));
        }
        assert!(editor.undo());
        assert!(editor.doc().current_plane().is_empty());
    }
}

#[test]
fn a_dead_worker_never_runs_the_fallback_inside_the_late_frame_check(){
    let mut editor=Editor::new(Document::new(128,24,Depth::Sixteen).unwrap());
    let mut p=Paint::default();
    let (tx,_work)=sync_channel(2);
    let (reply,rx)=sync_channel(2);
    p.lane=Some(Lane{tx,rx,redirect:None});
    let mut t=Timing::default();
    assert!(p.start(&mut editor,spec(),sample(0)));
    p.point(&mut editor,sample(1));
    drop(reply);
    p.before_canvas(&mut editor,&mut t);
    p.before_acquire(&mut editor,&mut t);
    assert!(p.lane.is_none());
    assert!(editor.doc().current_plane().is_empty());
    assert_eq!(p.backlog(),2);
    p.release_at(&mut editor,sample(2),Instant::now());
    p.poll(&mut editor,&mut t);
    assert_eq!(p.committed,1);
    assert!(!editor.doc().current_plane().is_empty());
}
#[test]
fn native_packet_boundary_dispatches_the_whole_smudge_group_once_and_keeps_hatch_gaps(){
    let mut e=Editor::new(Document::new(128,24,Depth::Sixteen).unwrap());
    let mut timing=Timing::default();
    let (tx,work)=sync_channel(2);
    let (_response,rx)=sync_channel(2);
    let mut p=Paint::default();
    p.lane=Some(Lane{tx,rx,redirect:None});
    let mut s=spec();
    s.tool=Tool::Smudge;
    s.brush=Brush::studio_default(Tool::Smudge);
    assert!(p.start(&mut e,s,sample(0)));
    let initial=work.try_recv().unwrap();
    assert_eq!(initial.points,[sample(0)]);
    let start=p.trails[0].submitted.unwrap();
    p.point(&mut e,sample(1));
    p.packet_complete(&mut e,&mut timing,start+Duration::from_micros(446));
    assert!(work.try_recv().is_err());
    p.point(&mut e,sample(2));
    p.resume_segment(&mut e,sample(3));
    p.point(&mut e,sample(4));
    p.packet_complete(&mut e,&mut timing,start+Duration::from_micros(4167));
    let next=work.try_recv().unwrap();
    assert_eq!(next.id,initial.id);
    assert_eq!(next.points,[sample(1),sample(2),sample(3),sample(4)]);
    assert_eq!(next.gaps,[3]);
    assert_eq!(next.offset,1);
    p.packet_complete(&mut e,&mut timing,start+Duration::from_micros(8400));
    assert!(work.try_recv().is_err());
    p.cancel(&mut e);
    assert!(!p.busy()&&!e.drawing());
}
#[test]
fn flush_after_cancel_waits_for_the_new_mailbox_and_keeps_one_undo() {
    let (tx, work) = sync_channel(2);
    let (_old, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    let mut editor = Editor::new(Document::new(128, 24, Depth::Sixteen).unwrap());
    editor.add_layer().unwrap();
    let before = editor.revision();
    assert!(paint.start(&mut editor, spec(), sample(0)));
    paint.cancel(&mut editor);
    // The cancelled press and idle-writer wake fill the entire channel.
    // The next contact and even a release must return without waiting.
    assert!(paint.start(&mut editor, spec(), sample(7)));
    paint.point(&mut editor, sample(8));
    paint.release_at(&mut editor, sample(9), Instant::now());
    assert_eq!(paint.trails[0].in_flight, 0);
    assert!(paint.lane.as_ref().unwrap().redirect.is_some());
    let worker = std::thread::spawn(move || {
        for _ in 0..2 {
            assert_eq!(work.recv().unwrap().ticket.strong_count(), 0);
        }
        let live = work.recv_timeout(Duration::from_secs(5)).unwrap();
        let (source, brush, _) = *live.init.unwrap();
        assert_eq!(source.layers.len(), 1);
        assert_eq!(live.points, [sample(7), sample(8)]);
        assert!(live.end);
        let mut worker = Editor::new(source);
        worker.take_change();
        assert!(worker.begin(brush));
        for point in live.points { worker.push(point); }
        assert!(worker.end_at(live.up.unwrap()));
        assert!(live.redirect.unwrap().send(Packet {
            id: live.id,
            ack: 2,
            pixels: worker.doc().current_plane().clone(),
            change: worker.take_change(),
            sealed: Some(true),
            completed: Instant::now(),
        }).is_ok());
    });
    paint.finish_all(&mut editor, &mut Timing::default());
    worker.join().unwrap();
    assert_eq!(paint.committed, 1);
    assert_eq!(editor.doc().layers.len(), 2);
    assert_eq!(editor.doc().current_plane().pixel(8, 12)[3], 0);
    assert_ne!(editor.doc().current_plane().pixel(68, 12)[3], 0);
    assert!(editor.undo());
    assert_eq!(editor.revision(), before);
    assert!(editor.doc().current_plane().is_empty());
}
