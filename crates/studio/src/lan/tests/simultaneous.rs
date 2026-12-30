//! Three separate desks, raster workers, encrypted loopback sockets and
//! independent local documents. No route discovery or external server.
use super::*;
use mousedraw_delta::digest;
use serde_json::{json,Value};

const N:usize=50;
const STREAK:usize=3;
const ROUNDS:usize=16;
const PEERS:usize=3;
const SIZE:[u32;2]=[5760,3240];
const BUDGET:usize=128<<20;

struct Pass{spec:StrokeSpec,points:[InkPoint;N]}
fn pass(depth:Depth,row:usize,participant:usize)->Pass{
    // Every fourth row is identical on all devices. Its partial opacity
    // makes two, three and four applications observably distinct. Elsewhere
    // separate lines from each desk can share the same storage block.
    let together=row%4==1;
    let id=if together{0}else{participant};
    let band=(row*PEERS+id)as f32;
    let color=match id {
        0=>[59317,2756,22157,65535],
        1=>[3789,50613,6855,65535],
        _=>[9951,15238,56903,65535],
    }.map(|v:u16|if depth==Depth::Eight{((u32::from(v)+128)/257*257)as u16}else{v});
    let brush=Brush{size:13.,opacity:if together{0.57}else{0.79},
        hardness:if row%5==3{0.47}else{1.},stabilization:0.,pressure_size:true,
        ..Brush::studio_default(Tool::Brush)};
    let points=std::array::from_fn(|i|{
        let t=i as f32/(N-1)as f32;
        let theta=std::f32::consts::TAU*t;
        let x=if row%2==1{1.-t}else{t};
        let mut p=InkPoint::new(2732.25+318.*x,58.+21.*band+1.6*theta.sin(),
            0.64+0.33*(theta*0.5).sin(),row as u64*225_000+i as u64*4167);
        p.tilt_x=theta.cos()*0.127;
        p.tilt_y=theta.sin()*0.37;
        p.azimuth=theta;
        p
    });
    Pass{spec:StrokeSpec{tool:Tool::Brush,color,brush,seed:1+row as u64*7+id as u64},points}
}
fn direct(e:&mut Editor,p:&Pass){
    assert!(e.begin(p.spec.clone()));
    for &v in &p.points[..N-1]{e.push(v);}
    assert!(e.end_at(p.points[N-1]));
}

#[test]
fn overlapping_traces_detect_one_missing_or_extra_application_and_nonoverlap_commutes(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut a=Editor::new(Document::new(SIZE[0],SIZE[1],depth).unwrap());
        let mut b=Editor::new(a.doc().clone());
        let mut hashes=std::collections::BTreeSet::new();
        for i in 0..4{
            direct(&mut a,&pass(depth,1,i%PEERS));
            let pixel=a.doc().active_layer().pixels.pixel(2891,121);
            assert!(pixel[3]>0);
            assert!(hashes.insert(pixel));
        }
        for i in 0..4{direct(&mut b,&pass(depth,1,0));}
        for i in 0..PEERS{
            direct(&mut a,&pass(depth,2,i));
            direct(&mut b,&pass(depth,2,PEERS-1-i));
        }
        assert_eq!(digest(a.doc()).unwrap(),digest(b.doc()).unwrap());
    }
}

#[derive(Default)]
struct Observation {
    max_samples:usize,
    max_pending:usize,
    bytes:usize,
    blocked:usize,
    submit:Vec<u64>,
    visible:Vec<u64>,
}
fn micros(t:Instant)->u64{t.elapsed().as_micros()as u64}
fn distribution(mut v:Vec<u64>)->Value{
    v.sort_unstable();
    let rank=|p:usize|v[(p*v.len()).div_ceil(100)-1];
    json!({"n":v.len(),"p50":rank(50),"p95":rank(95),"p99":rank(99),"max":rank(100)})
}
fn pump(ds:&mut[Desk],o:&mut Observation){
    for d in ds{
        o.max_samples=o.max_samples.max(d.paint.backlog());
        let now=Instant::now();
        d.paint.poll(&mut d.editor,&mut d.timing);
        d.tick_lan();
        o.submit.push(micros(now));
        let s=state(d);
        assert!(!s.local_conflict&&s.conflict.is_none(),"unexpected merge conflict");
        o.max_pending=o.max_pending.max(s.stats.pending);
        o.bytes=o.bytes.max(s.stats.queued_bytes);
        o.blocked+=usize::from(s.congested);
    }
}
fn check_saved(d:&Desk,reference:&Document){
    let ctx=mousedraw_workset::Context::standalone();
    let bytes=mousedraw_mds::encode_embedded(d.editor.doc(),BUDGET,&ctx).unwrap();
    let restored=mousedraw_mds::decode_with_limit(&bytes,BUDGET,&ctx).unwrap();
    assert_eq!(digest(&restored).unwrap(),digest(reference).unwrap());
    for (xy,page) in reference.active_layer().pixels.iter(){
        assert!(restored.active_layer().pixels.tile(xy).unwrap().pixels()==page.pixels());
    }
}
fn burst(ds:&mut[Desk],o:&mut Observation,lines:&[[Pass;PEERS]])->Instant{
    let mut lifted=None;
    for pass in lines{
        // Interleave every sample across the three desks. Do not wait for
        // an acknowledgement, UI re-draw or an earlier stroke to finish.
        for k in 0..N{
            for (d,p) in ds.iter_mut().zip(pass){
                let v=p.points[k];
                if k==0{
                    assert!(d.paint.start(&mut d.editor,p.spec.clone(),v));
                }else if k+1==N{
                    let now=Instant::now();
                    d.paint.release_at(&mut d.editor,v,now);
                    lifted=Some(now);
                }else{
                    d.paint.point(&mut d.editor,v);
                }
            }
            if k%6==0||k+1==N{pump(ds,o);}
        }
    }
    lifted.unwrap()
}

