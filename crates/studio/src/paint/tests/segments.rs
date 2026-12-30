use super::*;

#[test]
fn restarted_8_and_16_bit_worker_keeps_one_undo_action_and_no_return_line(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut reference=None;
        for interrupt in [false,true]{
            let mut editor=Editor::new(Document::new(160,48,depth).unwrap());
            let mut paint=Paint::default();
            let mut time=Timing::default();
            paint.sharing=true;
            paint.action_results=Some(ActionResults::default());
            let spec=StrokeSpec{tool:Tool::Brush,seed:1,color:[42555,241,7143,65535],
                brush:Brush{size:6.,hardness:1.,pressure_size:false,..Default::default()}};
            let sample=|x,y,t|InkPoint::new(x,y,1.,t);
            assert!(paint.start(&mut editor,spec,sample(4.5,6.5,1000)));
            for i in 1..=20{
                paint.point(&mut editor,sample(4.5+i as f32*6.,6.5,1000+i*1000));
            }
            paint.resume_segment(&mut editor,sample(4.5,35.5,38000));
            paint.point(&mut editor,sample(70.5,35.5,45000));
            paint.release_at(&mut editor,sample(149.5,35.5,65000),Instant::now());
            if interrupt{paint.disconnect();}
            paint.finish_all(&mut editor,&mut time);
            let plane=editor.doc().current_plane();
            assert!(plane.pixel(40,6)[3]>0&&plane.pixel(140,35)[3]>0);
            assert!(plane.row(0,20,160).iter().all(|&c|c==[0;4]));
            let data:Vec<_>=(0..48).flat_map(|y|(0..160).map(move |x|plane.pixel(x,y))).collect();
            if let Some(old)=reference.take(){assert_eq!(data,old);}
            reference=Some(data);
            assert_eq!(paint.committed,1);
            assert!(paint.recorded.is_empty());
            let results=paint.action_results.take().unwrap();
            assert_eq!(results.strokes.len(),1);
            assert_eq!(results.strokes[0].1.gaps,[21]);
            assert!(editor.undo());
            assert_eq!(editor.doc().current_plane().pixel(40,6),[0;4]);
            assert_eq!(editor.doc().current_plane().pixel(140,35),[0;4]);
            assert!(!editor.undo());
        }
    }
}
