//! Document-local refinement boxes, placed layer variants and the independent
//! candidate workspace. These operations never resolve paths or start jobs.
//! Run project IO on the work pool. Image probes do not allocate pixel planes.
#![forbid(unsafe_code)]

use mousedraw_canvas::{Document,Layer};
use mousedraw_workset::Context;
use serde_json::{Value,json};
use std::{collections::{BTreeMap,BTreeSet},sync::{Arc,Mutex}};

mod album;
mod patch;
pub use patch::{Anchor,Patch};
mod codec;
mod guards;
mod layers;
mod raster;
mod store;
#[cfg(test)]mod tests;
pub use layers::{candidates,note,note_fit,select};
pub use codec::{regions,fit};
pub use raster::{ImageInfo,image_info,image_info_with_context};
pub use store::{sanitize,sanitize_with_limit,repair_with_limit};

pub type Area=[i32;4];
pub type Bytes=Arc<[u8]>;
pub type Result<T>=std::result::Result<T,String>;
pub const MAX_BOXES:usize=128;
pub const MAX_CANDIDATES:usize=128;
pub const MAX_TOTAL:usize=1024;
pub const MAX_IMAGE:usize=64<<20;
pub const MAX_IMAGES:usize=512<<20;
const ROOT:&str="mds1.root";
const ROW:&str="mds1.row";
const PARTS:&str="mds1.parts";
const DEFAULT_BUDGET:usize=256<<20;
const BAD:&str="精修工程的区域、图片或参数无效，未修改原稿";
const SIZE:&str="精修区域超出目标画布，请检查尺寸和位置";
const BUDGET:&str="精修工程超出本次内存额度，原稿未修改";
const BIG:&str="精修工程超出容量，每组最多 128 个区域、每个区域 128 张候选，工作台共 1024 张候选和 512 MiB 图片";
const STALE:&str="精修工程或其附件已变化，请重新打开精修面板";
const MISSING:&str="精修图片的工程附件缺失或引用无效";
const PRIVATE:&str="已移除精修记录中的外部地址、凭据或自动执行设置";
const MEDIA:&str="已从精修图片中移除非绘画元数据";
const INVALID_IMAGE:&str="精修图片数据不完整或格式不支持，请选用静态 PNG、JPEG、WebP、GIF 或 BMP";

fn id(kind:&str)->String{
    use std::{sync::atomic::{AtomicU64,Ordering},time::{SystemTime,UNIX_EPOCH}};
    static NEXT:AtomicU64=AtomicU64::new(1);
    let now=SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{kind}-{now:x}-{:x}",NEXT.fetch_add(1,Ordering::Relaxed))
}

pub struct Project{
    pub boxes:Vec<Frame>,
    pub board:Option<Board>,
    pub warnings:Vec<String>,
    revision:Mutex<Option<store::Revision>>,
}
impl Default for Project{
    fn default()->Self{
        Self{boxes:vec![],board:None,warnings:vec![],revision:Mutex::new(None)}
    }
}
impl Clone for Project{
    fn clone(&self)->Self{
        let revision=self.revision.lock().unwrap_or_else(|e|e.into_inner()).clone();
        Self{boxes:self.boxes.clone(),board:self.board.clone(),warnings:self.warnings.clone(),revision:Mutex::new(revision)}
    }
}
impl std::fmt::Debug for Project{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.debug_struct("Project").field("boxes",&self.boxes.len())
            .field("board",&self.board.as_ref().map(|b|b.boxes.len())).finish_non_exhaustive()
    }
}
impl Project{
    pub fn read(doc:&Document)->Result<Self>{
        Self::read_with_limit(doc,DEFAULT_BUDGET,&Context::standalone())
    }
    pub fn read_with_limit(doc:&Document,budget:usize,ctx:&Context)->Result<Self>{
        store::read(doc,budget,ctx)
    }
    pub fn write(&self,doc:&mut Document)->Result<()>{
        self.write_with_limit(doc,DEFAULT_BUDGET,&Context::standalone())
    }
    pub fn write_with_limit(&self,doc:&mut Document,budget:usize,ctx:&Context)->Result<()>{
        store::write(self,doc,budget,ctx)
    }
}

