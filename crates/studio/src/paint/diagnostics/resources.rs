//! One sampler per opted-in run. No operating-system queries on the UI
//! or drawing threads, and no timer driving an otherwise idle window.
use serde::Serialize;
use std::{
    sync::{Arc, Mutex, mpsc::{self, SyncSender}},
    time::{Duration,Instant},
};

#[derive(Clone,Copy,Default)]
struct Readout{
    resident:Option<u64>,
    cpu:Option<u64>,
}
#[derive(Clone,Copy,Default,Serialize)]
pub(super) struct Usage{
    pub polls:u64,
    pub resident_samples:u64,
    pub resident_first_bytes:Option<u64>,
    pub resident_last_bytes:Option<u64>,
    pub resident_sampled_peak_bytes:Option<u64>,
    pub cpu_clock_samples:u64,
    pub cpu_intervals:u64,
    pub cpu_elapsed_us:Option<u64>,
    pub cpu_process_us:Option<u64>,
    pub average_cpu_one_core_percent:Option<f64>,
    #[serde(skip)]
    previous:Option<(Instant,u64)>,
}
impl Usage{
    fn observe(&mut self,at:Instant,reading:Readout){
        self.polls+=1;
        if let Some(bytes)=reading.resident{
            self.resident_samples+=1;
            self.resident_first_bytes.get_or_insert(bytes);
            self.resident_last_bytes=Some(bytes);
            self.resident_sampled_peak_bytes=Some(self.resident_sampled_peak_bytes.unwrap_or(0).max(bytes));
        }
        let last=std::mem::replace(&mut self.previous,reading.cpu.map(|value|(at,value)));
        let Some(cpu)=reading.cpu else{return;};
        self.cpu_clock_samples+=1;
        let Some((when,old))=last else{return;};
        let Some(span)=at.checked_duration_since(when)else{return;};
        let Some(consumed)=cpu.checked_sub(old)else{return;};
        let Ok(micros)=u64::try_from(span.as_micros())else{return;};
        if micros==0{return;}
        self.cpu_intervals+=1;
        let wall=self.cpu_elapsed_us.unwrap_or(0).saturating_add(micros);
        let total=self.cpu_process_us.unwrap_or(0).saturating_add(consumed);
        self.cpu_elapsed_us=Some(wall);
        self.cpu_process_us=Some(total);
        self.average_cpu_one_core_percent=Some(total as f64*100./wall as f64);
    }
}

#[derive(Default)]
pub(super) struct Sampler{
    signal:Option<SyncSender<()>>,
    state:Arc<Mutex<Usage>>,
    pub usage:Usage,
}
impl Sampler{
    pub fn start()->Self{
        let mut sampler=Self::default();
        // Even the GPU callback tests only exercise generated observations.
        if cfg!(test){return sampler;}
        let shared=sampler.state.clone();
        let (tx,rx)=mpsc::sync_channel(0);
        if std::thread::Builder::new().name("local-resource-sample".into()).spawn(move||{
            loop{
                // Take all potentially slow readings before the short copy lock.
                let reading=read_process();
                let at=Instant::now();
                shared.lock().unwrap_or_else(|e|e.into_inner()).observe(at,reading);
                if !matches!(rx.recv_timeout(Duration::from_secs(1)),Err(mpsc::RecvTimeoutError::Timeout)){
                    break;
                }
            }
        }).is_ok(){
            sampler.signal=Some(tx);
        }
        sampler
    }
    pub fn stop(&mut self){
        // Disconnect wakes the worker without waiting for its next timeout.
        // Freeze the last published observation for repeatable exports.
        self.signal=None;
        self.usage=*self.state.lock().unwrap_or_else(|e|e.into_inner());
    }
}

