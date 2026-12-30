//! Hold the paint mailbox at a known boundary. For every interval compare
//! three projections: the previous state, the visible frame with feedback,
//! and a fresh projection after applying exactly the outstanding contacts.
//! A fourth render checks the actual handoff, including resident GPU pages.
use super::*;
use crate::timing::Timing;
use mousedraw_canvas::{InkPoint,StrokeSpec,Tool};

#[derive(Clone,Copy,Debug,Serialize,PartialEq,Eq)]
#[serde(rename_all="snake_case")]
enum Pen {
    Thin35,Thin79,Thin99,LowFlow,Soft,Textured,UnderMask,
    Pressure,FlatDeposit,Transfer,Opaque,Erase,Smudge,
}

impl Pen {
    fn spec(self,zoom:u32)->StrokeSpec{
        let medium=match self{
            Self::Textured=>Medium::Texture,
            Self::Erase=>Medium::Erase,
            Self::Smudge=>Medium::Smudge,
            _=>Medium::Pen
        };
        let (tool,mut b)=medium.brush(zoom);
        b.stabilization=0.;
        if medium==Medium::Pen{
            b.size=13.;
            b.opacity=match self{
                Self::Thin35=>0.35,
                Self::Thin99=>0.99,
                Self::Opaque|Self::UnderMask=>1.,
                _=>0.79
            };
        }
        match self{
            Self::LowFlow=>b.flow=0.041,
            Self::Soft=>{b.hardness=0.43;b.size=52.;}
            Self::Transfer=>{
                use mousedraw_ink::{Driver,InputSource};
                b.spacing=0.0625;
                b.flow=0.5;
                b.pressure_size=false;
                b.controls.opacity.push(Driver{source:InputSource::Pressure,..Driver::default()});
                b.controls.flow.push(Driver{source:InputSource::Speed,minimum:0.625,..Driver::default()});
            }
            Self::Pressure|Self::FlatDeposit=>{
                b.pressure_size=false;
                b.pressure_opacity=true;
                b.spacing=0.04;
                b.flow=0.51;
                if self==Self::FlatDeposit{
                    b.hardness=0.57;b.size=74.;b.flow=0.041;b.spacing=0.01;b.flat_deposit=true;
                }
            }
            _=>{}
        }
        StrokeSpec{tool,brush:b,color:[1234,7812,18871,65535],seed:83}
    }
    fn real_only(self)->bool{
        matches!(self,Self::Thin35|Self::Thin79|Self::Thin99|Self::LowFlow|Self::Soft|Self::Textured|Self::UnderMask|Self::Pressure)
    }
}

fn board(depth:Depth,pen:Pen)->Document{
    if pen==Pen::UnderMask{return Field::Masked.build(depth);}
    let mut doc=Field::Light.build(depth);
    let mut layer=Layer::empty(2,"Working layer");
    let [w,h]=SHEET;
    // Nonuniform substrate, including a hard colour change across a page.
    for y in 0..h{
        let row=(0..w).map(|x|{
            let stripe=if (x/32+y/64)%2==0{15800}else{47335};
            [stripe,13927+y*118,42943-x*67,51047].map(|v|fixture::word(depth,v))
        }).collect::<Vec<_>>();
        layer.pixels.blit([0,y],[w,1],&row,w);
    }
    doc.layers.push(layer);
    doc.active=2;
    doc.validate().unwrap();
    doc
}

#[derive(Default,Serialize)]
struct Differences {
    frames:u32,
    frames_with_feedback:u32,
    feedback_pixels:u64,
    changed_in_document:u64,
    extra_pixels:u64,
    under_minimum:u64,
    over_maximum:u64,
    peak_under:u8,
    peak_over:u8,
    max_error:u8,
    correction_sum:u64,
    missing_sum:u64,
}

impl Differences{
    fn add(&mut self,before:&[u8],live:&[u8],after:&[u8]){
        self.frames+=1;
        if live!=before{self.frames_with_feedback+=1;}
        for ((a,b),c) in before.chunks_exact(4).zip(live.chunks_exact(4)).zip(after.chunks_exact(4)){
            if a!=b{self.feedback_pixels+=1;}
            if a!=c{self.changed_in_document+=1;}
            if a==c&&a!=b{self.extra_pixels+=1;}
            let mut under=0;
            let mut over=0;
            for k in 0..3{
                under=under.max(a[k].min(c[k]).saturating_sub(b[k]));
                over=over.max(b[k].saturating_sub(a[k].max(c[k])));
                self.max_error=self.max_error.max(b[k].abs_diff(c[k]));
                self.correction_sum+=u64::from(b[k].abs_diff(c[k]));
                self.missing_sum+=u64::from(a[k].abs_diff(c[k]));
            }
            self.under_minimum+=u64::from(under>2);
            self.over_maximum+=u64::from(over>2);
            self.peak_under=self.peak_under.max(under);
            self.peak_over=self.peak_over.max(over);
        }
    }
}