#[derive(Clone,Debug,PartialEq)]
pub struct Board{
    pub size:[u32;2],
    pub source_size:Option<[u32;2]>,
    pub scale:f64,
    pub source:Option<Bytes>,
    pub matte:Option<Bytes>,
    pub follow_drawing:bool,
    pub autosave:bool,
    pub upscale_mode:String,
    pub settings:Value,
    pub boxes:Vec<Frame>,
    pub extra:Value,
}
impl Board{
    pub fn new(size:[u32;2])->Self{
        Self{size,source_size:None,scale:1.,source:None,matte:None,follow_drawing:false,autosave:true,
            upscale_mode:"detail".into(),settings:json!({}),boxes:vec![],extra:json!({})}
    }
    pub fn count(&self)->usize{self.boxes.iter().map(|f|f.candidates.len()).sum()}
    /// Produce a checked, sanitized workbench for an external export. The
    /// returned reservation is conservative and excludes shared input bytes.
    pub fn normalized(&self,budget:usize,ctx:&Context)->Result<(Self,usize,Vec<String>)>{
        let mut work=guards::Work::new(budget,ctx)?;
        if self.boxes.len()>MAX_BOXES||self.count()>MAX_TOTAL{return Err(BIG.into());}
        let mut scratch=Document::new(1,1,mousedraw_canvas::Depth::Eight)?;
        let mut slots=album::Writer::new(&scratch,None,&album::Index::default(),&mut work)?;
        let data=codec::write_board(self,&mut slots,&mut work)?;
        slots.finish(&mut scratch,&mut work)?;
        let mut reader=album::Reader::new(&scratch);
        let safe=codec::board(data,&mut reader,&mut work)?.ok_or(BAD)?;
        ctx.checkpoint()?;
        Ok((safe,budget-work.left,work.warnings))
    }
}

#[derive(Clone,Debug,PartialEq)]
pub struct Frame{
    pub id:String,pub name:String,pub area:Area,
    pub color:String,pub fill:f64,pub border:f64,pub stroke:f64,
    pub prompt:String,pub negative:String,pub seed:String,pub seed_mode:String,
    pub locked:bool,pub ratio_lock:bool,pub enabled:bool,pub own:bool,
    pub overlap:i32,pub feather:i32,pub strength:f64,pub noise:f64,
    pub extra:Value,
    // The following fields belong to the independent workspace only.
    pub candidates:Vec<Candidate>,pub selected:String,pub result:bool,
    pub mask:Option<Mask>,pub display_mask:Option<Mask>,
    pub lock_area:Option<Mask>,pub lock_image:Option<Mask>,pub link:Option<Link>,
}
impl Frame{
    pub fn new(area:Area)->Self{
        Self{id:id("box"),name:"区域".into(),area,color:"#b7172d".into(),
            fill:0.05,border:0.85,stroke:2.,prompt:String::new(),negative:String::new(),
            seed:String::new(),seed_mode:"global".into(),locked:false,ratio_lock:false,enabled:true,own:false,
            overlap:32,feather:22,strength:0.5,noise:0.,extra:json!({}),
            candidates:vec![],selected:String::new(),result:false,
            mask:None,display_mask:None,lock_area:None,lock_image:None,link:None}
    }
    pub fn select(&mut self,id:Option<&str>)->Result<()>{
        if let Some(id)=id{
            if !self.candidates.iter().any(|c|c.id==id){return Err("候选不属于当前精修区域".into());}
            self.selected=id.to_owned();
            self.result=true;
        }else{
            if self.extra["originalRemoved"]==true{return Err("原图已移除，请选择一个候选".into());}
            self.result=false;
        }
        Ok(())
    }
    pub fn remembered(&self)->Option<&Candidate>{
        self.candidates.iter().find(|c|c.id==self.selected)
            .or_else(||self.selected.is_empty().then(||self.candidates.last()).flatten())
    }
    pub fn current(&self)->Option<&Candidate>{if self.result{self.remembered()}else{None}}
    pub fn push(&mut self,candidate:Candidate)->Result<()>{
        if self.candidates.len()>=MAX_CANDIDATES{return Err(BIG.into());}
        if !guards::valid_id(&candidate.id)||self.candidates.iter().any(|c|c.id==candidate.id){
            return Err("精修候选编号重复或无效".into());
        }
        self.selected.clone_from(&candidate.id);
        self.candidates.push(candidate);
        self.result=true;
        Ok(())
    }
}

#[derive(Clone,Debug,PartialEq)]
pub struct Candidate{
    pub id:String,pub source:String,pub created_at:String,
    pub area:Area,pub data:Bytes,pub params:Value,pub extra:Value,
}
impl Candidate{
    pub fn new(data:Bytes,area:Area)->Self{
        Self{id:id("candidate"),source:"candidate".into(),created_at:String::new(),
            area,data,params:json!({}),extra:json!({})}
    }
}

#[derive(Clone,Debug,PartialEq)]
pub struct Mask{
    pub data:Bytes,pub area:Area,pub enabled:bool,pub extra:Value,
}
impl Mask{
    pub fn new(data:Bytes,area:Area)->Self{Self{data,area,enabled:true,extra:json!({})}}
}

#[derive(Clone,Debug,PartialEq)]
pub struct Link{
    pub layer_id:String,pub size:[u32;2],pub area:Area,pub data:Bytes,
    pub paint:Option<Mask>,pub refresh_on_unlock:bool,pub extra:Value,
}
impl Link{
    pub fn new(layer_id:String,size:[u32;2],area:Area,data:Bytes)->Self{
        Self{layer_id,size,area,data,paint:None,refresh_on_unlock:false,extra:json!({})}
    }
}
