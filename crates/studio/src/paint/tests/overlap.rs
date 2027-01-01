use super::*;

fn spec()->StrokeSpec{
    StrokeSpec{tool:Tool::Brush,seed:36,color:[2211,32412,9972,65535],
        brush:Brush{size:13.,opacity:0.79,pressure_size:false,stabilization:0.,
            ..Brush::studio_default(Tool::Brush)}}
}
fn sample(i:u64)->InkPoint{InkPoint::new(8.+(i as f32)*8.,12.25,0.65,i*4167)}

#[test]
fn queued_strokes_advance_between_frames_and_keep_the_final_seal_for_poll() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut editor = Editor::new(Document::new(128, 24, depth).unwrap());
        let mut direct = Editor::new(editor.doc().clone());
        let mut timing = Timing::default();
        let (tx, work) = sync_channel(2);
        let (reply, rx) = sync_channel(2);
        let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        paint.sharing = true;
        paint.action_results = Some(ActionResults::default());
        let mut raster = None;
        for i in [0, 3, 6] {
            assert!(paint.start(&mut editor, spec(), sample(i)));
            paint.point(&mut editor, sample(i+1));
            paint.release_at(&mut editor, sample(i+2), Instant::now());
            assert!(direct.begin(spec()));
            direct.push(sample(i));
            direct.push(sample(i+1));
            assert!(direct.end_at(sample(i+2)));
        }
        assert_eq!(paint.backlog(), 9);
        assert!(paint.start(&mut editor, spec(), sample(9)));
        paint.point(&mut editor, sample(10));
        assert_eq!(paint.backlog(), 11);
        paint.cancel(&mut editor);
        assert_eq!(paint.backlog(), 9);
        for id in 1..=3 {
            loop {
                let part = work.try_recv().expect("next stroke reached the worker before vsync");
                assert_eq!(part.id, id);
                if let Some(init) = part.init {
                    let (doc, brush, _) = *init;
                    let mut worker = Editor::new(doc);
                    worker.take_change();
                    assert!(worker.begin(brush));
                    raster = Some(worker);
                }
                let worker = raster.as_mut().unwrap();
                let ack = part.offset + part.points.len();
                for point in part.points { worker.push(point); }
                let sealed = part.end.then(|| worker.end_at(part.up.unwrap()));
                assert!(reply.try_send(Packet {
                    refused: false,
                    work: None, id, ack, pixels: worker.doc().current_plane().clone(),
                    change: worker.take_change(), sealed, completed: Instant::now(),
                }).is_ok());
                if part.end { break; }
            }
            paint.packet_complete(&mut editor, &mut timing, Instant::now());
            let completed = id.min(2);
            assert_eq!(paint.committed, completed);
            assert_eq!(paint.backlog(), 9 - 3 * completed as usize);
            assert!(paint.busy() && editor.drawing());
        }
        paint.poll(&mut editor, &mut timing);
        assert_eq!(paint.backlog(), 0);
        assert_eq!(paint.retained, 0);
        assert_eq!(paint.committed, 3);
        assert_eq!(paint.recorded.len(), 3);
        assert_eq!(paint.action_results.unwrap().samples, 9);
        for _ in 0..3 {
            for y in 0..24 {
                assert_eq!(editor.doc().current_plane().row(0, y, 128),
                           direct.doc().current_plane().row(0, y, 128));
            }
            assert!(editor.undo() && direct.undo());
        }
        assert!(editor.doc().current_plane().is_empty());
    }
}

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
            let r=Packet { refused: false, work:None,id,ack,pixels:editor.doc().current_plane().clone(),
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
fn late_partial_answers_can_send_a_waiting_release_without_a_layout_commit() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        for ready in [1,2] {
            let mut editor=Editor::new(Document::new(128,24,depth).unwrap());
            let mut direct=Editor::new(editor.doc().clone());
            let mut worker=Editor::new(editor.doc().clone());
            let mut timing=Timing::default();
            let (tx,work)=sync_channel(2);
            let (reply,rx)=sync_channel(2);
            let mut paint=Paint::with_lane(Some(Lane{tx,rx,redirect:None}));
            paint.sharing=true;
            paint.action_results=Some(ActionResults::default());
            let stroke=spec();
            assert!(paint.start(&mut editor,stroke.clone(),sample(0)));
            assert!(direct.begin(stroke.clone()));
            assert!(worker.begin(stroke));
            direct.push(sample(0));
            for i in 1..=6 {
                paint.point(&mut editor,sample(i));
                direct.push(sample(i));
            }
            paint.release_at(&mut editor,sample(7),Instant::now());
            assert!(direct.end_at(sample(7)));
            let first=work.try_recv().unwrap();
            let moves=work.try_recv().unwrap();
            assert!(!first.end && !moves.end);
            assert_eq!(first.points,[sample(0)]);
            assert_eq!(moves.points,[sample(1),sample(2),sample(3),sample(4)]);
            let id=first.id;
            let send=|r:&mut Editor,ack,sealed| {
                assert!(reply.try_send(Packet { refused: false, work:None,id,ack,sealed,
                    change:r.take_change(),pixels:r.doc().current_plane().clone(),
                    completed:Instant::now()}).is_ok());
            };
            paint.before_canvas(&mut editor,&mut timing);
            assert!(work.try_recv().is_err());
            worker.push(first.points[0]);
            send(&mut worker,1,None);
            let push_moves=|r:&mut Editor|{
                for &point in &moves.points {r.push(point);}
                send(r,5,None);
            };
            if ready==2 {push_moves(&mut worker);}
            paint.before_canvas(&mut editor,&mut timing);
            let end=work.try_recv().unwrap();
            assert!(end.end);
            assert_eq!(end.offset,5);
            assert_eq!(end.points,[sample(5),sample(6)]);
            assert_eq!(end.up,Some(sample(7)));
            assert_eq!(paint.trails[0].ack,if ready==1 {1} else {5});
            for y in 0..24 {
                assert_eq!(editor.doc().current_plane().row(0,y,128),
                    worker.doc().current_plane().row(0,y,128));
            }
            if ready==1 {push_moves(&mut worker);}
            let completed_moves = worker.doc().current_plane().clone();
            for point in end.points {worker.push(point);}
            assert!(worker.end_at(end.up.unwrap()));
            send(&mut worker,7,Some(true));
            for _ in 0..2 {
                paint.before_canvas(&mut editor,&mut timing);
                assert_eq!((paint.trails[0].ack, paint.trails[0].in_flight), (5, 1));
                for y in 0..24 {
                    assert_eq!(editor.doc().current_plane().row(0,y,128),
                        completed_moves.row(0,y,128));
                }
            }
            assert!(work.try_recv().is_err());
            assert!(editor.drawing());
            assert_eq!(editor.history_cursor(),0);
            assert_eq!(paint.committed,0);
            assert!(paint.recorded.is_empty());
            paint.before_acquire(&mut editor,&mut timing);
            assert!(!editor.drawing() && !paint.busy());
            assert_eq!(paint.committed,1);
            assert_eq!(paint.recorded.len(),1);
            let history=paint.action_results.take().unwrap();
            assert_eq!(history.strokes.len(),1);
            assert_eq!(history.strokes[0].1.points,(0..=7).map(sample).collect::<Vec<_>>());
            for y in 0..24 {
                assert_eq!(editor.doc().current_plane().row(0,y,128),
                    direct.doc().current_plane().row(0,y,128));
            }
            assert!(editor.undo());
            assert!(editor.doc().current_plane().is_empty());
            assert!(!editor.can_undo());
        }
    }
}

