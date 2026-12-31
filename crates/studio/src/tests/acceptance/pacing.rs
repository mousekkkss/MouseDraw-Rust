//! Measure when a real worker prefix reaches the document used to prepare
//! a UI frame. Real wall time, simulated event and frame schedules. No swap
//! chain, graphics queue, display, stylus, network or user-derived data.
use super::*;
use crate::shell::Mode;
use fixture::Stroke;
use mousedraw_canvas::Editor;
use std::{fs::File,thread};

const HZ:[u32;6]=[60,90,120,144,165,240];
const TRACES:[(Medium,u32);8]=[
    (Medium::Pen,100),(Medium::Pen,100),(Medium::Marker,25),(Medium::Texture,15),
    (Medium::Smudge,10),(Medium::Wide512,10),(Medium::Erase,50),(Medium::Paper640,5),
];
fn plan(depth:Depth)->Vec<Stroke>{
    TRACES.into_iter().enumerate().map(|(i,(tool,zoom))|{
        let case=Case{sheet:None,tool,zoom,depth,epoch:i,mixed:false};
        let mut stroke=fixture::strokes(case,0).into_iter().nth(i).unwrap();
        if tool==Medium::Pen{
            stroke.spec.brush.size=13.;
            stroke.spec.brush.opacity=if i==0{0.79}else{1.};
        }
        stroke
    }).collect()
}

fn reference(depth:Depth,lines:&[Stroke])->Document{
    let mut e=Editor::new(fixture::scene(depth,SIZE));
    for s in lines{
        assert!(e.begin(s.spec.clone()));
        for &p in &s.samples[..SAMPLES-1]{e.push(p);}
        e.end_at(s.samples[SAMPLES-1]);
    }
    e.doc().clone()
}

fn wait(due:Instant){
    if let Some(delay)=due.checked_duration_since(Instant::now()){
        thread::sleep(delay);
    }
}
fn prepare(d:&mut Desk,hz:u32){
    let (out,_)=d.run(Duration::from_secs_f64(d.now+1./f64::from(hz)));
    std::hint::black_box(d.context.tessellate(out.shapes,out.pixels_per_point));
}

