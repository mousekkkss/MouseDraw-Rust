//! Rat Image AI. Only settings are portable. The installed local service supplies
//! the graph and owns its provider credentials. Run synchronous calls off the UI thread.
#![forbid(unsafe_code)]

mod catalog;
mod client;
mod graph;
mod http;
mod media;
pub mod relay;
mod settings;
mod task;

pub use catalog::{Catalog,Entry,Template,compatible};
pub use client::{Client,Health};
pub use settings::{Estimate,FLOWS,Flow,Lora,SAMPLERS,SCHEDULERS,Settings,flow};

pub const DEFAULT_PORT:u16=8010;
const MIB:usize=1024*1024;
const MAX_MEDIA:usize=48*MIB;
const STOP:&str="已取消等待。已提交的任务可能产生费用，请在 Rat Image AI 中核对";
const STALE:&str="工作流或可用模型已变动，请刷新目录后重新确认";
type Check<'a>=&'a dyn Fn()->bool;
type Result<T>=std::result::Result<T,String>;

/// Do not derive serde or Debug for prompts and raw media. Authorization belongs
/// to the initiating UI and is never loaded from a project.
pub struct Job{
    pub token:String,
    pub settings:Settings,
    pub prompt:String,
    pub negative:String,
    pub mode:String,
    pub width:u32,
    pub height:u32,
    pub seed:u32,
    pub strength:f32,
    pub image:Option<Vec<u8>>,
    pub mask:Option<Vec<u8>>,
    pub refs:Vec<Vec<u8>>,
}

pub struct Output{
    pub pictures:Vec<Vec<u8>>,
    pub settings:Settings,
}

fn stopped(cancel:Check<'_>)->Result<()>{
    if cancel(){Err(STOP.into())}else{Ok(())}
}

#[cfg(test)]
mod tests;