#[test]
fn a_late_refused_prefix_cannot_commit_the_abandoned_lift() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut editor = Editor::new(Document::new(128,24,depth).unwrap());
        let mut timing = Timing::default();
        let (tx, work) = sync_channel(2);
        let (reply, rx) = sync_channel(2);
        let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
        assert!(paint.start(&mut editor, spec(), sample(0)));
        paint.point(&mut editor, sample(1));
        paint.release_at(&mut editor, sample(2), Instant::now());
        let first = work.try_recv().unwrap();
        let last = work.try_recv().unwrap();
        assert!(!first.end && last.end);
        for (refused, sealed, ack) in [(true, None, 1), (false, Some(true), 2)] {
            assert!(reply.try_send(Packet {
                id: first.id, ack, refused, sealed, work: None, pixels: Tiles::default(),
                change: Change::None, completed: Instant::now(),
            }).is_ok());
        }
        paint.before_canvas(&mut editor, &mut timing);
        assert!(paint.trails[0].retry && editor.drawing());
        assert!(first.ticket.upgrade().is_none());
        assert_eq!((editor.history_cursor(), paint.committed), (0, 0));
        assert!(editor.doc().current_plane().is_empty());
        paint.before_acquire(&mut editor, &mut timing);
        assert_eq!((editor.history_cursor(), paint.committed), (0, 0));
        let drain = work.try_recv().unwrap();
        assert!(drain.ticket.upgrade().is_none());
        let retry = work.try_recv().unwrap();
        assert!(retry.end && retry.retry && retry.redirect.is_some());
        assert_eq!(retry.points, [sample(0), sample(1)]);
        assert_eq!(retry.up, Some(sample(2)));
    }
}