fn exercise(depth:Depth)->Value{
    let mut expected=Editor::new(Document::new(SIZE[0],SIZE[1],depth).unwrap());
    expected.set_history_limit(4<<20,2);
    let mut ds=connected_with(PEERS-1,Policy::default(),None,Some(expected.doc().clone()));
    let keys:Vec<_>=ds.iter().map(|d|d.projects.current.key).collect();
    let mut o=Observation::default();
    let mut offline=Vec::new();
    let mut reopens=0;
    let mut exact=0;
    for round in 0..ROUNDS{
        let lines:Vec<_>=(0..STREAK).map(|j|
            std::array::from_fn(|i|pass(depth,round*STREAK+j,i))).collect();
        for line in &lines{for p in line{direct(&mut expected,p);}}
        let wanted=digest(expected.doc()).unwrap();
        let revision=((round+1)*STREAK*PEERS)as u64;
        let disconnect=match round{3|12=>Some(1),8|14=>Some(2),_=>None};
        if let Some(i)=disconnect{
            assert!(ds[i].lan.command(Cmd::Break));
            poll(&mut ds,|all|state(&all[i]).connected==0&&state(&all[0]).connected==1);
        }
        let lifted=burst(&mut ds,&mut o,&lines);
        loop{
            pump(&mut ds,&mut o);
            if ds.iter().all(|d|{
                let s=state(d);
                assert!(s.stats.revision<=revision,"unexpected extra revision");
                !d.paint.busy()&&s.stats.revision==revision&&s.stats.pending==0
            }) && ds.iter().all(|d|digest(d.editor.doc()).unwrap()==wanted){break;}
            if lifted.elapsed()>Duration::from_secs(35){
                for d in &ds{
                    let s=state(d);
                    eprintln!("round {round} connected {} rev {} pending {} local {} exact {}",
                        s.connected,s.stats.revision,s.stats.pending,d.paint.committed,
                        digest(d.editor.doc()).unwrap()==wanted);
                }
                panic!("failed to reach the expected revision and pixels");
            }
            thread::sleep(Duration::from_millis(1));
        }
        let span=micros(lifted);
        if disconnect.is_some(){offline.push(span);}else{o.visible.push(span);}
        for (i,d) in ds.iter().enumerate(){
            assert_eq!(d.projects.current.key,keys[i]);
            assert_eq!(d.paint.committed,((round+1)*STREAK)as u64);
            assert!(d.paint.recorded.is_empty());
            assert_eq!(d.editor.doc().stored_tiles(),expected.doc().stored_tiles());
            assert_eq!(state(d).stats.conflicts,0);
            exact+=1;
            if round%4==3{
                check_saved(d,expected.doc());
                reopens+=1;
            }
        }
        println!("{depth:?} loopback revision {revision} exact, offline={} final lift to observed agreement {span} us",
            disconnect.is_some());
    }
    let totals=ds.iter().map(|d|{
        let s=state(d);
        json!({"revision":s.stats.revision,"bytes_sent":s.sent,"bytes_received":s.received,
            "retries":s.stats.retries,"repairs":s.stats.repairs,"conflicts":s.stats.conflicts,
            "duplicate_messages":s.stats.duplicates,"local_commits":d.paint.committed})
    }).collect::<Vec<_>>();
    for d in &mut ds{d.end_sharing();}
    json!({"depth":depth,"strokes":ROUNDS*STREAK*PEERS,"samples":ROUNDS*STREAK*PEERS*N,
        "verified_views":exact,"saved_reopens":reopens,"participants":totals,
        "disconnected_bursts":offline.len(),"peak_local_sample_backlog":o.max_samples,
        "peak_network_pending":o.max_pending,"peak_queued_bytes":o.bytes,
        "congested_observations":o.blocked,"poll_and_submit_us":distribution(o.submit),
        "online_observed_us":distribution(o.visible),"reconnect_observed_us":distribution(offline)})
}

#[test]
#[ignore="loopback stress test for the dedicated cloud runner"]
fn synthetic_three_way_raster_relay(){
    let observations=[Depth::Eight,Depth::Sixteen].map(exercise);
    let report=json!({"schema":1,"size":SIZE,
        "scope":"Three desks in one process, real encrypted TCP loopback. No physical devices. No external routes.",
        "schedule":"Three simultaneous 50-point strokes per desk per burst without replay pacing. Every fourth line shared.",
        "latency":"Last of nine releases to observed pixel and revision equality including raster, dispatch, replay and verification",
        "sessions":observations});
    serde_json::to_writer_pretty(std::fs::File::create_new("relay-report.json").unwrap(),&report).unwrap();
}