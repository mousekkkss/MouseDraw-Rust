//! Portable generation plans and single, explicitly initiated still-image jobs.
//! Projects can describe a crop and drawing parameters, never transport settings
//! or authority to run. All image preparation and service I/O run off the UI.
#![forbid(unsafe_code)]

use mousedraw_refine::{Frame,Area,Bytes};
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};
use serde_json::{Value,json};
use std::{collections::BTreeSet,sync::Arc};

mod plan;
pub mod novel;
pub use mousedraw_rat as rat;
mod transport;
mod raster;
mod service;
pub use service::{rat_job,rat_pictures,rat_mode,rat_validate,keep_candidate};
pub mod history;
pub use plan::*;
pub use raster::*;
pub use transport::{Progress,Step};
pub type Result<T>=std::result::Result<T,String>;
const SIZE_ERROR:&str="图像尺寸或处理范围超出限制";
const BUDGET:&str="本次任务的内存额度不足，请缩小处理区域或减少参考图";
const BAD_IMAGE:&str="图片数据不完整或无法解码";
const MAX_BODY:usize=64<<20;
const MAX_REPLY:usize=64<<20;
const MAX_TEXT:usize=32<<10;
const MIB:usize=1<<20;

#[cfg(test)]mod tests;