#[test]
fn late_up_leaves_tool_undo_new_contact_focus_and_leave_at_their_normal_boundaries() {
    use crate::{Desk,Event,Pointer,Phase,Source};
    let mut d=Desk::new(Default::default(),false,None);
    d.gallery.open=false;
    for case in 0..5 {
        let depth=if case%2==0 {Depth::Eight} else {Depth::Sixteen};
        d.editor=Editor::new(Document::new(128,24,depth).unwrap());
        let mut worker=Editor::new(d.editor.doc().clone());
        let (tx,work)=sync_channel(2);
        let (reply,rx)=sync_channel(2);
        d.paint=Paint::with_lane(Some(Lane{tx,rx,redirect:None}));
        d.paint.action_results=Some(ActionResults::default());
        d.tool=Tool::Brush;
        assert!(d.paint.start(&mut d.editor,spec(),sample(0)));
        for i in 1..=6 {d.paint.point(&mut d.editor,sample(i));}
        d.paint.release_at(&mut d.editor,sample(7),Instant::now());
        let apply=|e:&mut Editor,b:Batch|{
            if let Some(init)=b.init {assert!(e.begin(init.1));}
            let ack=b.offset+b.points.len();
            for point in b.points {e.push(point);}
            let sealed=b.end.then(||e.end_at(b.up.unwrap()));
            assert!(reply.try_send(Packet { refused: false, work:None,id:b.id,ack,sealed,change:e.take_change(),
                pixels:e.doc().current_plane().clone(),completed:Instant::now()}).is_ok());
        };
        apply(&mut worker,work.try_recv().unwrap());
        apply(&mut worker,work.try_recv().unwrap());
        // A new unconfirmed contact must not participate in the previous seal.
        if case==2 {
            let mut eraser=spec();
            eraser.tool=Tool::Eraser;
            assert!(d.paint.start(&mut d.editor,eraser,sample(8)));
            d.paint.point(&mut d.editor,sample(9));
        }
        if case==4 {
            d.event(Event::Pointer(Pointer{
                phase:Phase::Leave,source:Source::Pen,id:47,x:-31.,y:-8.,pressure:0.,
                tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:48000,buttons:0,
            }));
        }
        d.paint.before_canvas(&mut d.editor,&mut d.timing);
        let end=work.try_recv().unwrap();
        assert!(end.end);
        assert_eq!(end.points,[sample(5),sample(6)]);
        assert_eq!(end.up,Some(sample(7)));
        apply(&mut worker,end);
        d.paint.before_canvas(&mut d.editor,&mut d.timing);
        assert_eq!(d.paint.committed,0);
        assert!(!d.editor.can_undo());
        assert!(work.try_recv().is_err());
        match case {
            0=>{
                d.select_tool(Tool::Eraser);
                assert_eq!(d.tool,Tool::Eraser);
                d.finish_ink();
            }
            1=>{
                d.undo();
                assert!(d.editor.doc().current_plane().is_empty());
                assert!(d.editor.can_redo());
                d.redo();
            }
            2=>{
                d.paint.before_acquire(&mut d.editor,&mut d.timing);
                let pending=work.try_recv().unwrap();
                assert!(!pending.end);
                assert_eq!(pending.points,[sample(8),sample(9)]);
                let (next,brush,_) = *pending.init.unwrap();
                assert_eq!(brush.tool,Tool::Eraser);
                assert!(next.current_plane().same(worker.doc().current_plane()));
                d.paint.cancel(&mut d.editor);
                assert_eq!(pending.ticket.strong_count(),0);
            }
            3=>d.event(Event::Focus(false)),
            _=>d.paint.before_acquire(&mut d.editor,&mut d.timing),
        }
        assert!(!d.paint.busy());
        assert_eq!(d.paint.committed,1);
        assert_eq!(d.editor.history_cursor(),1);
        let history=d.paint.action_results.take().unwrap();
        assert_eq!(history.strokes.len(),1);
        assert_eq!(history.strokes[0].1.spec.tool,Tool::Brush);
        assert_eq!(history.strokes[0].1.points,(0..=7).map(sample).collect::<Vec<_>>());
        for y in 0..24 {
            assert_eq!(worker.doc().current_plane().row(0,y,128),
                d.editor.doc().current_plane().row(0,y,128));
        }
        assert!(d.editor.undo());
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn lost_worker_with_a_pending_release_replays_only_at_the_next_poll() {
    let mut editor=Editor::new(Document::new(128,24,Depth::Eight).unwrap());
    let mut control=Editor::new(editor.doc().clone());
    let (tx,_work)=sync_channel(2);
    let (reply,rx)=sync_channel(2);
    let mut paint=Paint::with_lane(Some(Lane{tx,rx,redirect:None}));
    let mut timing=Timing::default();
    assert!(paint.start(&mut editor,spec(),sample(0)));
    assert!(control.begin(spec()));
    for i in 0..=6 {
        control.push(sample(i));
        if i>0 {paint.point(&mut editor,sample(i));}
    }
    assert!(control.end_at(sample(7)));
    paint.release_at(&mut editor,sample(7),Instant::now());
    drop(reply);
    paint.before_canvas(&mut editor,&mut timing);
    assert!(!paint.worker_available());
    assert_eq!(paint.committed,0);
    assert!(!editor.can_undo());
    assert!(editor.doc().current_plane().is_empty());
    paint.poll(&mut editor,&mut timing);
    assert_eq!(paint.committed,1);
    for y in 0..24 {
        assert_eq!(control.doc().current_plane().row(0,y,128),
            editor.doc().current_plane().row(0,y,128));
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
            refused: false,
            work: None,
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
