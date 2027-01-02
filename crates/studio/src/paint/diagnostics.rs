//! Opt-in observations for a single local session. The feature is absent
//! from normal builds. The instrumented build starts with no active run.
//! No point geometry, brush descriptors, image data, network addresses or
//! per-device identifiers enter this recorder.
use super::{DisplayInk,Paint};
use crate::{Phase,Pointer,Source};
use mousedraw_preview::diagnostics::{Scope,Signal};
use std::{collections::VecDeque,time::{Duration,Instant}};
mod matrix;
mod panel;
mod progress;
mod resources;
#[cfg(feature = "device-trial")]
pub(crate) mod trial_frames;
pub(crate) mod network;
#[cfg(test)]mod tests;
use matrix::{Lane,Matrix};
pub(crate)use matrix::Frame;

const TRACKS:usize=64;
const WAITERS:usize=256;
fn lane(source:Source)->usize{
    match source{Source::Pen=>0,Source::Eraser=>1,Source::Mouse=>2,Source::Finger=>3}
}

#[derive(Clone,Copy)]
struct Sample{
    received:Instant,
    device:Option<Instant>,
}
struct Pending{
    down:bool,
    through:usize,
    at:Sample,
}
struct Contact{
    serial:u64,
    project:u64,
    lane:usize,
    outstanding:VecDeque<Pending>,
    progress:progress::Progress,
    signal:Signal,
    last:usize,
    worker:usize,
    projected:Option<u64>,
    dirty:usize,
    lift:Option<Sample>,
    result:Option<bool>,
}
impl Contact{
    fn new(serial:u64,project:u64,source:Source)->Self{
        Self{serial,project,lane:lane(source),outstanding:VecDeque::new(),signal:Signal::default(),
            progress:progress::Progress::default(),
            last:0,worker:0,projected:None,dirty:0,lift:None,result:None}
    }
    fn receive(&mut self,row:&mut Lane,p:Phase,n:usize,at:Sample)->bool{
        match p{
            Phase::Down=>row.strokes+=1,
            Phase::Move=>row.moves+=1,
            Phase::Up=>{
                row.lifts+=1;
                self.lift=Some(at);
                return false;
            }
            _=>return false,
        }
        if self.last==n{
            // A constrained pen or interrupted hatch may have no output.
            row.raw_merged+=1;
            return false;
        }
        self.last=n;
        if n>self.worker {
            self.progress.receive(row,n,at.received,p==Phase::Down);
        } else {
            // An already acknowledged prefix has no new timing evidence.
            row.point_progress_dropped+=1;
        }
        let full=self.outstanding.len()==WAITERS;
        if full{
            // Keep the initial contact. Losing an observation never alters
            // the application's actual point queue or raster replay log.
            self.outstanding.remove(usize::from(self.outstanding.front().is_some_and(|p|p.down)));
        }
        self.outstanding.push_back(Pending{down:p==Phase::Down,through:n,at});
        row.pending_high=row.pending_high.max(self.outstanding.len());
        full
    }
    fn adopt(&mut self,row:&mut Lane,n:usize,revision:u64,done:Option<bool>,dirty:bool,
             computed:Instant,adopted:Instant){
        row.worker_batches+=1;
        if n>self.worker{
            self.progress.acknowledge(row,n,computed,adopted,dirty);
            row.worker_points+=(n-self.worker)as u64;
            self.worker=n;
        }else if n<self.worker{
            row.worker_replays+=1;
        }
        if dirty{self.dirty=n;self.projected=Some(revision);}
        if let Some(changed)=done{
            self.result=Some(changed);
            if changed{row.changes+=1;self.projected=Some(revision);}
            else{row.unchanged+=1;}
            row.worker_adoption.measure(computed,adopted);
            if let Some(up)=self.lift{
                row.lift_worker.measure(up.received,computed);
                row.lift_adoption.measure(up.received,adopted);
            }else{row.synthetic_ends+=1;}
        }
    }
    fn present(&mut self,row:&mut Lane,now:Instant,canvas:Option<(u64,u64)>){
        let observed=self.signal.take();
        let visible=self.projected.is_some_and(|revision|canvas==Some((self.project,revision)));
        let raster=if visible{self.dirty}else{0};
        let preview=observed.through;
        if observed.draws>0{
            row.observed_frames+=1;
            row.prediction_dabs+=observed.predictions as u64;
        }
        let through=raster.max(preview);
        while self.outstanding.front().is_some_and(|p|p.through<=through){
            let p=self.outstanding.pop_front().unwrap();
            if p.through<=raster{row.drawn_by_raster+=1;}else{row.drawn_by_preview+=1;}
            if p.down{
                row.down.measure(p.at.received,now);
                if let Some(sampled)=p.at.device{row.device_down.measure(sampled,now);}
            }else{
                row.motion.measure(p.at.received,now);
                if let Some(sampled)=p.at.device{row.device_motion.measure(sampled,now);}
            }
        }
        if let Some(changed)=self.result{
            self.progress.discard(row);
            if changed&&visible{
                if let Some(up)=self.lift{
                    row.lift_projection.measure(up.received,now);
                    if let Some(sampled)=up.device{row.device_lift_projection.measure(sampled,now);}
                }
            }else if changed{row.no_projection+=1;}
            row.raw_no_frame+=self.outstanding.len()as u64;
        }
    }
}