#[cfg(any(test,target_os="linux",target_os="android"))]
fn rss(status:&str)->Option<u64>{
    let raw=status.lines().find_map(|s|s.strip_prefix("VmRSS:"))?;
    let mut fields=raw.split_whitespace();
    let n=fields.next()?.parse::<u64>().ok()?;
    if fields.next()? != "kB" || fields.next().is_some(){return None;}
    n.checked_mul(1024)
}
#[cfg(any(target_os="linux",target_os="android"))]
fn read_process()->Readout{
    use std::io::Read;
    let mut status=String::new();
    let resident=std::fs::File::open("/proc/self/status").ok()
        .and_then(|file|file.take(64*1024).read_to_string(&mut status).ok())
        .and_then(|_|rss(&status));
    let mut t=std::mem::MaybeUninit::<libc::timespec>::uninit();
    // SAFETY: the process clock writes exactly one timespec on success.
    let cpu=if unsafe{libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID,t.as_mut_ptr())}==0{
        let value=unsafe{t.assume_init()};
        u64::try_from(value.tv_sec).ok().and_then(|n|n.checked_mul(1_000_000))
            .and_then(|us|us.checked_add(u64::try_from(value.tv_nsec).ok()?/1000))
    }else{None};
    Readout{resident,cpu}
}

#[cfg(windows)]
fn read_process()->Readout{
    use windows_sys::Win32::{
        Foundation::FILETIME,
        System::{
            ProcessStatus::{GetProcessMemoryInfo,PROCESS_MEMORY_COUNTERS},
            Threading::{GetCurrentProcess,GetProcessTimes},
        },
    };
    fn ticks(v:FILETIME)->u64{
        u64::from(v.dwHighDateTime)<<32|u64::from(v.dwLowDateTime)
    }
    // SAFETY: the pseudo-handle belongs to this process and does not need
    // closing. Output buffers are distinct, correctly sized Win32 PODs.
    unsafe{
        let proc=GetCurrentProcess();
        let mut ram:PROCESS_MEMORY_COUNTERS=std::mem::zeroed();
        let size=std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        ram.cb=size;
        let resident=(GetProcessMemoryInfo(proc,&mut ram,size)!=0).then_some(ram.WorkingSetSize as u64);
        let mut created:FILETIME=std::mem::zeroed();
        let mut exited:FILETIME=std::mem::zeroed();
        let mut kernel:FILETIME=std::mem::zeroed();
        let mut user:FILETIME=std::mem::zeroed();
        let cpu=(GetProcessTimes(proc,&mut created,&mut exited,&mut kernel,&mut user)!=0)
            .then(||ticks(kernel).saturating_add(ticks(user))/10);
        Readout{resident,cpu}
    }
}
#[cfg(not(any(target_os="linux",target_os="android",windows)))]
fn read_process()->Readout{Readout::default()}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn unavailable_or_reset_counters_never_look_like_idle_time(){
        let mut u=Usage::default();
        let t=Instant::now();
        for (sec,bytes,cpu) in [
            (0,Some(1024),Some(400)), (1,None,None), (2,Some(4096),Some(9_000_000)),
            (3,Some(3072),Some(0)),(5,None,Some(3_000_000)),
        ]{
            u.observe(t+Duration::from_secs(sec),Readout{resident:bytes,cpu});
        }
        assert_eq!((u.polls,u.resident_samples,u.cpu_clock_samples,u.cpu_intervals),(5,3,4,1));
        assert_eq!(u.resident_first_bytes,Some(1024));
        assert_eq!(u.resident_last_bytes,Some(3072));
        assert_eq!(u.resident_sampled_peak_bytes,Some(4096));
        assert_eq!(u.cpu_process_us,Some(3_000_000));
        assert_eq!(u.cpu_elapsed_us,Some(2_000_000));
        assert_eq!(u.average_cpu_one_core_percent,Some(150.));
        let mut sampler=Sampler::start();
        assert!(sampler.signal.is_none());
        sampler.stop();
        assert_eq!(sampler.usage.polls,0);
        assert!(sampler.usage.cpu_process_us.is_none());
    }
    #[test]
    fn parse_only_resident_pages_with_kernel_units(){
        assert_eq!(rss("Name: mock\nVmHWM: 100 kB\nVmRSS:\t64 kB\n"),Some(65536));
        for s in ["VmRSS: 64 bytes","VmRSS: -1 kB","VmRSS: 18446744073709551615 kB","VmPeak: 80 kB"]{
            assert_eq!(rss(s),None);
        }
    }
}
