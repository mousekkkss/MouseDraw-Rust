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

// The first five points occupy the two ordinary movement packets. Both the
// second packet and the release have gaps, so the previous scheduler used
// scalar deposits for all three. This also exercises the 64-sample fence.
struct Hatch {
    doc: Document,
    spec: StrokeSpec,
    points: Vec<InkPoint>,
    gaps: Vec<usize>,
    up: InkPoint,
}

impl Hatch {
    fn new(depth: Depth, size: u32, lines: usize) -> Self {
        let heavy = size > 224;
        let (w,h) = if heavy { (671,397) } else { (291,203) };
        let mut doc = Document::new(w,h,depth).unwrap();
        for y in 8..h-9 {
            doc.active_mut().pixels.row_mut(128,y,w)
                .fill([659,19372,57319,(109*y) as u16]);
        }
        let mut brush = Brush {
            size: size as f32, opacity: 0.79, flow: 0.21, hardness: 0.53,
            spacing: if heavy { 0.087 } else { 0.24 },
            stabilization: 0.14, pressure_size: true, ..Default::default()
        };
        if size != 256 {
            brush.texture = mousedraw_ink::Texture::new(7,5,(0u16..35)
                .map(|i| i.wrapping_mul(8821)).collect());
            brush.texture_strength=0.64;
            brush.texture_angle=0.25;
        }
        let spec=StrokeSpec {tool:Tool::Brush,seed:37,color:[1303,44449,215,65535],brush};
        assert!(spec.brush.supports_round_packets(spec.color));
        let mut points=Vec::new();
        let mut gaps=Vec::new();
        for line in 0..lines {
            if line>0 {gaps.push(points.len());}
            let count=if line==0 {4} else {8};
            for i in 0..count {
                let t=i as f32/(count-1) as f32;
                let y=21.25+line as f32 * (h-60) as f32 / lines as f32;
                let x=if heavy {127.75+315.*t} else {76.25+114.*t};
                let pressure=if heavy {0.38 + t * 0.44} else {0.15 + t * 0.18};
                let mut p=InkPoint::new(x,y+t*12.,pressure,1700+points.len() as u64*350);
                p.tilt_x=0.17*t;
                p.tilt_y=-0.29*t;
                p.azimuth=1.45*t;
                points.push(p);
            }
        }
        let last=*points.last().unwrap();
        let up=InkPoint{x:last.x+28.5,y:last.y+2.,time_us:last.time_us+1211,pressure:0.07,..last};
        Self{doc,spec,points,gaps,up}
    }

    fn advance(&self, editor:&mut Editor, from:usize, to:usize){
        for i in from..to {
            if self.gaps.contains(&i) {editor.start_segment();}
            editor.push(self.points[i]);
        }
    }

    fn reference(&self) -> Tiles {
        let mut editor=Editor::new(self.doc.clone());
        assert!(editor.begin(self.spec.clone()));
        self.advance(&mut editor,0,self.points.len());
        assert!(editor.end_at(self.up));
        editor.doc().current_plane().clone()
    }

    fn send(&self, paint:&mut Paint, editor:&mut Editor) {
        assert!(paint.start(editor,self.spec.clone(),self.points[0]));
        for (i,&p) in self.points.iter().enumerate().skip(1) {
            if self.gaps.contains(&i) {paint.resume_segment(editor,p);}
            else {paint.point(editor,p);}
        }
    }
}

fn same_hatch(a:&Tiles,b:&Tiles) {
    assert_eq!(a.len(),b.len());
    for (key,page) in a.iter() {
        assert!(b.tile(key).is_some_and(|p| p.pixels()==page.pixels()), "unequal tile {key:?}");
    }
}

