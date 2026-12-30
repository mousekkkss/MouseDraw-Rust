use super::*;
use std::{
    cell::Cell,
    io::{BufRead,BufReader,Read,Write},
    net::{TcpListener,TcpStream},
    sync::{Arc,Mutex,atomic::{AtomicBool,AtomicUsize,Ordering}},
    thread::{self,JoinHandle},
    time::Duration,
};

#[derive(Default)]
struct Sim{
    stop:AtomicBool,
    pid:AtomicUsize,
    requests:Mutex<Vec<Value>>,
    redirected:AtomicBool,
    previews:AtomicUsize,
}
struct Local{
    sim:Arc<Sim>,
    worker:Option<JoinHandle<()>>,
    client:Client,
}
impl Local{
    fn new()->Self{
        let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let client=Client::new(listener.local_addr().unwrap().port()).unwrap();
        let sim=Arc::new(Sim::default());
        let srv=sim.clone();
        let worker=thread::spawn(move||{
            while !srv.stop.load(Ordering::Acquire){
                match listener.accept(){
                    Ok((stream,peer))=>{assert!(peer.ip().is_loopback());srv.respond(stream)}
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>thread::sleep(Duration::from_millis(2)),
                    Err(e)=>panic!("loopback fixture: {e}"),
                }
            }
        });
        Self{sim,client,worker:Some(worker)}
    }
    fn job(&self)->Job{
        let mut job=request(FLOWS[0].id);
        job.token=self.client.catalog(false,&||false).unwrap().token.clone();
        job
    }
}
impl Drop for Local{
    fn drop(&mut self){
        self.sim.stop.store(true,Ordering::Release);
        if let Some(handle)=self.worker.take(){let _=handle.join();}
    }
}

