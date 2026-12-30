use super::*;

#[test]
fn isolated_directional_tap_is_stable_across_worker_restarts_tail_replay_and_history(){
    use mousedraw_ink::{Contact,Sampling};
    let read=|editor:&Editor| {
        let plane=editor.doc().current_plane();
        (0..48).flat_map(|y|(0..160).map(move |x|plane.pixel(x,y))).collect::<Vec<_>>()
    };
    for depth in [Depth::Eight,Depth::Sixteen]{
        for taper_end in [0.,7.] {
            let mut reference=None;
            for mode in 0..3 {
                let mut editor=Editor::new(Document::new(160,48,depth).unwrap());
                let mut paint=Paint::default();
                let mut time=Timing::default();
                if mode==2 {paint.disconnect();}
                paint.sharing=true;
                paint.action_results=Some(ActionResults::default());
                let spec=StrokeSpec {
                    tool:Tool::Brush,seed:73,color:[8226,2187,60217,65535],
                    brush:Brush {
                        size:14., hardness:1., pressure_size:false, follow_initial:true,
                        ratio:0.25, spacing:0.08, opacity:0.79, flow:0.43, taper_end,
                        sampling:Sampling::Legacy,contact:Contact::Legacy,..Default::default()
                    }
                };
                let tap=InkPoint::new(13.5,20.5,0.9,1000);
                let turn=InkPoint::new(129.5,4.5,0.2,4000);
                let end=InkPoint::new(129.5,39.5,0.1,12000);
                assert!(paint.start(&mut editor,spec,tap));
                paint.resume_segment(&mut editor,turn);
                for i in 1..=20 {
                    paint.point(&mut editor,InkPoint::new(
                        129.5,4.5+1.5*i as f32,0.4+0.02*i as f32,4000+250*i));
                }
                paint.release_at(&mut editor,end,Instant::now());
                if mode==1 {paint.disconnect();}
                paint.finish_all(&mut editor,&mut time);
                assert_eq!(paint.committed,1);
                assert!(paint.recorded.is_empty());
                let capture=paint.action_results.take().unwrap();
                assert_eq!(capture.strokes.len(),1);
                assert_eq!(capture.strokes[0].1.gaps,[1]);
                let pixels=read(&editor);
                assert!(pixels[20*160+18][3]>0);
                assert_eq!(pixels[25*160+13][3],0);
                assert!(pixels[22*160+129][3]>0);
                assert!(pixels.chunks_exact(160).all(|r|r[24..115].iter().all(|c|c[3]==0)));
                if let Some(prior)=&reference {assert_eq!(&pixels,prior);}
                assert!(editor.undo());
                assert!(read(&editor).iter().all(|c|*c==[0;4]));
                assert!(!editor.undo());
                assert!(editor.redo());
                assert_eq!(read(&editor),pixels);
                reference=Some(pixels);
            }
        }
    }
}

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