struct Activation{
    start:Instant,
    key:u64,
    layer:u64,
    matches:Option<bool>,
}
struct Session{
    #[cfg(feature = "device-trial")]
    frame_work: Option<Box<trial_frames::Capture>>,
    active:bool,
    started:Instant,
    stopped:Option<Instant>,
    canvas:Option<(u64,u64)>,
    tracks:VecDeque<Contact>,
    stats:Matrix,
    resources:resources::Sampler,
    activation:Option<Activation>,
    network:network::Inbox,
}
impl Session{
    fn begin()->Self{
        Self{active:true,stopped:None,canvas:None,tracks:VecDeque::with_capacity(TRACKS),
            #[cfg(feature = "device-trial")]
            frame_work: None,
            stats:Matrix::default(),started:Instant::now(),resources:resources::Sampler::start(),activation:None,
            network:network::Inbox::default()}
    }
    fn retire(&mut self){
        if let Some(mut old)=self.tracks.pop_front(){
            old.progress.discard(&mut self.stats.lanes[old.lane]);
            self.stats.operations.archived_contacts+=1;
            self.stats.operations.dropped_observations+=old.outstanding.len()as u64;
        }
    }
    fn stop(&mut self){
        self.active=false;
        self.stopped=Some(Instant::now());
        self.resources.stop();
        self.network.stop();
        if self.activation.take().is_some(){self.stats.operations.layer_no_projection+=1;}
        while !self.tracks.is_empty(){self.retire();}
    }
    fn present(&mut self,mut frame:Frame){
        if frame.start<self.started{return;}
        self.network.drain();
        // A layer selection can occur after this frame's projection. In
        // that case the next frame is the first opportunity to observe it.
        if let Some(a)=self.activation.as_ref()&&(a.matches.is_some()||frame.start>=a.start){
            if a.matches==Some(true){
                self.stats.operations.layer_projection.measure(a.start,frame.returned);
            }else{self.stats.operations.layer_no_projection+=1;}
            self.activation=None;
        }
        for t in &mut self.tracks{
            t.present(&mut self.stats.lanes[t.lane],frame.returned,self.canvas);
        }
        frame.active|=!self.tracks.is_empty();
        #[cfg(feature = "device-trial")]
        if let Some(work) = &mut self.frame_work {
            work.observe(&frame, &self.stats.lanes[0], &self.tracks);
        }
        self.tracks.retain(|t|t.result.is_none());
        self.canvas=None;
        self.stats.frames.observe(frame);
    }
}