impl Sim{
    fn respond(&self,mut s:TcpStream){
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r=BufReader::new(&s);
        let mut line=String::new();
        if r.read_line(&mut line).unwrap_or(0)==0{return}
        let path=line.split_whitespace().nth(1).unwrap().to_owned();
        let mut len=0usize;
        loop{
            line.clear();
            if r.read_line(&mut line).unwrap_or(0)==0{return}
            if line=="\r\n"{break}
            let lower=line.to_ascii_lowercase();
            assert!(!lower.starts_with("cookie:")&&!lower.starts_with("authorization:"));
            if let Some(length)=lower.strip_prefix("content-length:"){len=length.trim().parse().unwrap();}
        }
        assert!(len<=1024*1024);
        let mut data=vec![0;len];
        r.read_exact(&mut data).unwrap();
        let mut header="200 OK";
        let bytes=match path.as_str(){
            "/api/local-health"=>json!({"ok":true,"service":"rat-image-ai-local","pid":11+self.pid.load(Ordering::Relaxed)}).to_string().into_bytes(),
            "/workflow/Easy%20Use%20Workflow.runsync-body.json"=>xl().to_string().into_bytes(),
            "/workflow/model-catalog.json"|"/workflow/lora-catalog.json"=>b"[]".to_vec(),
            "/api/local-model-preview-thumbnail/card.png"=>{
                self.previews.fetch_add(1,Ordering::Relaxed);
                png()
            }
            "/api/local-model-preview/card.png"=>{
                header="302 Found\r\nLocation: /unapproved";
                Vec::new()
            }
            "/api/local-runpod-output?file=result"=>png(),
            http::ROUTER=>{
                let body:Value=serde_json::from_slice(&data).unwrap();
                self.requests.lock().unwrap().push(body.clone());
                match body["action"].as_str().unwrap(){
                    "get_model_catalog_cache"=>json!({"entries":[{"kind":"checkpoint","path":"cloud.ckpt","cachedPreviewUrl":"/api/local-model-preview/card.png"}]}),
                    // Lose the response after the service has accepted this request.
                    "run"=>return,
                    "submission_status"=>json!({"status":"IN_QUEUE","job_id":"job-42"}),
                    "status"=>json!({"status":"COMPLETED","output":{"images":[{"localDownloadUrl":"/api/local-runpod-output?file=result"}]}}),
                    "cancel"=>json!({"status":"CANCELLED"}),
                    _=>panic!("unexpected action"),
                }.to_string().into_bytes()
            }
            p if p.starts_with("/workflow/")=>{header="404 Not Found";Vec::new()}
            _=>{self.redirected.store(true,Ordering::Release);Vec::new()}
        };
        write!(s,"HTTP/1.1 {header}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).unwrap();
        s.write_all(&bytes).unwrap();
    }
}

#[test]
fn explicit_approval_and_journal_recovery_never_repeat_run(){
    let fixture=Local::new();
    let job=fixture.job();
    assert!(fixture.client.run(job,false,&||false,&mut |_,_|{}).is_err());
    let mut unknown=fixture.job();
    unknown.token="old".into();
    assert!(fixture.client.run(unknown,true,&||false,&mut |_,_|{}).is_err());
    let output=fixture.client.run(fixture.job(),true,&||false,&mut |_,_|{}).unwrap();
    assert_eq!(output.pictures,vec![png()]);
    let requests=fixture.sim.requests.lock().unwrap();
    let actions=requests.iter().map(|v|v["action"].as_str().unwrap()).collect::<Vec<_>>();
    assert_eq!(actions,["get_model_catalog_cache","run","submission_status","status"]);
    assert_eq!(requests[1]["submission_id"],requests[2]["submission_id"]);
    assert_eq!(requests[3]["job_id"],"job-42");
    assert_eq!(requests[1]["generation_type"],"image");
    assert!(!requests[1].to_string().contains("cookie"));
}

#[test]
fn accepted_job_can_be_cancelled_once(){
    let fixture=Local::new();
    let stop=Cell::new(false);
    let result=fixture.client.run(fixture.job(),true,&||stop.get(),&mut |_,v|{
        if v>=0.28{stop.set(true)}
    });
    assert!(result.is_err_and(|e|e.contains("取消")));
    let requests=fixture.sim.requests.lock().unwrap();
    assert_eq!(requests.len(),4);
    assert_eq!(requests[3]["action"],"cancel");
    assert_eq!(requests[3]["job_id"],"job-42");
}

#[test]
fn preview_cache_is_bounded_to_the_slot_and_server_generation(){
    let fixture=Local::new();
    let job=fixture.job();
    let c=fixture.client.clone();
    assert_eq!(c.catalog(true,&||false).unwrap().token,job.token);
    let preview=|kind:&str,large:bool|c.preview(&job.token,kind,"cloud.ckpt",large,&||false);
    assert!(preview("lora",false).unwrap().is_none());
    for _ in 0..2{assert_eq!(preview("model",false).unwrap().unwrap().as_ref(),png())}
    assert_eq!(fixture.sim.previews.load(Ordering::Relaxed),1);
    assert!(preview("model",true).is_err());
    assert!(!fixture.sim.redirected.load(Ordering::Acquire));
    fixture.sim.pid.store(1,Ordering::Relaxed);
    assert_ne!(c.catalog(false,&||false).unwrap().token,job.token);
    assert!(preview("model",false).is_err());
}

fn advance(a:&mut relay::Bridge,b:&mut relay::Bridge){
    a.tick().unwrap();
    while let Some(packet)=a.take_frame(){b.receive(&packet).unwrap();}
}

#[test]
fn paired_client_cannot_approve_replay_or_resubmit_after_disconnect(){
    let fixture=Local::new();
    let mut host=relay::Bridge::host(&fixture.client,8*MIB).unwrap();
    let mut guest=relay::Bridge::guest(&host.take_frame().unwrap(),8*MIB).unwrap();
    let remote=guest.client().unwrap();
    assert!(remote.is_remote());
    let gone=remote.clone();
    let submitted=Arc::new(AtomicBool::new(false));
    let stage=submitted.clone();
    let work=thread::spawn(move||{
        let c=remote.catalog(false,&||false).unwrap();
        let next=remote.catalog(true,&||false).unwrap();
        assert!(Arc::ptr_eq(&c,&next));
        let picture=remote.preview(&c.token,"model","cloud.ckpt",false,&||false).unwrap().unwrap();
        assert_eq!(picture.as_ref(),png());
        for approve in [false,true]{
            let mut j=request("easy-use");
            j.token=c.token.clone();
            j.mode="image".into();
            j.image=Some(png());
            let res=remote.run(j,true,&||false,&mut |_,p|{if p>=0.28{stage.store(true,Ordering::Release);}});
            if !approve{assert!(res.is_err_and(|s|s.contains("未确认")))}else{assert!(res.is_err())}
        }
    });
    let mut prompts=0;
    let deadline=std::time::Instant::now()+Duration::from_secs(15);
    while !work.is_finished()&&!submitted.load(Ordering::Acquire){
        assert!(std::time::Instant::now()<deadline);
        advance(&mut guest,&mut host);
        advance(&mut host,&mut guest);
        if let Some(review)=host.review(){
            let nonce=review.nonce;
            assert_eq!(review.model,"cloud.ckpt");
            assert!(guest.decide(nonce,true).is_err());
            assert!(host.decide(nonce.wrapping_add(1),true).is_err());
            prompts+=1;
            host.decide(nonce,prompts==2).unwrap();
            assert!(host.decide(nonce,true).is_err());
        }
        thread::sleep(Duration::from_millis(3));
    }
    assert_eq!(prompts,2);
    assert!(submitted.load(Ordering::Acquire));
    drop(host);
    drop(guest);
    work.join().unwrap();
    assert!(gone.health(&||false).is_err());
    loop{
        let records=fixture.sim.requests.lock().unwrap();
        if records.iter().any(|v|v["action"]=="cancel"){
            assert_eq!(records.iter().filter(|v|v["action"]=="run").count(),1);
            assert_eq!(records.iter().filter(|v|v["action"]=="cancel").count(),1);
            break
        }
        drop(records);
        assert!(std::time::Instant::now()<deadline);
        thread::sleep(Duration::from_millis(10));
    }
}
