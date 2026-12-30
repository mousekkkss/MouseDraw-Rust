//! Exercise local image decoding and two independent drawing replicas in
//! the ordinary application pool. No listeners, tokens or network calls.
use super::*;
use mousedraw_canvas::{Brush,InkPoint,StrokeSpec,Tool,Tiles};
use mousedraw_coop::{Authority,Decoder,Message,Replay,Replica};
use mousedraw_fusion::Plane;
use mousedraw_workset::{Context,Priority,Scheduler,Ticket};
use std::thread;

const ALLOWANCE:usize=48<<20;

fn candidate(ctx:&Context,depth:Depth,epoch:usize)->Result<Value,String>{
    let start=Instant::now();
    let mut pixels=Tiles::default();
    for y in 0..288u32{
        if y.is_multiple_of(16){ctx.checkpoint()?;}
        let row:[[_;4];512]=std::array::from_fn(|x|{
            let x=x as u32;
            let tone=4137+epoch as u32*37+y*131;
            [tone+x*31,tone+x*47+y*71,(x^y)*221+811,65535].map(|q|fixture::word(depth,q))
        });
        pixels.blit([0,y],[512,1],&row,512);
    }
    let image=Plane{area:[0,0,512,288],pixels};
    let payload=image.png(depth,ALLOWANCE,ctx)?;
    let before_decode=Instant::now();
    let checked=mousedraw_generation::response_image(payload.to_vec(),ALLOWANCE,ctx)?;
    let decoded=Plane::decode(&checked,image.area,ALLOWANCE,ctx)?;
    let (size,thumb)=mousedraw_generation::thumbnail(&checked,192,ALLOWANCE,ctx)?;
    let elapsed=before_decode.elapsed();
    if size!=[192,108]||thumb.len()!=192*108*4{return Err("candidate thumbnail mismatch".into());}
    for (coord,page) in image.pixels.iter(){
        if decoded.pixels.tile(coord).is_none_or(|got|got.pixels()!=page.pixels()){
            return Err("candidate decode changed an opaque channel".into());
        }
    }
    Ok(json!({"encoded_bytes":payload.len(),"decode_and_thumbnail_ns":elapsed.as_nanos() as u64,
        "worker_ns":start.elapsed().as_nanos() as u64,"depth":depth,"service_used":false}))
}
#[derive(Default)]
struct Link{frames:u64,bytes:u64}
impl Link{
    fn transfer(&mut self,m:Message)->Result<Message,String>{
        let mut decoder=Decoder::new(ALLOWANCE);let mut message=None;
        for frame in m.frames(ALLOWANCE)?{
            if message.is_some(){return Err("trailing transfer".into());}
            self.frames+=1;self.bytes+=frame.len() as u64;
            message=decoder.push(&frame)?;
        }
        message.ok_or_else(||"missing transfer".into())
    }
    fn flush(&mut self,host:&mut Authority,peer:&mut Replica)->Result<(),String>{
        for _ in 0..32{
            let mut pending=false;
            for m in peer.drain(){
                pending=true;host.receive(peer.device(),self.transfer(m)?)?;
            }
            for m in host.drain(peer.device()){
                pending=true;peer.receive(self.transfer(m)?)?;
            }
            if !pending{return Ok(());}
        }
        Err("unbounded peer acknowledgement loop".into())
    }
    fn join(&mut self,host:&mut Authority,id:u64)->Result<Replica,String>{
        let mut peer=Replica::new(id,ALLOWANCE)?;
        host.receive(id,self.transfer(peer.connect())?)?;
        self.flush(host,&mut peer)?;
        if !peer.ready(){return Err("replica not ready".into());}
        Ok(peer)
    }
}

fn make_replay(id:u64,round:u64)->Replay{
    let x0=24.+round as f32*25.;
    let points=(0..SAMPLES).map(|i|{
        let t=i as f32/(SAMPLES-1) as f32;
        let y=68.+(id as f32-2.5)*(t-0.5)*64.+round as f32*9.;
        InkPoint::new(x0+128.*t,y,0.36+t*0.59,round*PERIOD+i as u64*STEP)
    });
    let mut samples=points.collect::<Vec<_>>();
    let spec=StrokeSpec{seed:id*139+round,tool:Tool::Brush,
        brush:Brush{size:27.,opacity:0.64,pressure_smoothing:0.37,..Brush::studio_default(Tool::Brush)},
        color:if id==2{[57877,5512,474,65535]}else{[74,5223,58437,65535]}};
    Replay{spec,mask:false,layer:1,up:samples.pop(),points:samples}
}

