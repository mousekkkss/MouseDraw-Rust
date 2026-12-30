use crate::{Check,Flow,Output,Result,Settings,STOP,client::identifier,flow,http::{Http,Issue},media,stopped};
use serde_json::{Value,json};
use std::time::Duration;
use tokio::time::{sleep,timeout};

const UNCERTAIN:&str="未能确认任务状态，未重复提交。请先在 Rat Image AI 控制台核对";
const FAILED:&str="Rat Image AI 任务失败，未重新生成。请在本机控制台查看详情";

fn state(reply:&Value)->Result<String>{
    if !reply.is_object(){return Err(UNCERTAIN.into())}
    let status=reply["status"].as_str().or_else(||reply["output"]["status"].as_str()).unwrap_or("");
    if status.len()>48{return Err(UNCERTAIN.into())}
    let status=status.trim().to_ascii_uppercase();
    if matches!(status.as_str(),"CANCELLED"|"CANCELED"|"STOPPED"){return Err(STOP.into())}
    let err=|v:&Value|!v.is_null()&&v!=false&&v!="";
    if err(&reply["error"])||err(&reply["output"]["error"])
        ||matches!(status.as_str(),"FAILED"|"ERROR"|"TIMEOUT"|"TIMED_OUT"|"EXPIRED"){
        return Err(FAILED.into())
    }
    Ok(status)
}
fn job_id(reply:&Value)->Option<&str>{
    ["id","job_id"].into_iter().find_map(|k|reply[k].as_str().filter(|s|{
        (1..=190).contains(&s.len())&&s.bytes().all(|v|v.is_ascii_alphanumeric()||matches!(v,b'-'|b'_'|b'.'|b':'))
    }))
}
async fn wait(millis:u64,cancel:Check<'_>)->Result<()>{
    let mut remaining=millis;
    while remaining>0{
        stopped(cancel)?;
        let step=remaining.min(40);
        sleep(Duration::from_millis(step)).await;
        remaining-=step;
    }
    stopped(cancel)
}
struct Submission<'a>{
    http:&'a Http,
    flow:&'static Flow,
    key:String,
    job:Option<String>,
    finished:bool,
}
impl Submission<'_>{
    fn body(&self,action:&str)->Value{
        json!({
            "action":action,"workflow_key":self.flow.id,"workflow_label":self.flow.name,
            "local_image_mode_enabled":true,"localImageModeEnabled":true
        })
    }

    async fn execute(&mut self,input:Value,cancel:Check<'_>,progress:&mut dyn FnMut(&str,f32))->Result<Vec<Vec<u8>>>{
        stopped(cancel)?;
        progress("正在提交",0.12);
        stopped(cancel)?;
        let mut run=self.body("run");
        run["input"]=input;
        run["submission_id"]=self.key.clone().into();
        run["generation_type"]="image".into();
        run["billing_units"]=1.into();
        for key in ["worker_reuse_enabled","persist_generation_assets","persist_stream_preview"]{run[key]=false.into()}
        // This is the only call which can start a job. Once the request has
        // left, uncertainty can be resolved only by querying its submission ID.
        let mut reply=match self.http.router(run,180_000,cancel).await{
            Ok(value)=>value,
            Err(Issue::Ambiguous)=>json!({"status":"SUBMITTING"}),
            Err(e)=>return Err(e.into()),
        };
        loop{
            let status=state(&reply)?;
            let pending=status=="SUBMITTING"||reply["router_submission_state"]=="pending"||reply["submission_state"]=="pending";
            if pending{
                if self.job.is_some(){return Err(UNCERTAIN.into())}
                progress("等待本机服务受理",0.2);
                wait(750,cancel).await?;
                let mut query=self.body("submission_status");
                query["submission_id"]=self.key.clone().into();
                reply=self.http.router(query,16_000,cancel).await.map_err(|_|UNCERTAIN)?;
                continue
            }
            if let Some(id)=job_id(&reply){
                if self.job.as_deref().is_some_and(|old|old!=id){return Err(UNCERTAIN.into())}
                self.job=Some(id.into());
            }
            if matches!(status.as_str(),"COMPLETED"|"SUCCESS"|"DONE")||(status.is_empty()&&!media::entries(&reply).is_empty()){
                self.finished=true;
                stopped(cancel)?;
                progress("读取生成的静态图片",0.88);
                return media::collect(self.http,&reply,self.flow.sheet,cancel).await
            }
            let id=self.job.as_ref().ok_or(UNCERTAIN)?;
            match status.as_str(){
                "QUEUED"|"IN_QUEUE"|"PENDING"|"STARTING"=>progress("正在排队",0.28),
                ""|"RUNNING"|"IN_PROGRESS"|"PROCESSING"=>progress("正在生成",0.60),
                _=>return Err(UNCERTAIN.into()),
            }
            let sig=reply["router_status_signature"].as_str()
                .filter(|v|v.len()<=2048&&!v.contains("://")&&!v.chars().any(char::is_control))
                .unwrap_or("");
            wait(if sig.is_empty(){900}else{180},cancel).await?;
            let mut query=self.body("status");
            query["job_id"]=id.clone().into();
            query["known_status_signature"]=sig.into();
            query["long_poll_ms"]=if sig.is_empty(){0}else{6000}.into();
            reply=self.http.router(query,25_000,cancel).await.map_err(|_|UNCERTAIN)?;
        }
    }
}

pub(crate) async fn generate(http:&Http,settings:Settings,input:Value,cancel:Check<'_>,
    progress:&mut dyn FnMut(&str,f32))->Result<Output>{
    let mut task=Submission{http,flow:flow(&settings.flow).ok_or(FAILED)?,
        key:format!("mousedraw-{}",identifier()?),job:None,finished:false};
    let response=timeout(Duration::from_secs(25*60),task.execute(input,cancel,progress)).await;
    if cancel(){
        if !task.finished&&let Some(job_id)=&task.job{
            let mut cancel_request=task.body("cancel");
            cancel_request["job_id"]=job_id.clone().into();
            let _=http.router(cancel_request,6000,&||false).await;
        }
        return Err(STOP.into())
    }
    let pictures=response.map_err(|_|"等待已超过 25 分钟，未重复提交。请在 Rat Image AI 核对状态")??;
    Ok(Output{pictures,settings})
}
