//! Drive the application at the same paint and project boundaries as the
//! interactive workbench, without hardware, window wakeups or presentation.
use super::*;
use crate::timing::Distribution;
use fixture::Stroke;
use mousedraw_canvas::Editor;
use mousedraw_workset::Context;
use std::thread;

fn drive_until(d:&mut Desk,name:&str,done:impl Fn(&Desk)->bool){
    let clock=Instant::now();
    loop{
        d.tick_projects();
        assert!(d.projects.current.io.warning().is_none(),"failed {name}");
        if done(d){return;}
        assert!(clock.elapsed()<Duration::from_secs(45),"timeout in {name}");
        thread::sleep(Duration::from_millis(1));
    }
}
fn ready(d:&Desk)->bool{!d.projects.current.io.busy()&&!d.editor.committed_unsaved()}

pub(super) struct Session{
    desk:Desk,
    scratch:tempfile::TempDir,
    main:u64,
    spare:u64,
    size:[u32;2],
}
impl Session{
    pub fn start(case:Case,config:&Config)->Self{
        let depth=case.depth;
        let size=case.sheet.unwrap_or(SIZE);
        let scratch=tempfile::tempdir().unwrap();
        let mut desk=Desk::new(scratch.path().to_path_buf(),false,None);
        desk.size=[1280,800];desk.gallery.open=false;
        desk.projects.delay_ms=650;
        desk.projects.dormant_after=0;
        let mut budget=desk.resources.limits.clone();
        budget.ram=if config.dense(){1536}else{256};budget.steps=16;
        // This session measures hot operations only. The pressure trial
        // below independently enforces limited cold storage and readback.
        budget.scratch=0;
        desk.resources.configure(budget);
        desk.open_generated(Document::new(512,256,depth).unwrap(),"Spare".into());
        drive_until(&mut desk,"create spare",ready);
        let spare=desk.projects.current.key;
        let scene=match case.sheet {
            Some(size) if config.dense()=>dense::scene(depth,size),
            Some(size)=>sheets::scene(depth,size),
            None=>fixture::scene(depth,SIZE),
        };
        desk.open_generated(scene,"Synthetic".into());
        drive_until(&mut desk,"create document",ready);
        let main=desk.projects.current.key;
        desk.projects.reset_timing();
        assert_eq!(desk.projects.tabs.len(),1);
        Self{desk,scratch,main,spare,size}
    }
    fn switch(&mut self,t:&mut Timers){
        let d=&mut self.desk;
        for (id,w) in [(self.spare,512),(self.main,self.size[0])]{
            let start=Instant::now();
            d.choose_tab(id);
            drive_until(d,"switch live project",|d|d.projects.current.key==id);
            t.since("switch_resident_document",start);
            assert_eq!(d.editor.doc().width,w);
        }
        let active=d.editor.doc().active;
        for _ in 0..COUNT{
            for layer in [1,active]{
                let start=Instant::now();
                let ok=d.editor.activate(layer);
                t.since("activate_resident_layer",start);
                assert!(ok&&d.editor.doc().active==layer);
            }
        }
    }
    pub fn group(&mut self,case:Case,config:&Config,report:&mut Report){
        report.note(json!({"event":"begin","case":case}));
        let mut t=Timers::default();
        self.switch(&mut t);
        let d=&mut self.desk;
        assert_eq!(d.editor.doc().depth,case.depth);
        assert_eq!(d.editor.doc().dimensions(),case.sheet.unwrap_or(SIZE));
        assert_eq!(d.editor.doc().layers.len(),if case.sheet.is_some(){sheets::LAYERS}else{2});
        assert_eq!(d.editor.doc().active,2);
        let before=d.editor.doc().clone();
        let seen=d.paint.committed;
        let prev=d.projects.current.io.generation_count;
        let previous_write=d.projects.current.io.journal_written;
        let previous_resumes=d.projects.current.io.journal_resumes;
        let start_us=(d.now*1e6).ceil() as u64+STEP;
        let strokes=fixture::strokes(case,start_us);
        let pool=d.resources.queue().unwrap();
        let mut gauge=Monitor{prior_done:pool.stats().completed,..Default::default()};
        let background=mixed::Background::begin(&pool,case);
        let burst_start=Instant::now();
        paint(d,&strokes,config.paced,&mut gauge,&mut t);
        let burst_end=Instant::now();
        assert_eq!(d.paint.committed-seen,COUNT as u64);
        assert_eq!(d.paint.backlog(),0);
        assert!(!d.editor.drawing()&&!d.paint.busy());
        assert_eq!(d.timing.commit.count(),0);
        assert_eq!(d.projects.stats.count(),0);
        let start=Instant::now();
        drive_until(d,"finish journal",|d|!d.projects.current.io.busy());
        t.since("remaining_journal_wait",start);
        let journal=&d.projects.current.io.log_path;
        assert!(journal.starts_with(self.scratch.path()));
        assert!(d.editor.committed_unsaved(),"empty group");
        let log=mds::stamp(journal).unwrap();
        assert_eq!(log.revision,d.editor.revision());
        let log_len=log.len();
        let new_write=d.projects.current.io.journal_written-previous_write;
        let reactivated=d.projects.current.io.journal_resumes-previous_resumes;
        assert!(new_write>0);
        assert!(reactivated<=1);
        if reactivated!=0{
            assert!(log.generation>1);
            if config.dense(){assert!(new_write<log_len/2);}
        }
        let saved = d.projects.current.base.as_ref().unwrap().len();
        if matches!(config.suite.as_str(), "soak" | "archive") && (case.epoch % 20 == 0
            || case.epoch + 1 == config.rounds * super::ALL.len())
        {
            eprintln!("storage_step group={} saved={saved} log={log_len} appended={new_write} generation={}",
                case.epoch + 1, log.generation);
        }
        if config.suite == "archive" {
            assert!(log_len <= 64 << 20, "group {} recovery journal {log_len} bytes, generation {}, appended {new_write}",
                case.epoch + 1, log.generation);
        }
        assert!(log_len + saved <= config.disk(),
            "group {}: {saved} bytes in saved revisions plus {log_len} journal, cap {}",
            case.epoch + 1, config.disk());
        // Advance the document clock only after the journal has caught up.
        // No user save action is queued. Measure the real launch timer in
        // Project::process separately from polling the durable completion.
        d.now+=0.648;
        d.tick_projects();
        assert!(!d.projects.current.io.writing());
        d.now+=0.004;
        let started=Instant::now();
        d.tick_projects();
        t.since("project_tick_when_due",started);
        assert!(d.projects.current.io.writing());
        t.time("autosave_main_launch",take_single(&mut d.projects.stats));
        gauge.launches+=1;
        drive_until(d,"automatic document save",|d|!d.projects.current.io.writing());
        t.since("autosave_through_observed_completion",started);
        drive_until(d,"remove old journal",ready);
        assert!(!d.projects.current.io.log_path.exists());
        gauge.generations=d.projects.current.io.generation_count-prev;
        assert_eq!(gauge.generations,1);
        gauge.sample(d);
        let extra=background.finish([burst_start,burst_end],&mut t);
        let late=Instant::now();
        let boundary=sheets::boundary(case,d.editor.doc());
        let verified=verify(d,before,&strokes,&mut t,config);
        if config.dense() && case.tool==Medium::Paper640{
            let png=mds::preview(d.projects.current.path.as_ref().unwrap()).unwrap();
            assert!(png.starts_with(b"\x89PNG")&&png.len()>1024);
            let [w,h]=self.size;
            std::fs::write(format!("dense-{w}x{h}-{:?}.png",case.depth),png).unwrap();
        }
        t.since("verification_including_serial_replay",late);
        gauge.sample(d);
        report.record(case,&t,&gauge,d,json!({"document":verified,"background":extra,"size":self.size,
            "layers":d.editor.doc().layers.len(),"region":sheets::region(case),
            "boundary_painted_pixels_min":boundary,
            "journal_bytes":log_len,"journal_generation":log.generation,
            "journal_destination_bytes":new_write,"reactivations":reactivated,
            "commits":d.paint.committed-seen}));
    }
}

