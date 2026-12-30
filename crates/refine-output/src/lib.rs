//! Work-pool exports of immutable refinement snapshots. No local paths,
//! shared layer IDs, service keys or network calls are needed. The caller
//! must discard its temporary destination on error and commit on success.
#![forbid(unsafe_code)]

mod guides;
mod layers;
mod raster;
#[cfg(test)]mod tests;

use mousedraw_canvas::{self as canvas,Color,Depth,Document,Layer,Tiles,EDGE,tiles};
use mousedraw_fusion::{self as fusion,Plane,Scene,View};
use mousedraw_refine::{self as refine,fit,Area,Board,Frame,Project};
use mousedraw_workset::Context;
use std::io::{Seek,SeekFrom,Write};

pub type Result<T>=std::result::Result<T,String>;
const PAGE:usize=tiles::BYTES+512;
const MEMORY:&str="精修导出超过本次工作内存额度，请减少候选或降低目标分辨率";
const SIZE:&str="精修底图、裁片或画布尺寸无效";
const INVALID:&str="找不到指定的精修区域或候选";
const LAYERS:&str="精修导出图层数过多，请仅导出所选候选、关闭标注或减少精修区域";
const OFFLINE:&str="已保留底片和手绘覆盖，并暂停与原绘画工程的自动联动";

#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Format{
    Psd{all:bool,guides:bool},
    Psb{all:bool,guides:bool},
    Mds,
    Base,
    Composite,
    Overlay,
    Crop(String),
    Candidate(String),
}
#[derive(Clone,Copy)]
pub struct Options<'a>{
    pub depth:Depth,
    pub dpi:f32,
    /// Optional already-loaded system typeface for guide labels.
    pub font:Option<&'a [u8]>,
}
impl Options<'_>{
    pub fn new(depth:Depth)->Self{Self{depth,dpi:300.,font:None}}
}

struct Work<'a>{
    left:usize,
    ctx:&'a Context,
    notes:Vec<String>,
}
impl Work<'_>{
    fn room(&self,n:usize)->Result<usize>{self.left.checked_sub(n).ok_or_else(||MEMORY.into())}
    fn take(&mut self,n:usize)->Result<()>{
        self.ctx.checkpoint()?;
        self.left=self.room(n)?;
        Ok(())
    }
    fn warn(&mut self,s:&str){
        if !self.notes.iter().any(|n|n==s){self.notes.push(s.to_owned());}
    }
}
fn frame<'a>(board:&'a Board,id:&str)->Result<&'a Frame>{
    let mut found=board.boxes.iter().filter(|f|f.id==id);
    let row=found.next().ok_or(INVALID)?;
    if found.next().is_some(){return Err(INVALID.into());}
    Ok(row)
}
fn order(board:&Board)->impl Iterator<Item=(usize,&Frame)>{
    let rows=board.boxes.iter().enumerate();
    rows.clone().rev().filter(|(_,f)|f.extra["seamFix"]!=true)
        .chain(rows.filter(|(_,f)|f.extra["seamFix"]==true))
}
fn full([w,h]:[u32;2])->Area{[0,0,w as i32,h as i32]}
fn check(size:[u32;2])->Result<()>{
    if size.into_iter().any(|n|!(1..=16384).contains(&n))||u64::from(size[0])*u64::from(size[1])>67_108_864{
        return Err(SIZE.into());
    }
    Ok(())
}
fn background(board:&Board,base:Option<Plane>,w:&mut Work<'_>)->Result<Plane>{
    if let Some(p)=base{
        if p.area!=full(board.size)||!p.pixels.within(board.size[0].div_ceil(EDGE),board.size[1].div_ceil(EDGE)){
            return Err(SIZE.into());
        }
        return Ok(p);
    }
    let p=fusion::base_plane(board,w.left,w.ctx)?;
    w.take(p.bytes())?;
    Ok(p)
}
fn setup<'a>(input:&Board,budget:usize,ctx:&'a Context)->Result<(Board,Work<'a>)>{
    check(input.size)?;
    let (board,used,notes)=input.normalized(budget,ctx)?;
    let mut w=Work{left:budget,ctx,notes};
    w.take(used.saturating_add(256<<10))?;
    Ok((board,w))
}
fn new_doc(board:&Board,opt:Options<'_>)->Result<Document>{
    let mut doc=Document::new(board.size[0],board.size[1],opt.depth)?;
    doc.paper=None;
    if !opt.dpi.is_finite()||!(1.0..=9600.0).contains(&opt.dpi){return Err("精修输出分辨率无效".into());}
    doc.dpi=opt.dpi;
    Ok(doc)
}

