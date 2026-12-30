//! No public API accepts a URL. All paths are constructed from constants,
//! typed slot lookups or an opaque local output query.
use crate::{Check,MIB,Result,STOP};
use reqwest::{Client,Response,header,redirect};
use serde_json::Value;
use std::{future::Future,time::Duration};

pub(crate) const ROUTER:&str="/api/local-runpod-router";
const INVALID:&str="本机服务的响应格式无效";
const TOO_LARGE:&str="Rat Image AI 返回的内容超过安全限制";
const OFFLINE:&str="无法连接 Rat Image AI，请确认本机端口和服务状态";
const PREFIX:&str="/api/local-model-preview/";
const SMALL:&str="/api/local-model-preview-thumbnail/";
const OUTPUT:&str="/api/local-runpod-output?";

pub(crate) fn local_preview(path:&str)->bool{
    let Some(file)=path.strip_prefix(PREFIX) else{return false};
    let Some((name,ext))=file.rsplit_once('.')else{return false};
    file.len()<=768&&matches!(ext.to_ascii_lowercase().as_str(),"jpg"|"jpeg"|"png"|"webp")
        && name.split('/').count()<=6
        &&name.split('/').all(|part|!part.is_empty()&&part.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'-'|b'_')))
}

pub(crate) fn local_output(path:&str)->bool{
    let Some(query)=path.strip_prefix(OUTPUT)else{return false};
    if path.len()>=16_000||query.is_empty()||!query.bytes().all(|c|c.is_ascii_graphic()&&!matches!(c,b'#'|b'\\'|b'@'|b':'|b'?'|b'"'|b'<'|b'>')){return false}
    // The provider may hand out an opaque local identifier. Never accept a
    // second URL, user credentials or routing controls, including encoded ones.
    let q=query.to_ascii_lowercase();
    !["//","%2f%2f","%3a","%5c","%40","%00","%0d","%0a","%25"].iter().any(|v|q.contains(v))
        &&q.split('&').all(|pair|{
            let key=pair.split_once('=').map_or(pair,|v|v.0);
            !key.is_empty()&&key.bytes().all(|b|b.is_ascii_alphanumeric()||b==b'_'||b==b'-')
                && !matches!(key,"url"|"host"|"redirect"|"token"|"access_token"|"key"|"api_key"|"apikey"|"credential"|"password"|"authorization"|"cookie")
        })
}

pub(crate) fn parse(bytes:&[u8],slots:usize)->Result<Value>{
    // Bound the number of structural values before serde allocates a Value
    // tree. Large base64 strings use a byte budget independent of this one.
    let (mut string,mut escape,mut depth,mut count)=(false,false,0usize,0usize);
    for &c in bytes{
        if string{
            if escape{escape=false}
            else if c==b'\\'{escape=true}
            else if c==b'"'{string=false}
        }else{
            match c{
                b'"'=>string=true,
                b'{'|b'['=>{depth+=1;count+=1}
                b'}'|b']'=>depth=depth.saturating_sub(1),
                b','|b':'=>count+=1,
                _=>continue,
            }
            if depth>32||count>slots{return Err(TOO_LARGE.into())}
        }
    }
    serde_json::from_slice(bytes).map_err(|_|INVALID.into())
}

pub(crate) fn block<T>(f:impl Future<Output=Result<T>>)->Result<T>{
    if tokio::runtime::Handle::try_current().is_ok(){
        return Err("请在独立后台工作线程调用 Rat 服务".into())
    }
    let rt=tokio::runtime::Builder::new_current_thread().enable_io().enable_time().build()
        .map_err(|_|"无法启动本机服务通信")?;
    rt.block_on(f)
}

pub(crate) struct Http{
    client:Client,
    pub port:u16,
}

#[derive(Debug)]
pub(crate) enum Issue{Ambiguous,Missing,Rejected(String)}
impl From<Issue> for String{
    fn from(e:Issue)->Self{match e{Issue::Ambiguous=>OFFLINE.into(),Issue::Missing=>"本机服务缺少请求的资源".into(),Issue::Rejected(s)=>s}}
}

impl Http{
    pub fn new(port:u16)->Result<Self>{
        if port<1024{return Err("本机服务端口必须在 1024 到 65535 之间".into())}
        let client=Client::builder().no_proxy().redirect(redirect::Policy::none()).referer(false)
            .retry(reqwest::retry::never()).http1_only().pool_max_idle_per_host(0)
            .no_gzip().no_brotli().no_deflate().no_zstd()
            .connect_timeout(Duration::from_millis(1600)).build().map_err(|_|OFFLINE)?;
        Ok(Self{client,port})
    }