fn take_single(series:&mut Distribution)->Duration{
    // Consume one event at a time so the workbench's 512-value ring cannot
    // drop old samples. Refuse to turn a percentile into an observation.
    assert_eq!(series.count(),1);
    let ms=series.summary().unwrap()[0];
    *series=Default::default();
    Duration::from_micros((ms*1000.).round() as u64)
}

fn poll(d:&mut Desk,gauge:&mut Monitor,t:&mut Timers){
    d.paint.poll(&mut d.editor,&mut d.timing);
    if d.timing.commit.count()!=0{
        t.time("pen_up_to_worker_commit",take_single(&mut d.timing.commit));
    }
    d.poll_resources();
    let start=Instant::now();
    d.tick_projects();
    t.since("project_tick_during_burst",start);
    gauge.sample(d);
}
fn paint(d:&mut Desk,strokes:&[Stroke;COUNT],paced:bool,gauge:&mut Monitor,t:&mut Timers){
    let first_us=strokes[0].samples[0].time_us;
    let clock=Instant::now();
    for (stroke_no,stroke) in strokes.iter().enumerate(){
        for (i,&point) in stroke.samples.iter().enumerate(){
            if paced{
                let planned=Duration::from_micros(point.time_us-first_us);
                if let Some(remaining)=planned.checked_sub(clock.elapsed()){thread::sleep(remaining);}
                t.time("paced_dispatch_lateness",clock.elapsed().saturating_sub(planned));
            }
            d.now=point.time_us as f64*1e-6;
            let start=Instant::now();
            if i==0{
                let ok=d.paint.start(&mut d.editor,stroke.spec.clone(),point);
                t.since("pen_down_dispatch",start);
                assert!(ok);
            }else if i+1==SAMPLES{
                d.paint.release_at(&mut d.editor,point,start);
                t.since("pen_up_dispatch",start);
            }else{
                d.paint.point(&mut d.editor,point);
                t.since("pen_move_dispatch",start);
            }
            if i%4==0||i+1==SAMPLES{poll(d,gauge,t);}
        }
        if paced&&stroke_no+1<COUNT{
            // Simulated input pacing is independent of worker throughput.
            let next=Duration::from_micros(PERIOD*(stroke_no+1) as u64);
            while clock.elapsed()+Duration::from_millis(1)<next{
                poll(d,gauge,t);
                thread::sleep(Duration::from_millis(1));
            }
        }
    }
    let start=Instant::now();
    while d.paint.busy(){
        assert!(start.elapsed()<Duration::from_secs(45),"ink queue stalled");
        poll(d,gauge,t);
        if d.paint.busy(){thread::sleep(Duration::from_micros(250));}
    }
    t.since("after_last_pen_dispatch_until_idle",start);
    t.since("burst_until_idle",clock);
    d.poll_resources();
}