fn peers(ctx:&Context,depth:Depth)->Result<Value,String>{
    let mut wire=Link::default();
    let mut expected=Document::new(256,160,depth)?;
    let mut host=Authority::new(91,1,expected.clone(),ALLOWANCE)?;
    let mut left=wire.join(&mut host,2)?;
    let mut right=wire.join(&mut host,3)?;
    let mut times=Timers::default();
    let mut busy=0;
    for round in 0..4{
        ctx.checkpoint()?;
        let (a,b)=(make_replay(2,round),make_replay(3,round));
        let start=Instant::now();
        for (peer,s) in [(&mut left,&a),(&mut right,&b)]{
            let rendered=s.apply(peer.doc().ok_or("lost view")?)?;
            peer.mark_local(rendered,Some(s.clone()))?;
        }
        busy=busy.max(left.pending()+right.pending());
        let a_offer=left.drain().pop().ok_or("missing first offer")?;
        let b_offer=right.drain().pop().ok_or("missing second offer")?;
        // Hold A's offer, transmit B twice, then release A. Only the first
        // arrival of B may change the authoritative drawing.
        host.receive(3,wire.transfer(b_offer.clone())?)?;
        host.receive(3,wire.transfer(b_offer)?)?;
        host.receive(2,wire.transfer(a_offer)?)?;
        wire.flush(&mut host,&mut left)?;
        wire.flush(&mut host,&mut right)?;
        times.since("two_local_replays_through_ack",start);
        expected=a.apply(&b.apply(&expected)?)?;
        let expected_root=mousedraw_delta::digest(&expected)?;
        if host.revision()!=2*(round+1)||host.stats().duplicates!=round+1
            ||mousedraw_delta::digest(host.doc())?!=expected_root{
            return Err("authoritative order, count or image mismatch".into());
        }
        for peer in [&left,&right]{
            if peer.pending()!=0||peer.conflict().is_some()||peer.revision()!=host.revision()
                ||host.acknowledged(peer.device())!=Some(host.revision())
                ||mousedraw_delta::digest(peer.confirmed().ok_or("missing confirmation")?)?!=expected_root
                ||mousedraw_delta::digest(peer.doc().ok_or("missing view")?)?!=expected_root{
                return Err("replica failed to converge".into());
            }
        }
    }
    Ok(json!({"revisions":host.revision(),"duplicate_offers_ignored":host.stats().duplicates,
        "peak_unconfirmed":busy,"frames":wire.frames,"bytes":wire.bytes,"time_ns":times.report()}))
}

pub(super) struct Background{
    scheduled:Instant,
    work:Vec<(&'static str,Ticket<Window>)>,
}
struct Window{
    begin:Instant,end:Instant,result:Value,
}
fn window(job:impl FnOnce()->Result<Value,String>)->Result<Window,String>{
    let begin=Instant::now();
    let result=job()?;
    Ok(Window{begin,end:Instant::now(),result})
}
impl Background{
    pub fn begin(pool:&Scheduler,case:Case)->Self{
        let mut work=Vec::new();
        let scheduled=Instant::now();
        if case.mixed{
            work.push(("candidate",pool.submit(Priority::Background,ALLOWANCE,move|ctx|{
                window(||candidate(ctx,case.depth,case.epoch))
            }).unwrap()));
            work.push(("peers",pool.submit(Priority::Background,ALLOWANCE,move|ctx|{
                window(||peers(ctx,case.depth))
            }).unwrap()));
        }
        Self{work,scheduled}
    }
    pub fn finish(self,ink:[Instant;2],times:&mut Timers)->Value{
        let mut results=serde_json::Map::new();
        let start=Instant::now();
        for (name,mut task) in self.work{
            loop{
                if let Some(done)=task.try_take(){
                    let Window{begin,end,result}=done.unwrap();
                    let wait=begin-self.scheduled;
                    let overlap=end.min(ink[1]).saturating_duration_since(begin.max(ink[0]));
                    let (runtime,concurrent)=match name{
                        "candidate"=>("candidate_job","candidate_overlap"),
                        _=>("replica_job","replica_overlap"),
                    };
                    times.time(runtime,end-begin);times.time(concurrent,overlap);
                    results.insert(name.into(),json!({"result":result,
                        "since_scheduling_ns":wait.as_nanos() as u64,
                        "wall_overlap_with_burst_ns":overlap.as_nanos() as u64,
                        "deferred_until_ink_idle":begin>=ink[1]}));
                    break;
                }
                assert!(start.elapsed()<Duration::from_secs(40),"stalled {name} worker");
                thread::sleep(Duration::from_millis(1));
            }
        }
        Value::Object(results)
    }
}

#[test]
fn diagnostic_transfer_uses_real_ordering_and_no_transport(){
    let result=peers(&Context::standalone(),Depth::Sixteen).unwrap();
    assert_eq!(result["revisions"],8);
    assert_eq!(result["duplicate_offers_ignored"],4);
}
