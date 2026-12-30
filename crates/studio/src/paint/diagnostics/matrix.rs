//! Session-wide bounded histograms. Each power-of-two range is split
//! into 64 equal bins, exact through 127 µs. Percentiles are upper bounds;
//! the maximum is exact to the microsecond. No sorting on a paint path.
use serde::{Serialize,Serializer};
use std::time::{Duration,Instant};

const N:usize=27*64;

pub(super) struct Series{
    bins:Box<[u64]>,
    pub n:u64,
    pub max:u64,
}
impl Default for Series{
    fn default()->Self{
        Self{bins:vec![0;N].into_boxed_slice(),n:0,max:0}
    }
}
fn index(us:u32)->usize{
    if us<64{return us as usize;}
    let shift=us.ilog2() as usize-6;
    (shift+1)*64+((us>>shift)&63) as usize
}
fn upper(i:usize)->u64{
    if i<64{return i as u64;}
    (((65+i%64) as u64)<<(i/64-1))-1
}
impl Series{
    pub fn record(&mut self,span:Duration){
        let us=span.as_micros().min(u128::from(u64::MAX))as u64;
        self.n+=1;
        self.max=self.max.max(us);
        self.bins[index(us.min(u64::from(u32::MAX))as u32)]+=1;
    }
    pub fn measure(&mut self,start:Instant,end:Instant){
        if let Some(span)=end.checked_duration_since(start){self.record(span);}
    }
    pub fn us(&self,p:u64)->Option<u64>{
        if self.n==0{return None;}
        let rank=(self.n*p.clamp(1,100)).div_ceil(100);
        let mut n=0;
        for (i,&count) in self.bins.iter().enumerate(){
            n+=count;
            if n>=rank{return Some(if i+1==N{self.max}else{upper(i).min(self.max)});}
        }
        None
    }
}
impl Serialize for Series{
    fn serialize<S:Serializer>(&self,encoder:S)->Result<S::Ok,S::Error>{
        #[derive(Serialize)]
        struct Values{
            n:u64,p50_us:Option<u64>,p95_us:Option<u64>,p99_us:Option<u64>,max_us:Option<u64>,
        }
        Values{n:self.n,p50_us:self.us(50),p95_us:self.us(95),p99_us:self.us(99),
            max_us:(self.n>0).then_some(self.max)}.serialize(encoder)
    }
}