#[test]
fn gapped_packets_publish_every_prefix_and_discard_cancelled_tiles() {
    use crate::dry::{Input,Pair};
    use std::sync::Arc;
    let mut pair=Pair::default();
    pair.switch(true);
    for depth in [Depth::Eight,Depth::Sixteen] {
        let h=Hatch::new(depth,224,11);
        let samples=Arc::new(h.points.clone());
        let packet=|start,count,end|Input{
            samples:samples.clone(),start,offset:start,count,gaps:h.gaps.clone(),end,ticket:None,
        };
        assert!(pair.begin(&h.doc,&h.spec));
        let partial=pair.render(packet(0,12,None)).unwrap();
        let ticket=Arc::new(());
        let stale=Input{ticket:Some(Arc::downgrade(&ticket)),..packet(12,72,Some(Some(h.up)))};
        drop(ticket);
        assert!(pair.render(stale).is_none());
        assert!(!pair.active());
        let mut editor=Editor::new(h.doc.clone());
        assert!(editor.begin(h.spec.clone()));
        assert!(pair.begin(&h.doc,&h.spec));
        let mut start=0;
        for stop in [4,12,15,84] {
            h.advance(&mut editor,start,stop);
            let sealed=(stop==h.points.len()).then(||editor.end_at(h.up));
            let frame=pair.render(packet(start,stop-start,sealed.map(|_|Some(h.up)))).unwrap();
            assert_eq!(frame.sealed,sealed);
            same_hatch(editor.doc().current_plane(),&frame.image);
            if stop==12 {same_hatch(&partial.image,&frame.image);}
            start=stop;
        }
        assert!(!pair.active());
    }
}

#[test]
fn wide_hatch_queue_keeps_pressure_tilt_real_release_one_record_and_one_undo() {
    for depth in [Depth::Eight,Depth::Sixteen] {
        let h=Hatch::new(depth,224,10);
        let reference=h.reference();
        for mode in [2,3] {
            let mut paint=Paint::paired_worker(mode);
            let mut editor=Editor::new(h.doc.clone());
            paint.sharing=true;
            paint.action_results=Some(ActionResults::default());
            h.send(&mut paint,&mut editor);
            paint.cancel(&mut editor);
            same_hatch(h.doc.current_plane(),editor.doc().current_plane());
            h.send(&mut paint,&mut editor);
            paint.release_at(&mut editor,h.up,Instant::now());
            paint.finish_all(&mut editor,&mut Timing::default());
            assert_eq!(paint.committed,1);
            assert!(paint.recorded.is_empty());
            let results=paint.action_results.take().unwrap();
            assert_eq!(results.strokes.len(),1);
            let record=&results.strokes[0].1;
            assert!(record.release);
            assert_eq!(record.gaps,h.gaps);
            assert_eq!(record.points.len(),h.points.len()+1);
            assert_eq!(&record.points[..h.points.len()],&h.points);
            assert_eq!(record.points.last(),Some(&h.up));
            same_hatch(&reference,editor.doc().current_plane());
            assert!(editor.undo());
            same_hatch(h.doc.current_plane(),editor.doc().current_plane());
            assert!(!editor.undo());
            assert!(editor.redo());
            same_hatch(&reference,editor.doc().current_plane());
        }
    }
}

#[test]
#[ignore="paired release worker timings, no UI or presentation clock"]
fn paired_hatch_delivery() {
    let mut workers=[Paint::paired_worker(0),Paint::paired_worker(2)];
    for depth in [Depth::Eight,Depth::Sixteen] {
        for size in [256,640] {
            let h=Hatch::new(depth,size,8);
            let reference=h.reference();
            let mut after_up=[Vec::new(),Vec::new()];
            let mut total=[Vec::new(),Vec::new()];
            for cycle in 0..13 {
                for step in 0..2 {
                    let i=(step+cycle)%2;
                    let paint=&mut workers[i];
                    let mut editor=Editor::new(h.doc.clone());
                    let mut timing=Timing::default();
                    let begin=Instant::now();
                    h.send(paint,&mut editor);
                    let front=paint.trails.front().unwrap();
                    assert_eq!((front.in_flight,front.sent),(2,5));
                    let release=Instant::now();
                    paint.release_at(&mut editor,h.up,release);
                    paint.finish_all(&mut editor,&mut timing);
                    let done=Instant::now();
                    assert!(paint.worker_available());
                    same_hatch(&reference,editor.doc().current_plane());
                    if cycle>=2 {
                        after_up[i].push(done.duration_since(release).as_nanos());
                        total[i].push(done.duration_since(begin).as_nanos());
                    }
                }
            }
            for t in after_up.iter_mut().chain(total.iter_mut()) {t.sort_unstable();}
            println!("measurement hatch size={size} depth={depth:?} lines=8 samples={} repetitions=11 reference_up_p50_ns={} optimized_up_p50_ns={} reference_up_p95_ns={} optimized_up_p95_ns={} reference_total_p50_ns={} optimized_total_p50_ns={} reference_total_p95_ns={} optimized_total_p95_ns={}",
                h.points.len()+1,after_up[0][5],after_up[1][5],after_up[0][10],after_up[1][10],
                total[0][5],total[1][5],total[0][10],total[1][10]);
        }
    }
}
