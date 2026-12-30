//! Alternate worker policies in one optimized process. Feed identical bursts,
//! record the latency of each release and compare against an independent
//! editor after every run. Setup, pixel checks and history are outside timing.
use super::*;
use crate::{paint::Paint,timing::Timing};
use mousedraw_canvas::Editor;
use fixture::Stroke;

const NAMES:[&str;3]=["serial","packets","terminal"];
const ORDERS:[[usize;3];6]=[[0,1,2],[2,1,0],[1,2,0],[0,2,1],[2,0,1],[1,0,2]];

fn reference(base:&Document,strokes:&[Stroke;COUNT])->Editor {
    let mut e=Editor::new(base.clone());
    e.set_history_limit(REOPEN,2);
    for stroke in strokes {
        assert!(e.begin(stroke.spec.clone()));
        for &p in &stroke.samples[..SAMPLES-1] { e.push(p); }
        e.end_at(stroke.samples[SAMPLES-1]);
    }
    e
}

fn burst(arm:usize,base:&Document,strokes:&[Stroke;COUNT],gold:&mut Editor,t:&mut Timers)
    -> (usize,usize)
{
    let mut showing=Editor::new(base.clone());
    showing.set_history_limit(REOPEN,2);
    let mut timing=Timing::default();
    let mut worker=Paint::paired_worker(arm);
    let mut releases=Vec::with_capacity(COUNT);
    let mut collect=|worker:&mut Paint,editor:&mut Editor|{
        worker.poll(editor,&mut timing);
        if timing.commit.count()!=0{
            assert_eq!(timing.commit.count(),1);
            let ms=timing.commit.summary().unwrap()[0];
            releases.push(Duration::from_micros((ms*1000.).round() as u64));
            timing.commit=Default::default();
        }
    };
    let clock=Instant::now();
    for stroke in strokes {
        for (i,&p) in stroke.samples.iter().enumerate(){
            if i==0 {
                assert!(worker.start(&mut showing,stroke.spec.clone(),p));
            } else if i+1==SAMPLES {
                worker.release_at(&mut showing,p,Instant::now());
            } else {
                worker.point(&mut showing,p);
            }
            if i%4==0 || i+1==SAMPLES {collect(&mut worker,&mut showing);}
        }
    }
    while worker.busy(){
        assert!(clock.elapsed()<Duration::from_secs(30));
        collect(&mut worker,&mut showing);
        if worker.busy(){std::thread::sleep(Duration::from_micros(250));}
    }
    t.since("burst",clock);
    assert!(worker.worker_available());
    assert_eq!(worker.committed,COUNT as u64);
    assert_eq!(releases.len(),COUNT);
    t.time("first",releases[0]);
    t.time("eighth",releases[COUNT-1]);
    for value in releases {t.time("release",value);}
    let pages=drive::compare(gold.doc(),showing.doc());
    assert_eq!(gold.revision(),showing.revision());
    assert!(gold.undo()&&showing.undo());
    drive::compare(gold.doc(),showing.doc());
    assert!(gold.redo()&&showing.redo());
    drive::compare(gold.doc(),showing.doc());
    (worker.peak_backlog,pages)
}

#[test]
#[ignore="Release-only paired worker regression on a hosted runner"]
fn synthetic_worker_pairs(){
    let mut results=Vec::new();
    for depth in [Depth::Eight,Depth::Sixteen] {
        let base=fixture::scene(depth,SIZE);
        // Smudge and ordinary pen intentionally take the same ungrouped
        // path under all three policies. Report those controls too.
        for tool in [Medium::Pen,Medium::Wide256,Medium::Wide512,Medium::Paper640,Medium::Smudge] {
            for zoom in [5,50] {
                let case=Case{sheet:None,tool,depth,zoom,mixed:false,epoch:0};
                let strokes=fixture::strokes(case,STEP);
                let mut gold=reference(&base,&strokes);
                let mut times:[Timers;3]=Default::default();
                let mut peak=[0;3];
                let mut pages=0;
                for arm in 0..3 {burst(arm,&base,&strokes,&mut gold,&mut Timers::default());}
                for order in ORDERS {
                    for arm in order {
                        let (p,n)=burst(arm,&base,&strokes,&mut gold,&mut times[arm]);
                        peak[arm]=peak[arm].max(p);
                        pages=n;
                    }
                }
                let ms=times.each_ref().map(|v|v.report()["eighth"]["p50"].as_u64().unwrap()/1000);
                println!("paired case={} eighth_p50_us={ms:?}",json!(case));
                results.push(json!({"case":case,"policies":NAMES,"queue_max":peak,
                    "ns":times.map(|t|t.report()),"pages_per_result":pages,"history_exact":true}));
            }
        }
    }
    let report=json!({
        "source":"Generated input only, 240 Hz sample timestamps replayed without pacing",
        "scope":"Paint API release to worker commit, including prior queued strokes. No device, GPU submission or display",
        "size":SIZE,"stroke_count":COUNT,"sample_count_per_stroke":SAMPLES,"order":ORDERS,
        "warmup_per_policy":1,"groups":results,
    });
    std::fs::write("paired-report.json",serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}

#[test]
#[ignore = "Interleaved single-worker and two-worker round-head contact bursts"]
fn synthetic_worker_lanes() {
    const TRIALS: usize = 12;
    let mut results = Vec::new();
    for depth in [Depth::Eight, Depth::Sixteen] {
        let base = fixture::scene(depth, SIZE);
        for tool in [Medium::Wide256, Medium::Wide512, Medium::Paper640] {
            for zoom in [5, 50] {
                let case = Case { sheet: None, tool, depth, zoom, mixed: false, epoch: 0 };
                let strokes = fixture::strokes(case, STEP);
                assert!(Editor::bitmap_workers(&base, &strokes[0].spec).is_some());
                let mut gold = reference(&base, &strokes);
                let mut times: [Timers; 2] = Default::default();
                let mut peak = [0; 2];
                let mut pages = 0;
                for i in 0..2 { burst(2 + i, &base, &strokes, &mut gold, &mut Timers::default()); }
                for cycle in 0..TRIALS {
                    for i in [cycle % 2, 1 - cycle % 2] {
                        let (backlog, n) = burst(2+i, &base, &strokes, &mut gold, &mut times[i]);
                        peak[i] = peak[i].max(backlog);
                        pages = n;
                    }
                }
                let us = times.each_ref().map(|t| t.report()["eighth"]["p50"].as_u64().unwrap()/1000);
                println!("round lanes case={} eighth_p50_us={us:?}", json!(case));
                results.push(json!({
                    "case":case, "policies":["single","paired"], "queue_max":peak,
                    "ns":times.map(|t|t.report()), "pages_per_result":pages, "history_exact":true
                }));
            }
        }
    }
    let report = json!({
        "source":"Generated samples at 240 Hz timestamps replayed without waiting",
        "scope":"Release to worker commit, with queueing. First and eighth contacts and whole bursts. No display.",
        "size":SIZE, "stroke_count":COUNT, "sample_count_per_stroke":SAMPLES,
        "order":"Alternating", "warmup_per_policy":1, "trials_per_policy":TRIALS, "groups":results,
    });
    std::fs::write("paired-report.json",serde_json::to_vec_pretty(&report).unwrap()).unwrap();
}