/// Safe to call while proposing a file name. Full verification runs on
/// the worker before any candidate bytes are copied to the output.
pub fn extension(board:&Board,format:&Format)->Result<&'static str>{
    Ok(match format{
        Format::Mds=>"mds",
        Format::Psd{..}=>"psd",
        Format::Psb{..}=>"psb",
        Format::Candidate(id)=>{
            let bytes=&frame(board,id)?.remembered().ok_or(INVALID)?.data;
            if bytes.starts_with(b"\x89PNG\r\n\x1a\n"){"png"}
            else if bytes.starts_with(b"\xff\xd8"){"jpeg"}
            else if bytes.starts_with(b"BM"){"bmp"}
            else if bytes.starts_with(b"GIF87a")||bytes.starts_with(b"GIF89a"){"gif"}
            else if bytes.starts_with(b"RIFF")&&bytes.get(8..12)==Some(b"WEBP".as_slice()){"webp"}
            else{return Err("无法识别候选图片类型".into());}
        }
        Format::Base|Format::Composite|Format::Overlay|Format::Crop(_)=>"png",
    })
}

pub fn layered(
    board:&Board,base:Option<Plane>,depth:Depth,all:bool,guides:bool,budget:usize,ctx:&Context,
)->Result<Document>{
    let (board,mut w)=setup(board,budget,ctx)?;
    layers::make(&board,base,Options::new(depth),all,guides,&mut w)
}

pub fn write<W:Write+Seek>(
    sink:W,board:&Board,base:Option<Plane>,depth:Depth,format:&Format,budget:usize,ctx:&Context,
)->Result<Vec<String>>{
    write_with(sink,board,base,Options::new(depth),format,budget,ctx)
}
pub fn write_with<W:Write+Seek>(
    mut sink:W,input:&Board,base:Option<Plane>,options:Options<'_>,format:&Format,budget:usize,ctx:&Context,
)->Result<Vec<String>>{
    ctx.checkpoint()?;
    if sink.seek(SeekFrom::End(0)).map_err(io)?!=0{return Err("精修导出需要空白临时文件".into());}
    if let Format::Candidate(id)=format{
        let item=frame(input,id)?.remembered().ok_or(INVALID)?;
        let (bytes,_)=fit::image(&item.data,budget,ctx)?;
        for block in bytes.chunks(256<<10){ctx.checkpoint()?;sink.write_all(block).map_err(io)?;}
        sink.flush().map_err(io)?;
        ctx.checkpoint()?;
        return Ok(if bytes.as_ref()==item.data.as_ref(){vec![]}else{vec!["候选图已移除不相关的文件元数据".into()]});
    }
    let (board,mut w)=setup(input,budget,ctx)?;
    match format{
        Format::Psd{all,guides}|Format::Psb{all,guides}=>{
            let d=layers::make(&board,base,options,*all,*guides,&mut w)?;
            let kind=if matches!(format,Format::Psb{..}){mousedraw_psd::Format::Psb}else{mousedraw_psd::Format::Psd};
            let notes=mousedraw_psd::write(&mut sink,&d,kind,w.left,ctx)?;
            for note in notes{w.warn(&note);}
        }
        Format::Mds=>{
            let doc=raster::editable(board,base,options,&mut w)?;
            mousedraw_mds::write_snapshot(&mut sink,&doc,0,w.left,ctx)?;
        }
        Format::Base|Format::Overlay|Format::Composite|Format::Crop(_)=>{
            raster::png(&mut sink,&board,base,options,format,&mut w)?;
        }
        Format::Candidate(_)=>return Err(INVALID.into()),
    }
    sink.flush().map_err(io)?;
    ctx.checkpoint()?;
    Ok(w.notes)
}
fn io(e:std::io::Error)->String{format!("精修导出写入失败，{e}")}