pub(super) fn compare(expected:&Document,got:&Document)->usize{
    assert_eq!(expected.dimensions(),got.dimensions());
    assert_eq!(expected.depth,got.depth);
    assert_eq!(expected.layers.len(),got.layers.len());
    let mut count=0;
    for (index,(a,b)) in expected.layers.iter().zip(&got.layers).enumerate(){
        assert_eq!(a.id,b.id);
        assert_eq!(a.pixels.len(),b.pixels.len());
        for (xy,source) in a.pixels.iter(){
            let output=b.pixels.tile(xy).expect("missing painted tile");
            if let Some(i)=source.pixels().iter().zip(output.pixels()).position(|(a,b)|a!=b){
                panic!("layer {index}, page {xy:?}, pixel {i} changed");
            }
            count+=1;
        }
    }
    assert_eq!(mousedraw_delta::digest(expected).unwrap(),mousedraw_delta::digest(got).unwrap());
    count
}

fn verify(d:&mut Desk,before:Document,strokes:&[Stroke;COUNT],t:&mut Timers,config:&Config)->Value{
    let mut serial=Editor::new(before);
    serial.set_history_limit(REOPEN,2);
    let mut changed=0;
    let mut dabs=Vec::new();
    for s in strokes{
        assert!(serial.begin(s.spec.clone()));
        for &p in &s.samples[..SAMPLES-1]{
            dabs.clear();serial.push_into(p,&mut dabs);
        }
        changed+=usize::from(serial.end_at(s.samples[SAMPLES-1]));
    }
    assert!(changed>0);
    let pages=compare(serial.doc(),d.editor.doc());
    let revision=d.editor.revision();
    assert!(serial.undo());
    let start=Instant::now();
    d.step_history(false);
    t.since("undo_last_stroke",start);
    assert!(d.editor.can_redo());
    compare(serial.doc(),d.editor.doc());
    assert!(serial.redo());
    let start=Instant::now();
    d.step_history(true);
    t.since("redo_last_stroke",start);
    assert_eq!(revision,d.editor.revision());
    compare(serial.doc(),d.editor.doc());
    let ctx=Context::standalone();
    let current=&d.projects.current;
    let path=current.path.as_ref().unwrap();
    assert!(path.starts_with(&d.data));
    let start=Instant::now();
    let (reopened,stamp)=mds::load_with_limit(path,config.load(),&ctx).unwrap();
    t.since("reopen_document",start);
    assert_eq!(stamp.revision,revision);
    assert_eq!(Some(&stamp),current.base.as_ref());
    assert!(stamp.len()<=config.disk());
    assert_eq!(compare(serial.doc(),&reopened),pages);
    json!({"revision":revision,"generation":stamp.generation,"changed_strokes":changed,
        "verified_pages":pages,"verified_channels":pages*mousedraw_canvas::PIXELS*4,
        "file_bytes":stamp.len(),"undo_redo_exact":true,"reload_exact":true})
}
