//! The NovelAI authorization header is installed only on one fixed HTTPS
//! origin. Neither a service reply nor a project can choose a destination.
//! All operations are one shot, including failures before response headers.
use super::*;
use mousedraw_vault::Token;
use reqwest::{Client,header::{HeaderValue,AUTHORIZATION,CACHE_CONTROL,ACCEPT,CONTENT_TYPE}};
use std::{sync::atomic::{AtomicU8,Ordering},time::Duration};
use zeroize::Zeroizing;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
#[repr(u8)]
pub enum Step{ #[default] Queued, Preparing, Encoding, Submitting, Reading, Saving, Ready }
impl Step{
    pub fn name(self)->&'static str{
        match self{Self::Queued=>"等待处理",Self::Preparing=>"准备裁片",Self::Encoding=>"编码参考图",
            Self::Submitting=>"已发送，等待响应",Self::Reading=>"读取图片",Self::Saving=>"写入本机历史",Self::Ready=>"已完成"}
    }
}
#[derive(Clone,Default)]
pub struct Progress(Arc<AtomicU8>);
impl Progress{
    pub fn update(&self,state:Step){self.0.store(state as u8,Ordering::Release);}
    pub fn step(&self)->Step{
        match self.0.load(Ordering::Acquire){
            1=>Step::Preparing,2=>Step::Encoding,3=>Step::Submitting,4=>Step::Reading,
            5=>Step::Saving,6=>Step::Ready,_=>Step::Queued
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum NovelRoute{Balance,Image,Encode,Upscale}
impl NovelRoute{
    fn url(self)->&'static str{match self{
        Self::Balance=>"https://image.novelai.net/user/subscription",
        Self::Image=>"https://image.novelai.net/ai/generate-image",
        Self::Encode=>"https://image.novelai.net/ai/encode-vibe",
        Self::Upscale=>"https://image.novelai.net/ai/upscale",
    }}
    fn cap(self)->usize{match self{Self::Balance=>256<<10,Self::Encode=>4<<20,_=>MAX_REPLY}}
    fn seconds(self)->u64{match self{Self::Balance=>11,Self::Encode=>75,_=>240}}
    fn accept(self)->&'static str{match self{
        Self::Balance=>"application/json",Self::Encode=>"application/octet-stream",_=>"application/zip",
    }}
}
pub(crate) struct Call{
    pub route:NovelRoute,
    pub body:Option<Vec<u8>>,
    pub cap:usize,
}
struct Limited{
    bytes:Vec<u8>,
}
impl std::io::Write for Limited{
    fn write(&mut self,input:&[u8])->std::io::Result<usize>{
        if input.len()>MAX_BODY.saturating_sub(self.bytes.len()){
            return Err(std::io::Error::other("请求体过大"));
        }
        self.bytes.try_reserve(input.len()).map_err(|_|std::io::Error::other(BUDGET))?;
        self.bytes.extend_from_slice(input);Ok(input.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
impl Call{
    pub fn novel(route:NovelRoute,body:Option<Value>)->Result<Self>{
        if (route==NovelRoute::Balance)!=body.is_none(){return Err("请求和接口不匹配".into());}
        let body=if let Some(v)=body{
            let mut b=Limited{bytes:Vec::new()};
            serde_json::to_writer(&mut b,&v).map_err(|_|"生成请求超过 64 MiB，未发送")?;
            Some(b.bytes)
        }else{None};
        Ok(Self{route,body,cap:route.cap()})
    }
    pub fn bounded(mut self,bytes:usize)->Self{self.cap=self.cap.min(bytes);self}
}
pub(crate) trait Exchange{
    fn exchange(&mut self,call:Call,ctx:&Context)->Result<Vec<u8>>;
}
pub(crate) struct Connector<'a>{
    runtime:tokio::runtime::Runtime,client:Client,token:&'a Token
}
const NO_LINK:&str="无法建立生成服务连接";
const LOST:&str="请求未收到完整答复，可能已计费。请先检查服务状态，未重新提交";
const STOPPED:&str="已停止等待。已发送的请求可能产生费用，请在服务端查看";
const OVER:&str="服务响应超过允许的大小，已停止接收";
fn status(code:u16)->&'static str{
    match code{
        300..=399=>"已拒绝服务重定向，未向其他地址发送密钥",
        400|422=>"服务未接受这组参数，请检查提示词、尺寸和模型",
        401|403=>"凭据无效或没有生成权限，请检查本机密钥",
        402=>"账户可用额度不足，请检查剩余 Anlas",
        413=>"图片或请求体太大，请缩小区域或减少参考图",
        429=>"服务繁忙或达到用量限制，未重新提交",
        _=>"服务暂时无法完成请求，未重新提交",
    }
}
impl<'a> Connector<'a>{
    pub fn novel(token:&'a Token)->Result<Self>{
        let runtime=tokio::runtime::Builder::new_current_thread().enable_all()
            .max_blocking_threads(2).build().map_err(|_|NO_LINK)?;
        let client={
            let _scope=runtime.enter();
            Client::builder().no_proxy().https_only(true).http1_only()
                .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
                .connect_timeout(Duration::from_secs(10))
                .pool_max_idle_per_host(0)
                .user_agent(concat!("MouseDraw-Rust/",env!("CARGO_PKG_VERSION")))
                .build().map_err(|_|NO_LINK)?
        };
        Ok(Self{runtime,client,token})
    }
    async fn fetch(&self,call:Call)->Result<Vec<u8>>{
        if call.cap==0{return Err(BUDGET.into());}
        let route=call.route;
        let builder=if let Some(b)=call.body{
            self.client.post(route.url()).header(CONTENT_TYPE,"application/json").body(b)
        }else{self.client.get(route.url())};
        let mut value=Zeroizing::new(String::with_capacity(7+self.token.expose().len()));
        value.push_str("Bearer ");value.push_str(self.token.expose());
        let mut auth=HeaderValue::from_str(&value).map_err(|_|"密钥包含无效字符")?;
        auth.set_sensitive(true);
        let connect_error=if route==NovelRoute::Balance{NO_LINK}else{LOST};
        let mut response=builder.header(ACCEPT,route.accept()).header(CACHE_CONTROL,"no-store")
            .header(AUTHORIZATION,auth).timeout(Duration::from_secs(route.seconds()))
            .send().await.map_err(|_|connect_error)?;
        if !response.status().is_success(){return Err(status(response.status().as_u16()).into());}
        let n=response.content_length().unwrap_or_default();
        if n>call.cap as u64{return Err(OVER.into());}
        let mut bytes=vec![];
        bytes.try_reserve_exact(n as usize).map_err(|_|BUDGET)?;
        while let Some(chunk)=response.chunk().await.map_err(|_|connect_error)?{
            let end=bytes.len().checked_add(chunk.len()).ok_or(OVER)?;
            if end>call.cap{return Err(OVER.into());}
            if end>bytes.capacity(){
                let cap=bytes.capacity().saturating_mul(2).max(end).max(16<<10).min(call.cap);
                bytes.try_reserve_exact(cap-bytes.len()).map_err(|_|BUDGET)?;
            }
            bytes.extend_from_slice(&chunk);
        }
        if bytes.is_empty(){return Err("服务返回空数据".into());}
        Ok(bytes)
    }
}
impl Exchange for Connector<'_>{
    fn exchange(&mut self,call:Call,ctx:&Context)->Result<Vec<u8>>{
        ctx.checkpoint()?;
        self.runtime.block_on(async {
            let future=self.fetch(call);
            tokio::pin!(future);
            loop{
                if ctx.cancelled(){return Err(STOPPED.into());}
                tokio::select!{
                    biased;
                    r=&mut future=>return r,
                    _=tokio::time::sleep(Duration::from_millis(32))=>{}
                }
            }
        })
    }
}

#[cfg(test)]mod tests{
    use super::*;
    #[test]
    fn endpoint_methods_caps_and_permanent_refusals(){
        for r in [NovelRoute::Image,NovelRoute::Encode,NovelRoute::Upscale]{
            assert!(r.url().starts_with("https://image.novelai.net/ai/"));
            assert!(Call::novel(r,None).is_err());
            assert_eq!(Call::novel(r,Some(json!({}))).unwrap().bounded(11).cap,11);
        }
        assert!(Call::novel(NovelRoute::Balance,Some(json!({}))).is_err());
        assert!(status(301).contains("重定向"));
        assert!(status(429).contains("未重新提交"));
    }
}