// Reverse over the strongest portion of the stroke at lower pressure.
// Cross x=128, x=256 and y=128 with multiple pending samples per packet.
fn contact(i:usize)->InkPoint{
    let t=if i<=14{i}else{28-i};
    InkPoint::new(
        107.25+t as f32*12.25,
        132.75+((t as f32)*0.64).sin()*18.,
        if i<=14{0.93}else if i==21{0.56}else{0.28},
        i as u64*4167,
    )
}

fn check_frame(a:&[u8],b:&[u8],pen:Pen,zoom:u32,at:usize,what:&str){
    if let Some(index)=a.iter().zip(b).position(|(v,w)|v!=w){
        let pixel=index/4;
        panic!("{pen:?}, {zoom}% at {at}: {what} at ({},{}), channel {}, {} vs {}",
            pixel%FRAME[0]as usize,pixel/FRAME[0]as usize,index%4,a[index],b[index]);
    }
}

fn sweep(pair:&mut Pair,depth:Depth,pen:Pen,zoom:u32,turned:bool)->Value{
    let spec=pen.spec(zoom);
    let mut view=pose(0,false,false);
    view.zoom=zoom as f32*0.01;
    if turned{
        view.pan=vec2(-0.31,2.57);
        view.radians=0.371;
        view.mirror=depth==Depth::Eight;
    }
    let mut display=Editor::new(board(depth,pen));
    let mut direct=Editor::new(display.doc().clone());
    let mut paint=Paint::default();
    let mut timing=Timing::default();
    let mut diff=Differences::default();
    let mut reused=0u64;
    let mut at=0;
    for end in [0,2,5,8,11,14,16,19,20,21]{
        // Keeping an active Navigation atlas on some packets also checks
        // the transition to the normal projection when motion settles.
        let moving=turned&&end<=8;
        let (base,_)=pair.draw(display.doc(),&view,moving,true);
        for i in at..=end{
            let pt=contact(i);
            if i==0{
                assert!(paint.start(&mut display,spec.clone(),pt));
                assert!(direct.begin(spec.clone()));
                direct.push(pt);
            }else if i==21{
                paint.release_at(&mut display,pt,Instant::now());
                assert!(direct.end_at(pt));
            }else{
                paint.point(&mut display,pt);
                direct.push(pt);
            }
        }
        at=end+1;
        // No synthetic extrapolation on the opaque pen here. Its genuine
        // unacknowledged input remains visible. For all other tools request
        // prediction to catch any accidental reintroduction of a lead.
        let (live,_)=pair.render(display.doc(),&view,moving,false,Some((&paint,pen!=Pen::Opaque)));
        if pen.real_only(){check_frame(&base,&live,pen,zoom,end,"painted twice");}
        let deadline=Instant::now()+Duration::from_secs(10);
        while paint.backlog()>0 || end==21&&paint.busy(){
            assert!(Instant::now()<deadline,"stalled at {pen:?} / {end}");
            paint.poll(&mut display,&mut timing);
            std::thread::yield_now();
        }
        let (after,stats)=pair.render(display.doc(),&view,moving,false,Some((&paint,pen!=Pen::Opaque)));
        let (expected,other)=pair.draw(direct.doc(),&view,moving,true);
        assert_eq!(stats.level,other.level);
        check_frame(&after,&expected,pen,zoom,end,"acknowledged frame");
        diff.add(&base,&live,&expected);
        reused+=u64::from(stats.reused_tiles);
    }
    assert_eq!(paint.committed,1);
    assert!(!display.drawing());
    assert!(drive::compare(direct.doc(),display.doc())>0);
    assert!(diff.changed_in_document>0,"invisible test stroke {pen:?}, {zoom}%");
    if !pen.real_only(){
        assert!(diff.frames_with_feedback>0,"feedback missing for {pen:?} at {zoom}% {depth:?}");
        assert!(diff.max_error<=2,"{pen:?} at {zoom}% {depth:?} peak error {}",diff.max_error);
    }
    json!({"pen":pen,"depth":depth,"zoom":zoom,"turned":turned,"mirror":view.mirror,
        "tool_is_brush":spec.tool==Tool::Brush,"real_only":pen.real_only(),"retained_pages":reused,"diff":diff})
}