#[derive(Default,Serialize)]
pub(super) struct Lane{
    pub strokes:u64,
    pub moves:u64,
    pub lifts:u64,
    pub cancelled:u64,
    pub changes:u64,
    pub unchanged:u64,
    pub synthetic_ends:u64,
    pub no_projection:u64,
    pub raw_merged:u64,
    pub raw_no_frame:u64,
    pub drawn_by_preview:u64,
    pub drawn_by_raster:u64,
    pub observed_frames:u64,
    pub prediction_dabs:u64,
    pub worker_points:u64,
    pub worker_replays:u64,
    pub worker_batches:u64,
    /// Wall-clock intervals per accepted native worker packet. A seal can
    /// carry zero moves when all input was already published.
    pub batch_queue:Series,
    pub batch_compute:Series,
    pub batch_delivery:Series,
    pub batch_seal_compute:Series,
    pub batch_points_max:usize,
    pub pending_high:usize,
    /// Accepted Down/Move observations, once per input that advanced the
    /// point log. Times start at application receipt, not the device clock.
    /// Dispatch and start require a real, ordered worker interval; a
    /// synchronous replay has no measurable mailbox interval.
    pub point_dispatch:Series,
    pub point_start:Series,
    pub point_worker:Series,
    pub point_adoption:Series,
    /// Counts of observations grouped by their first covering packet.
    /// A dirty packet does not imply that each of its points emitted ink.
    pub point_dirty_batch:u64,
    pub point_clean_batch:u64,
    pub point_progress_dropped:u64,
    pub point_progress_peak:usize,
    pub down:Series,
    pub motion:Series,
    pub device_down:Series,
    pub device_motion:Series,
    pub lift_worker:Series,
    pub worker_adoption:Series,
    pub lift_adoption:Series,
    pub lift_projection:Series,
    pub device_lift_projection:Series,
}
#[derive(Default,Serialize)]
pub(super) struct Rate{
    pub frames:u64,
    pub frame:Series,
    pub interval:Series,
    pub interval_sum_us:u64,
    pub above_150_percent:u64,
}
impl Rate{
    pub fn submitted_hz(&self)->Option<f64>{
        (self.interval_sum_us>0).then(||self.interval.n as f64*1_000_000./self.interval_sum_us as f64)
    }
}
pub(super) const CEILINGS:[u16;9]=[60,75,90,120,144,165,180,240,u16::MAX];
#[derive(Default,Serialize)]
pub(super) struct Frames{
    pub interactive:[Rate;CEILINGS.len()],
    pub all:Series,
    pub early_ink:Series,
    pub acquire:Series,
    pub layout:Series,
    pub encode_and_submit:Series,
    pub present:Series,
    pub waiting_peak:usize,
    pub pending_contacts_peak:usize,
    #[serde(skip)]
    last:Option<(Instant,u32)>,
}
pub(crate) struct Frame{
    pub start:Instant,
    pub acquiring:Instant,
    pub acquired:Instant,
    pub rendered:Instant,
    pub submitted:Instant,
    pub returned:Instant,
    pub active:bool,
    pub refresh:f32,
}
impl Frames{
    pub fn observe(&mut self,f:Frame){
        self.all.measure(f.start,f.returned);
        self.early_ink.measure(f.start,f.acquiring);
        self.acquire.measure(f.acquiring,f.acquired);
        self.layout.measure(f.acquired,f.rendered);
        self.encode_and_submit.measure(f.rendered,f.submitted);
        self.present.measure(f.submitted,f.returned);
        if !f.active||!f.refresh.is_finite()||f.refresh<1.{
            self.last=None;
            return;
        }
        let nominal=f.refresh.round() as u32;
        let index=CEILINGS.iter().position(|&hz|nominal<=u32::from(hz)).unwrap_or(CEILINGS.len()-1);
        let r=&mut self.interactive[index];
        r.frames+=1;
        r.frame.measure(f.start,f.returned);
        if let Some((last,hz))=self.last.replace((f.returned,nominal))&&hz==nominal
            &&let Some(span)=f.returned.checked_duration_since(last){
            r.interval.record(span);
            r.interval_sum_us+=span.as_micros().min(u128::from(u32::MAX))as u64;
            if span.as_secs_f64()*f64::from(f.refresh)>1.5{r.above_150_percent+=1;}
        }
    }
}

#[derive(Default,Serialize)]
pub(super) struct Operations{
    pub layer_activate:Series,
    pub layer_projection:Series,
    pub layer_refused:u64,
    pub layer_superseded:u64,
    pub layer_no_projection:u64,
    pub automatic_launch:Series,
    pub explicit_launch:Series,
    pub schedule_error:u64,
    pub worker_resets:u64,
    pub archived_contacts:u64,
    pub dropped_observations:u64,
    pub unmatched_source:u64,
}
#[derive(Default,Serialize)]
pub(super) struct Matrix{
    pub lanes:[Lane;4],
    pub frames:Frames,
    pub operations:Operations,
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn upper_limits_are_bounded_and_maximum_includes_old_slow_frames(){
        let mut series=Series::default();
        assert_eq!(series.us(95),None);
        for x in 0..128{assert_eq!(upper(index(x)),x as u64);}
        for x in [128,255,528,5991,10000,9_000_000,u32::MAX]{
            let value=upper(index(x));
            assert!(value>=u64::from(x)&&value<=u64::from(x)+u64::from(x)/64);
        }
        series.record(Duration::from_micros(400_003));
        for _ in 0..1000{series.record(Duration::from_micros(17));}
        assert_eq!(series.us(99),Some(17));
        assert_eq!(series.max,400_003);
        assert_eq!(series.n,1001);
    }
    #[test]
    fn presentations_exclude_idle_and_do_not_span_refresh_switches(){
        let mut frames=Frames::default();
        let t=Instant::now();
        for (ms,hz,active) in [(0,60.,true),(16,60.,true),(30,60.,false),
            (2800,60.,true),(2809,120.,true),(2816,120.,true),(2838,120.,true)]{
            let start=t+Duration::from_millis(ms);
            frames.observe(Frame{start,acquiring:start,acquired:start,rendered:start,submitted:start,
                returned:start+Duration::from_millis(2),active,refresh:hz});
        }
        assert_eq!(frames.all.n,7);
        assert_eq!(frames.interactive[0].interval.max,16_000);
        assert_eq!(frames.interactive[0].interval.n,1);
        assert_eq!(frames.interactive[3].interval.n,2);
        assert_eq!(frames.interactive[3].above_150_percent,1);
    }
}
