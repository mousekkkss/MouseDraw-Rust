//! Release-only, opt-in document checks. See the report's scope before
//! interpreting a duration. A shared runner has neither a pen nor a panel.
use crate::desk::Desk;
use mousedraw_canvas::{Depth,Document};
use mousedraw_mds as mds;
use serde::Serialize;
use serde_json::{Value,json};
use std::time::{Duration,Instant};

mod dense;
mod drive;
mod fixture;
mod measure;
mod mixed;
mod pressure;
mod pacing;
mod paired;
mod sheets;
mod projection;

use fixture::{ALL,COUNT,Case,Medium,PERIOD,SAMPLES,SIZE,STEP};
use measure::{Monitor,Report,Timers};

const DISK_CAP:u64=768<<20;
const REOPEN:usize=128<<20;
const ZOOM:[u32;8]=[50,10,100,25,5,200,15,10];

#[derive(Serialize)]
struct Config{
    suite:String,
    rounds:usize,
    paced:bool,
}
impl Config{
    fn read()->Self{
        let suite=std::env::var("MOUSEDRAW_CASE").unwrap_or_else(|_|"smoke".into());
        assert!(matches!(suite.as_str(),"smoke"|"matrix"|"mixed"|"soak"|"archive"|"sheets"|"dense"));
        let rounds=if matches!(suite.as_str(),"soak"|"archive"){
            let n=std::env::var("MOUSEDRAW_ROUNDS").unwrap_or_else(|_|"6".into())
                .parse::<usize>().expect("expected a positive soak round count");
            assert!((1..=60).contains(&n));n
        }else{1};
        let paced=matches!(suite.as_str(),"soak"|"archive")&&!matches!(std::env::var("MOUSEDRAW_PACED").as_deref(),Ok("0"));
        Self{suite,rounds,paced}
    }
    fn dense(&self)->bool{self.suite=="dense"}
    // The original soak limit is an independent test. Archive retains
    // all 600 production generations and applies a second, smaller bound
    // to the live journal. Neither test compacts user revisions.
    fn disk(&self)->u64{
        match self.suite.as_str() {
            "dense" => dense::DISK,
            "archive" => 2 << 30,
            _ => DISK_CAP,
        }
    }
    fn load(&self)->usize{if self.dense(){dense::LOAD}else{REOPEN}}
    fn sessions(&self)->Vec<Vec<Case>>{
        let mut sessions=Vec::new();
        match self.suite.as_str(){
            "smoke"=>{
                let items=[(Medium::Pen,50),(Medium::Texture,10),(Medium::Marker,100),
                    (Medium::Smudge,25),(Medium::Paper640,5)];
                sessions.push(items.into_iter().enumerate().map(|(epoch,(tool,zoom))|
                    Case{sheet:None,tool,zoom,depth:Depth::Sixteen,mixed:epoch==3,epoch}).collect());
            }
            "dense"=>dense::sessions(&mut sessions),
            "sheets"=>for size in sheets::SIZES {
                for depth in [Depth::Eight, Depth::Sixteen] {
                    let cases = ALL.into_iter().enumerate().map(|(epoch, tool)| Case {
                        tool, zoom: ZOOM[epoch % ZOOM.len()], epoch, depth, mixed: false,
                        sheet: Some(size),
                    }).collect();
                    sessions.push(cases);
                }
            },
            "matrix"=>for depth in [Depth::Eight,Depth::Sixteen]{
                let mut cases=Vec::new();
                for zoom in ZOOM{
                    for tool in ALL{
                        cases.push(Case{sheet:None,tool,zoom,depth,epoch:cases.len(),mixed:false});
                    }
                }
                sessions.push(cases);
            },
            "mixed"=>for depth in [Depth::Eight,Depth::Sixteen]{
                // Same initial document, seeds and sampler clock in both
                // sessions, reverse order between depths to expose warming.
                for mixed in [depth==Depth::Sixteen,depth!=Depth::Sixteen]{
                    sessions.push(ALL.into_iter().enumerate().map(|(epoch,tool)|
                        Case{sheet:None,tool,zoom:ZOOM[epoch%ZOOM.len()],depth,mixed,epoch}).collect());
                }
            },
            "soak"|"archive"=>{
                let mut cases=Vec::new();
                for round in 0..self.rounds{
                    for (i,tool) in ALL.into_iter().enumerate(){
                        cases.push(Case{sheet:None,tool,zoom:ZOOM[(round+i)%ZOOM.len()],depth:Depth::Sixteen,
                            epoch:cases.len(),mixed:true});
                    }
                }
                sessions.push(cases);
            }
            _=>unreachable!(),
        }
        sessions
    }
}

#[test]
#[ignore="manual, release-only synthetic application and storage acceptance"]
fn synthetic_document_acceptance(){
    let config=Config::read();
    let mut report=Report::new();
    report.note(json!({"event":"configuration","case":config}));
    for (i,cases) in config.sessions().into_iter().enumerate(){
        let depth=cases[0].depth;
        let mut session=drive::Session::start(cases[0],&config);
        report.note(json!({"event":"session","index":i,"depth":depth,
            "logical_size":cases[0].sheet.unwrap_or(SIZE),"groups":cases.len()}));
        for case in cases{session.group(case,&config,&mut report);}
    }
    let mut pressure=Vec::new();
    if matches!(config.suite.as_str(),"smoke"|"mixed"){
        let edits=if config.suite=="smoke"{120}else{1200};
        for depth in [Depth::Eight,Depth::Sixteen]{
            report.note(json!({"event":"begin_pressure","edits":edits,"depth":depth}));
            let checked=pressure::run(depth,edits);
            report.note(json!({"event":"verified_pressure","result":checked}));
            pressure.push(checked);
        }
    }
    report.finish(&config,Value::Array(pressure));
}

#[test]
fn matrix_is_complete_and_retains_the_return_to_low_zoom(){
    let config=Config{suite:"matrix".into(),rounds:1,paced:false};
    let sessions=config.sessions();
    assert_eq!(sessions.len(),2);
    for (depth,session) in [Depth::Eight,Depth::Sixteen].into_iter().zip(sessions){
        for tool in ALL{
            let matching=session.iter().filter(|c|c.tool==tool&&c.depth==depth);
            assert_eq!(matching.map(|c|c.zoom).collect::<Vec<_>>(),ZOOM);
        }
        let a=fixture::strokes(session[0],STEP);
        for (i,stroke) in a.iter().enumerate(){
            assert!(stroke.samples.windows(2).all(|p|p[1].time_us-p[0].time_us==STEP));
            assert_eq!(stroke.samples[0].time_us,STEP+PERIOD*i as u64);
            assert!(stroke.samples.iter().all(|p|(0.0..=1.0).contains(&p.pressure)));
        }
    }
}