#[test]
#[ignore="explicit Vulkan readback of unacknowledged and committed stroke frames"]
fn synthetic_stroke_handoff(){
    let mut pair=Pair::new();
    let mut scenes=Vec::new();
    for pen in [Pen::Thin35,Pen::Thin79,Pen::Thin99,Pen::LowFlow,Pen::Soft,Pen::Textured,Pen::UnderMask,
        Pen::Pressure,Pen::FlatDeposit,Pen::Transfer,Pen::Opaque,Pen::Erase,Pen::Smudge]{
        for depth in [Depth::Eight,Depth::Sixteen]{
            for (zoom,turned) in [(100,false),(100,true),(200,true),(50,true),(25,true),(15,true),(10,true),(5,true)]{
                let row=sweep(&mut pair,depth,pen,zoom,turned);
                println!("{row}");
                scenes.push(row);
            }
        }
    }
    let mut crossings=Vec::new();
    for depth in [Depth::Eight,Depth::Sixteen]{
        for pen in [Pen::Opaque,Pen::Erase]{
            crossings.push(long_crossing(&mut pair,depth,pen));
        }
    }
    let data=json!({"schema":2,"surface":FRAME,"sheet":SHEET,"crossings":crossings,
        "scope":"Synthetic RGBA8 software adapter readbacks before and after adopting a real raster worker response. No display or stylus timing.",
        "scenes":scenes});
    serde_json::to_writer_pretty(std::fs::File::create_new("handoff-report.json").unwrap(),&data).unwrap();
}

// Spend more than the full 1,536-contact cache away from the first
// contour. Return to the original antialiased edge in the *same* stroke,
// traverse it exactly, and then extend it onto untouched paper.
fn long_crossing(pair:&mut Pair,depth:Depth,pen:Pen)->Value{
    let mut spec=pen.spec(100);
    spec.brush.pressure_size=false;
    assert!(spec.brush.continuous(spec.tool));
    let mut showing=Editor::new(board(depth,pen));
    let mut truth=Editor::new(showing.doc().clone());
    let mut paint=Paint::default();
    let mut timing=Timing::default();
    let pt=|x:f32,y:f32,i:u64|InkPoint::new(x,y,0.82,4167*i);
    let anchor=pt(91.25,104.55,0);
    assert!(paint.start(&mut showing,spec.clone(),anchor));
    assert!(truth.begin(spec));
    truth.push(anchor);
    let flush=|p:&mut Paint,e:&mut Editor,t:&mut Timing|{
        let deadline=Instant::now()+Duration::from_secs(15);
        while p.backlog()>0{
            p.poll(e,t);
            assert!(Instant::now()<deadline);
            std::thread::yield_now();
        }
    };
    for i in 1..=2080{
        let p=if i<=32{
            pt(91.25+i as f32*5.,104.55,i)
        }else{
            let triangle=((i%120)as f32-60.).abs();
            pt(101.25+triangle*2.,211.375,i)
        };
        if i==33{
            truth.start_segment();
            paint.resume_segment(&mut showing,p);
        }else{paint.point(&mut showing,p);}
        truth.push(p);
        if i%128==0{flush(&mut paint,&mut showing,&mut timing);}
    }
    flush(&mut paint,&mut showing,&mut timing);
    let mut diff=Differences::default();
    for (n,x) in [91.25,151.25,231.25,321.25].into_iter().enumerate(){
        let p=pt(x,104.55,2081+n as u64);
        if n==0{
            truth.start_segment();
            paint.resume_segment(&mut showing,p);
        }else{paint.point(&mut showing,p);}
        truth.push(p);
        for zoom in [100,200,15,5]{
            let mut v=pose(0,false,false);
            v.radians=if zoom==100{0.}else{0.371};
            v.mirror=depth==Depth::Eight;
            v.zoom=zoom as f32 / 100.;
            let (a,_)=pair.draw(showing.doc(),&v,false,true);
            let (b,_)=pair.render(showing.doc(),&v,false,false,Some((&paint,false)));
            let (c,_)=pair.draw(truth.doc(),&v,false,true);
            if n==3 && zoom==100{assert!(a!=b,"long {pen:?} feedback dropped");}
            diff.add(&a,&b,&c);
            assert!(diff.max_error<=2,"{depth:?} {pen:?} {zoom}% crossing {n}: {}",diff.max_error);
        }
        flush(&mut paint,&mut showing,&mut timing);
        let v=pose(0,false,false);
        let (after,_)=pair.render(showing.doc(),&v,false,false,Some((&paint,false)));
        let (expected,_)=pair.draw(truth.doc(),&v,false,true);
        check_frame(&after,&expected,pen,100,n,"late crossing");
    }
    paint.finish_all(&mut showing,&mut timing);
    assert!(truth.end());
    assert_eq!(paint.committed,1);
    assert!(drive::compare(truth.doc(),showing.doc())>0);
    json!({"pen":pen,"depth":depth,"samples":2085,"diff":diff})
}