#[derive(Default)]
pub(crate) struct Monitor{
    run:Option<Box<Session>>,
    device:Option<Instant>,
}
impl Monitor{
    pub(crate) fn active(&self)->bool{self.run.as_ref().is_some_and(|s|s.active)}
    fn session(&mut self)->Option<&mut Session>{self.run.as_deref_mut().filter(|s|s.active)}
    fn begin(&mut self){self.run=Some(Box::new(Session::begin()));self.device=None;}
    #[cfg(feature = "device-trial")]
    pub(crate) fn begin_trial(&mut self) {
        self.begin();
    }
    #[cfg(feature = "device-trial")]
    pub(crate) fn end_trial(&mut self) -> Option<serde_json::Value> {
        let run = self.session()?;
        run.stop();
        let mut report = run.report();
        if let Some(work) = run.frame_work.take() {
            report["frame_work"] = work.report();
        }
        report["origin"] = "synthetic_pen_in_application".into();
        Some(report)
    }
    pub(crate) fn clock(&mut self,sampled:Option<Instant>){
        self.device=sampled.filter(|_|self.active());
    }
    pub(crate) fn activation(&mut self,key:u64,layer:u64,start:Instant,accepted:bool){
        if let Some(s)=self.session(){
            if !accepted{s.stats.operations.layer_refused+=1;return;}
            let previous=s.activation.replace(Activation{start,key,layer,matches:None});
            if previous.is_some(){s.stats.operations.layer_superseded+=1;}
            s.stats.operations.layer_activate.measure(start,Instant::now());
        }
    }
    pub(crate) fn canvas(&mut self,key:u64,revision:u64,layer:u64){
        if let Some(s)=self.session(){
            s.canvas=Some((key,revision));
            if let Some(a)=&mut s.activation{a.matches=Some((key,layer)==(a.key,a.layer));}
        }
    }
    pub(crate) fn before_frame(&mut self){
        if let Some(s)=self.session(){
            #[cfg(feature = "device-trial")]
            trial_frames::arm(s.frame_work.is_some());
            s.canvas=None;
            if let Some(a)=&mut s.activation{a.matches=None;}
            for t in &s.tracks{t.signal.take();}
        }
    }
    pub(crate) fn present(&mut self,frame:Frame){
        if let Some(s)=self.session(){s.present(frame);}
    }
    pub(crate) fn save(&mut self,span:Duration,automatic:bool,failed:bool){
        if let Some(s)=self.session(){
            let op=&mut s.stats.operations;
            if failed{op.schedule_error+=1;}
            else if automatic{op.automatic_launch.record(span);}
            else{op.explicit_launch.record(span);}
        }
    }
    pub(super) fn cancel(&mut self,serial:u64){
        if let Some(s)=self.session()&&let Some(i)=s.tracks.iter().position(|t|t.serial==serial){
            let mut t=s.tracks.remove(i).unwrap();
            let row=&mut s.stats.lanes[t.lane];
            t.progress.discard(row);
            row.cancelled+=1;
        }
    }
    pub(super) fn restart(&mut self){
        if let Some(s)=self.session(){s.stats.operations.worker_resets+=1;}
    }
    pub(super) fn work(&mut self, id:u64, work:super::pacing::Work, done:Instant,
                       covered:std::ops::Range<usize>, seal:bool) {
        if let Some(s)=self.session()&&let Some(t)=s.tracks.iter().find(|t|t.serial==id){
            let row=&mut s.stats.lanes[t.lane];
            t.progress.dispatched(row, &covered, work, done);
            row.batch_queue.measure(work.submitted, work.started);
            row.batch_compute.measure(work.started, done);
            row.batch_delivery.measure(done, Instant::now());
            row.batch_points_max = row.batch_points_max.max(covered.len());
            if seal {row.batch_seal_compute.measure(work.started, done);}
        }
    }
    pub(super) fn ack(&mut self,id:u64,n:usize,revision:u64,done:Option<bool>,dirty:bool,computed:Instant){
        if let Some(s)=self.session()&&let Some(t)=s.tracks.iter_mut().find(|t|t.serial==id){
            t.adopt(&mut s.stats.lanes[t.lane],n,revision,done,dirty,computed,Instant::now());
        }
    }
    pub(super) fn preview(&self,id:u64,line:&DisplayInk,pending:usize,predicted:usize)->Option<Scope>{
        let run=self.run.as_deref().filter(|s|s.active)?;
        let track=run.tracks.iter().find(|t|t.serial==id)?;
        // Equal suffix counts correspond to points that emitted no new dab.
        // Exclude those from preview evidence, even when predicted dabs draw.
        let through=if pending==0{0}else{
            let last=line.discarded+line.dabs.len();
            line.first_sample+(line.ends.partition_point(|&n|n<last)+1).min(line.ends.len())
        };
        Some(track.signal.enter(through,predicted))
    }
}
impl Paint{
    pub(crate) fn observe_input(&mut self,p:Pointer,received:Instant,project:u64){
        if !self.diagnostics.active(){return;}
        let Some(t)=self.trails.back()else{return;};
        let (serial,n)=(t.id,t.points.len());
        let backlog=self.backlog();
        let device=self.diagnostics.device.filter(|v|*v<=received);
        let Some(s)=self.diagnostics.session()else{return;};
        if p.phase==Phase::Down{
            if s.tracks.len()==TRACKS{s.retire();}
            s.tracks.push_back(Contact::new(serial,project,p.source));
        }
        let Some(t)=s.tracks.back_mut().filter(|t|t.serial==serial)else{
            s.stats.operations.unmatched_source+=1;
            return;
        };
        if t.receive(&mut s.stats.lanes[t.lane],p.phase,n,Sample{received,device}){
            s.stats.operations.dropped_observations+=1;
        }
        let f=&mut s.stats.frames;
        f.waiting_peak=f.waiting_peak.max(backlog);
        f.pending_contacts_peak=f.pending_contacts_peak.max(self.trails.len());
    }
}
