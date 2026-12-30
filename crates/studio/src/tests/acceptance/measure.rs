//! All durations below count application work or waiting observed inside
//! this process. They never denote human input, GPU or display latency.
use super::*;
use std::{collections::BTreeMap,fs::File,io::Write};

#[derive(Default)]
pub(super) struct Timers(BTreeMap<&'static str,Vec<u64>>);
impl Timers{
    pub fn time(&mut self,key:&'static str,elapsed:Duration){
        self.0.entry(key).or_default().push(elapsed.as_nanos().min(u64::MAX as u128) as u64);
    }
    pub fn since(&mut self,key:&'static str,start:Instant){self.time(key,start.elapsed())}
    pub fn merge(&mut self,other:&Self){
        for (&name,series) in &other.0{
            self.0.entry(name).or_default().extend_from_slice(series);
        }
    }
    pub fn report(&self)->Value{
        Value::Object(self.0.iter().map(|(name,v)|(name.to_string(),summary(v))).collect())
    }
}
fn summary(values:&[u64])->Value{
    if values.is_empty(){return Value::Null;}
    let mut v=values.to_vec();v.sort_unstable();
    let rank=|p:usize|v[(p*v.len()).div_ceil(100)-1];
    json!({"n":v.len(),"p50":rank(50),"p95":rank(95),"p99":rank(99),"max":rank(100)})
}
fn number(s:&str,key:&str)->Option<u64>{
    s.lines().find_map(|row|row.strip_prefix(key)?.split_whitespace().next()?.parse().ok())
}
#[derive(Default,Clone,Copy,Serialize)]
pub(super) struct Usage{
    pub rss_bytes:Option<u64>,
    pub process_peak_bytes:Option<u64>,
    pub storage_read_bytes:Option<u64>,
    pub storage_write_bytes:Option<u64>,
    pub cpu_ticks:Option<u64>,
}
impl Usage{
    pub fn read()->Self{
        if !cfg!(target_os="linux"){return Self::default();}
        let memory=std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let io=std::fs::read_to_string("/proc/self/io").unwrap_or_default();
        let stat=std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        // Never export the process name or raw records. utime and stime
        // are fields 14 and 15; comm (field 2) may contain spaces and ')'.
        let cpu_ticks=stat.rsplit_once(')').and_then(|(_,rest)|{
            let mut fields=rest.split_whitespace().skip(11);
            let user=fields.next()?.parse::<u64>().ok()?;
            let kernel=fields.next()?.parse::<u64>().ok()?;
            user.checked_add(kernel)
        });
        Self{
            rss_bytes:number(&memory,"VmRSS:").map(|n|n*1024),
            process_peak_bytes:number(&memory,"VmHWM:").map(|n|n*1024),
            storage_read_bytes:number(&io,"read_bytes:"),
            storage_write_bytes:number(&io,"write_bytes:"),cpu_ticks,
        }
    }
}
#[derive(Default)]
pub(super) struct Monitor{
    pub queued:usize,
    pub running:usize,
    pub reserved:usize,
    pub history_bytes:usize,
    pub pending_samples:usize,
    pub cold_entries:usize,
    pub checkpoint_tasks:u64,
    pub prior_done:u64,
    pub pressure:usize,
    pub launches:usize,
    pub generations:u64,
    pub overlap:usize,
    pub background_polls:usize,
}
impl Monitor{
    pub fn sample(&mut self,d:&Desk){
        let pool=d.resources.queue().unwrap();
        let state=pool.stats();
        assert!(state.running_bytes<=state.memory_limit);
        self.queued=self.queued.max(state.queued);
        self.running=self.running.max(state.running);
        self.reserved=self.reserved.max(state.running_bytes);
        self.history_bytes=self.history_bytes.max(d.editor.history_bytes());
        self.cold_entries=self.cold_entries.max(d.resources.cold.older.len());
        self.pending_samples=self.pending_samples.max(d.paint.backlog());
        self.pressure+=usize::from(d.paint.backlog()>32);
        self.overlap+=usize::from(d.paint.busy()&&state.running>0);
        let background=mousedraw_workset::Priority::Background as usize;
        self.background_polls+=usize::from(d.paint.busy()&&state.active_by_priority[background]>0);
        self.checkpoint_tasks=state.completed.saturating_sub(self.prior_done);
    }
    pub fn report(&self,d:&Desk)->Value{
        let state=d.resources.queue().unwrap().stats();
        json!({
            "peak_queue":self.queued,"peak_running":self.running,"peak_reserved_bytes":self.reserved,
            "pool_limit_bytes":state.memory_limit,"peak_hot_undo_bytes":self.history_bytes,
            "peak_cold_entries":self.cold_entries,"peak_ink_queue_samples":self.pending_samples,
            "polls_above_32_samples":self.pressure,"polls_with_worker_and_ink":self.overlap,
            "polls_with_background_and_ink":self.background_polls,
            "all_worker_completions":self.checkpoint_tasks,"workers":state.workers,
            "rejections_since_start":state.rejected,"cancellations_since_start":state.cancelled,
            "autosave_launches":self.launches,"saved_generations":self.generations,
        })
    }
}

pub(super) struct Report{
    file:File,start:Instant,
    pub times:Timers,
    by_load:BTreeMap<String,Timers>,
    groups:usize,launches:usize,strokes:usize,background:usize,
    snapshots:Vec<(u64,Usage)>,
}
impl Report{
    pub fn new()->Self{
        Self{file:File::create_new("acceptance-groups.jsonl").unwrap(),
            start:Instant::now(),times:Timers::default(),by_load:BTreeMap::new(),groups:0,launches:0,strokes:0,
            background:0,snapshots:vec![(0,Usage::read())]}
    }
    pub fn note(&mut self,v:Value){
        serde_json::to_writer(&mut self.file,&v).unwrap();
        self.file.write_all(b"\n").unwrap();
        self.file.flush().unwrap();
    }
    pub fn record(&mut self,case:Case,t:&Timers,m:&Monitor,d:&Desk,checks:Value){
        let usage=Usage::read();
        let at=self.start.elapsed().as_micros() as u64;
        self.snapshots.push((at,usage));
        self.groups+=1;self.launches+=m.launches;self.strokes+=COUNT;
        self.background+=usize::from(case.mixed);
        self.note(json!({"event":"verified","group":self.groups,"case":case,"at_us":at,
            "time_ns":t.report(),"queue":m.report(d),"usage":usage,"checks":checks}));
        self.times.merge(t);
        let key=format!("{:?}_{}",case.depth,if case.mixed{"mixed"}else{"isolated"});
        self.by_load.entry(key).or_default().merge(t);
    }
    pub fn finish(&mut self,config:&Config,pressure:Value){
        let time=self.start.elapsed().as_micros().max(1) as u64;
        let last=Usage::read();
        self.snapshots.push((time,last));
        let six=(0..6).map(|i|{
            let values=self.snapshots.iter().filter_map(|&(at,u)|{
                ((at*6/time).min(5)==i).then_some(u.rss_bytes).flatten()
            }).collect::<Vec<_>>();
            summary(&values)
        }).collect::<Vec<_>>();
        let counts=json!({"verified_groups":self.groups,"strokes":self.strokes,
            "synthetic_input_samples":self.strokes*SAMPLES,"mixed_groups":self.background,
            "verified_document_reopens":self.groups,"autosave_launches":self.launches});
        let mut limits=json!({"document":[SIZE[0],SIZE[1]],"sparse":true,"detail_crop":[1024,576],
            "layers":2,"autosave_delay_ms":650,"points":SAMPLES,"moves":SAMPLES-2,
            "interval_us":STEP,"logical_stroke_period_us":PERIOD,"strokes_per_group":COUNT,
            "temporary_bytes_limit_per_session":config.disk(),"load_budget_bytes":config.load(),"full_image_coverage":false});
        if config.suite=="sheets" {
            limits["document"]=Value::Null;
            limits["documents"]=json!(sheets::SIZES);
            limits["layers"]=json!(sheets::LAYERS);
            limits["landscape_layers"]=json!(16);
            limits["regions"]=json!(["centre","bottom_right","top_left","right_edge"]);
        }
        if config.dense(){
            limits["document"]=Value::Null;
            limits["detail_crop"]=Value::Null;
            limits["documents"]=json!(dense::SIZES);
            limits["layers"]=json!(sheets::LAYERS);
            limits["full_image_coverage"]=json!(true);
            limits["sparse"]=json!(false);
            limits["resident_full_page_layers"]=json!(2);
            limits["empty_probe_border_px_on_paint_layer"]=json!(3);
            limits["regions"]=json!(["centre","bottom_right","top_left"]);
        }
        let scope=json!({"source":"deterministic synthetic application input",
            "route":"View, Paint, raster worker, Editor, project scheduler, MDS",
            "verification":"serial CPU replay, exact layer pages, undo, redo, MDS reload",
            "timing":"application intervals, monotonic wall clock except sample timestamps",
            "background":"in-memory peers and local generation response processing only",
            "overlap":"intersecting task and ink wall intervals, may include scheduler pauses",
            "display_submission":false,"real_pen":false,"network":false,
            "resource_sampling":"Linux process counters after each group, including verification",
            "missing":"null means unmeasured, never zero"});
        let hardware=json!({"target":null,"os_build":null,"cpu_model":null,
            "gpu_model":null,"driver":null,"refresh_hz":null,"ram_total_bytes":null,
            "first_pixel_ns":null,"moving_pixel_ns":null,"pen_hardware_delivery_ns":null,
            "present_interval_ns":null,"actual_fps":null,"cpu_percent":null,"gpu_percent":null,
            "vram_peak_bytes":null,"temperature_c":null,"throttled":null,"network_ack_ns":null});
        let loads=self.by_load.iter().map(|(k,v)|(k,v.report())).collect::<BTreeMap<_,_>>();
        let result=json!({"schema":1,"complete":true,"configuration":config,"scope":scope,
            "fixture":limits,"counts":counts,"wall_time_us":time,"duration_ns":self.times.report(),
            "duration_ns_by_depth_and_load":loads,
            "percentiles":"nearest rank","process_begin":self.snapshots[0].1,"process_end":last,
            "six_equal_time_rss_bytes":six,"pressure":pressure,"device_measurements":hardware});
        serde_json::to_writer_pretty(File::create_new("acceptance-report.json").unwrap(),&result).unwrap();
        self.note(json!({"event":"complete","counts":counts}));
        println!("Verified {counts} in {time} us including checks");
    }
}

#[test]
fn nearest_ranks_preserve_slow_samples_and_distinguish_missing_observations(){
    assert_eq!(summary(&[]),Value::Null);
    let v=summary(&(1..=100).rev().collect::<Vec<_>>());
    assert_eq!(v,json!({"n":100,"p50":50,"p95":95,"p99":99,"max":100}));
    assert_eq!(number("  not a counter\nVmRSS:\t740 kB\n","VmRSS:"),Some(740));
}