fn replay(depth:Depth,hz:u32,lines:&[Stroke],expected:&Document,overlap:bool,batched:bool,packet:bool)->Value{
    let mut d=crate::tests::desk(batched,if batched{[2560,1600]}else{[1600,940]});
    if batched{d.ppp=2.;}
    d.gallery.open=false;
    d.gpu_enabled=true;
    d.paint.overlap_frames=overlap;
    d.event(crate::Event::RefreshHz(hz as f32));
    d.editor=Editor::new(fixture::scene(depth,SIZE));
    d.view=crate::View::new(SIZE);
    d.choose_layout(if batched{Mode::Sketch}else{Mode::Desktop});
    for _ in 0..5{prepare(&mut d,hz);}
    let mut timers=Timers::default();
    let mut modes:[Timers;8]=Default::default();
    let mut last_camera=None;
    let mut accepted=Vec::new();
    let mut received=Vec::new();
    let mut frames=0u64;
    let mut no_wait=0u64;
    let mut behind=0usize;
    let mut peak=0usize;
    let mut slow=0;
    let mut busy=0;
    let mut fresh=0;
    let mut contacts=0usize;
    let mut pending_preprojection=0usize;
    let mut skipped=0;
    let start=Instant::now();
    let interval=Duration::from_secs_f64(1./f64::from(hz));
    let mut deadline=start;
    let mut next=0;
    let count=lines.len()*SAMPLES;
    while next<count || d.paint.busy(){
        assert!(start.elapsed()<Duration::from_secs(30),"raster stalled");
        let before=next;
        while next<count {
            let i=next/SAMPLES;
            let j=next%SAMPLES;
            let p=lines[i].samples[j];
            let due=start+Duration::from_micros(p.time_us);
            if due>deadline{break;}
            wait(if batched{deadline}else{due});
            let now=Instant::now();
            timers.time("delivered_after_sample",now.saturating_duration_since(due));
            received.push(now);
            let zoom=TRACES[i].1;
            if last_camera!=Some(zoom){
                d.view.fitted=false;
                d.view.zoom=zoom as f32/100.;
                d.view.radians=0.087;
                last_camera=Some(zoom);
            }
            if j==0{
                assert!(d.paint.start(&mut d.editor,lines[i].spec.clone(),p));
            }else if j==SAMPLES-1{
                d.paint.release_at(&mut d.editor,p,now);
            }else{
                d.paint.point(&mut d.editor,p);
            }
            if packet&&!batched{
                d.paint.packet_complete(&mut d.editor,&mut d.timing,Instant::now());
            }
            timers.since("submit_input",now);
            next+=1;
        }
        wait(deadline);
        let intake=Instant::now();
        if packet&&batched&&next!=before{
            d.paint.packet_complete(&mut d.editor,&mut d.timing,intake);
        }
        timers.time("frame_schedule_lateness",intake.saturating_duration_since(deadline));
        d.paint.before_acquire(&mut d.editor,&mut d.timing);
        let wait_begin=Instant::now();
        if batched{thread::sleep(Duration::from_micros(800));}
        let work=Instant::now();
        prepare(&mut d,hz);
        let ready=Instant::now();
        let cpu=wait_begin.duration_since(intake)+ready.duration_since(work);
        d.resources.frame_ms=cpu.as_secs_f32()*1000.;
        timers.time("intake_layout_tessellation",cpu);
        if batched{timers.time("simulated_wait",work.duration_since(wait_begin));}
        slow+=usize::from(cpu>interval);
        let backlog=d.paint.backlog();
        assert!(backlog<=next);
        let applied=next-backlog;
        assert!(applied>=accepted.len());
        while accepted.len()<applied {
            let j=accepted.len();
            let delay=ready.duration_since(received[j]);
            let key=match j%SAMPLES{0=>"down",n if n==SAMPLES-1=>"lift",_=>"move"};
            timers.time(key,delay);
            modes[j/SAMPLES].time(key,delay);
            accepted.push(delay);
        }
        frames+=1;
        no_wait+=u64::from(backlog==0);
        behind+=backlog;
        peak=peak.max(backlog);
        if next>before{
            busy+=1;
            fresh+=usize::from(backlog==0);
            contacts+=next-before;
            pending_preprojection+=backlog;
        }
        deadline+=interval;
        while deadline+interval<ready{
            deadline+=interval;
            skipped+=1;
        }
    }
    assert_eq!(contacts,count);
    assert_eq!(accepted.len(),count);
    assert_eq!(d.paint.committed,lines.len()as u64);
    let pages=drive::compare(expected,d.editor.doc());
    let per_trace=TRACES.iter().enumerate().map(|(i,(tool,zoom))|json!({
        "tool":tool,"zoom":zoom,"opacity":lines[i].spec.brush.opacity,
        "duration_ns":modes[i].report()
    })).collect::<Vec<_>>();
    json!({"depth":depth,"hz":hz,"events":count,"batched":batched,"overlap":overlap,"packet":packet,
        "verified_pages":pages,"duration_ns":timers.report(),"frames":frames,"slow_cpu":slow,
        "missed_intervals":skipped,"all_clear":no_wait,"sum_pending":behind,"peak_pending":peak,
        "with_input":busy,"clear_with_input":fresh,"sum_pending_with_input":pending_preprojection,
        "per_trace":per_trace})
}

#[test]
#[ignore="manual release comparison with synthetic frame clocks"]
fn synthetic_prefix_pacing(){
    let mut results=Vec::new();
    let compare_packets=std::env::var("MOUSEDRAW_CASE").as_deref()==Ok("packet");
    for depth in [Depth::Eight,Depth::Sixteen]{
        let lines=plan(depth);
        let expected=reference(depth,&lines);
        for (i,hz) in HZ.into_iter().enumerate(){
            for batched in [false,true]{
                let first=(i%2==0)^batched^(depth==Depth::Sixteen);
                for optimized in [first,!first]{
                    let overlap=compare_packets||optimized;
                    let packet=compare_packets&&optimized;
                    let data=replay(depth,hz,&lines,&expected,overlap,batched,packet);
                    println!("verified {depth:?} {hz}Hz batch={batched} overlap={overlap} packet={packet} clear {}/{}",
                        data["clear_with_input"],data["with_input"]);
                    results.push(data);
                }
            }
        }
    }
    let info=json!({"schema":1,"results":results,"compare_packets":compare_packets,"sample_interval_us":STEP,"stroke_period_us":PERIOD,
        "scope":"host input submission through end of first tessellated frame with worker prefix adopted",
        "unbatched":"desktop, independent sample times, no simulated acquisition delay",
        "batched":"sketch, samples grouped at frame time, simulated acquisition sleep 800 us",
        "excluded":["GPU submission","transient preview","display","OS input queue","physical pen"]});
    serde_json::to_writer_pretty(File::create_new("pacing-report.json").unwrap(),&info).unwrap();
}