    async fn read(&self,path:&str,post:Option<Vec<u8>>,limit:usize,millis:u64,cancel:Check<'_>)
        ->std::result::Result<Vec<u8>,Issue>{
        if cancel(){return Err(Issue::Rejected(STOP.into()))}
        let url=format!("http://127.0.0.1:{}{}",self.port,path);
        let request=match post{
            Some(bytes) if path==ROUTER&&bytes.len()<=68*MIB=>
                self.client.post(url).header(header::CONTENT_TYPE,"application/json").body(bytes),
            None if path.starts_with("/workflow/")||path=="/api/local-health"||local_output(path)
                ||local_preview(path)||path.strip_prefix(SMALL).is_some_and(|p|local_preview(&format!("{PREFIX}{p}")))=>self.client.get(url),
            _=>return Err(Issue::Rejected("拒绝不支持的本机请求".into())),
        }.header(header::CACHE_CONTROL,"no-store").header(header::CONNECTION,"close")
            .timeout(Duration::from_millis(millis));
        let operation=async{
            let response=request.send().await.map_err(|_|Issue::Ambiguous)?;
            receive(response,limit).await
        };
        tokio::pin!(operation);
        loop{
            tokio::select!{
                result=&mut operation=>return result,
                _=tokio::time::sleep(Duration::from_millis(35))=>{
                    if cancel(){return Err(Issue::Rejected(STOP.into()))}
                }
            }
        }
    }

    pub async fn health(&self,cancel:Check<'_>)->Result<Value>{
        let bytes=self.read("/api/local-health",None,8192,1800,cancel).await?;
        parse(&bytes,256)
    }
    pub async fn workflow(&self,file:&str,max:usize,cancel:Check<'_>)->Result<Value>{
        if !matches!(file,"model-catalog.json"|"lora-catalog.json")
            &&!crate::FLOWS.iter().any(|flow|file==format!("{}.runsync-body.json",flow.file())){
            return Err("工作流不受支持".into())
        }
        let bytes=self.read(&format!("/workflow/{file}"),None,max,20_000,cancel).await?;
        parse(&bytes,if max<MIB{8192}else{400_000})
    }
    pub async fn router(&self,body:Value,millis:u64,cancel:Check<'_>)->std::result::Result<Value,Issue>{
        let (max,slots)=match body["action"].as_str(){
            Some("get_model_catalog_cache")=>(64*MIB,800_000),
            Some("run"|"submission_status"|"status")=>(96*MIB,24_000),
            Some("cancel")=>(MIB,4096),
            _=>return Err(Issue::Rejected("操作未授权".into())),
        };
        let bytes=serde_json::to_vec(&body).map_err(|_|Issue::Rejected(INVALID.into()))?;
        drop(body);
        let data=self.read(ROUTER,Some(bytes),max,millis,cancel).await?;
        parse(&data,slots).map_err(Issue::Rejected)
    }
    pub async fn preview(&self,source:&str,large:bool,cancel:Check<'_>)->Result<Vec<u8>>{
        if !local_preview(source){return Err("缩略图地址不可用".into())}
        let route=if large{source.to_owned()}else{source.replacen(PREFIX,SMALL,1)};
        Ok(self.read(&route,None,if large{6*MIB}else{2*MIB},8000,cancel).await?)
    }
    pub async fn output(&self,path:&str,max:usize,cancel:Check<'_>)->Result<Vec<u8>>{
        if max==0||!local_output(path){return Err("缺少有效的本机原图地址".into())}
        Ok(self.read(path,None,max,120_000,cancel).await?)
    }
}

async fn receive(mut response:Response,max:usize)->std::result::Result<Vec<u8>,Issue>{
    let status=response.status();
    if !status.is_success(){
        if status.as_u16()==404{return Err(Issue::Missing)}
        if matches!(status.as_u16(),408|429|502|503|504){return Err(Issue::Ambiguous)}
        return Err(Issue::Rejected(format!("本机服务返回 HTTP {}，已停止请求",status.as_u16())))
    }
    if response.headers().get(header::CONTENT_ENCODING).is_some_and(|v|v!="identity"){
        return Err(Issue::Rejected(INVALID.into()))
    }
    if response.content_length().is_some_and(|n|n>max as u64){return Err(Issue::Rejected(TOO_LARGE.into()))}
    let mut bytes=Vec::new();
    while let Some(chunk)=response.chunk().await.map_err(|_|Issue::Ambiguous)?{
        if chunk.len()>max-bytes.len(){return Err(Issue::Rejected(TOO_LARGE.into()))}
        if bytes.len()+chunk.len()>bytes.capacity(){
            let target=max.min((bytes.len()+chunk.len()).max(bytes.capacity().saturating_mul(2)).max(8192));
            bytes.try_reserve_exact(target-bytes.len()).map_err(|_|Issue::Rejected(TOO_LARGE.into()))?;
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
