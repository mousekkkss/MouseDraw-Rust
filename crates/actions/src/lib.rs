//! A closed set of document operations for action playback. Only the explicit
//! batch and library I/O entry points accept paths, never the interpreter.
#![forbid(unsafe_code)]
mod atn;
mod batch;
mod engine;
mod images;
mod model;
#[cfg(test)]
mod tests;

pub use batch::{Batch, BatchOptions, BatchReport, Item, Progress, Target};
pub use engine::{Playback, Pause, Colors, run, store_mask};
pub use model::*;
pub use images::{LocalImages, references};
pub type Result<T> = std::result::Result<T,String>;

use mousedraw_workset::Context;
use std::{fs::File,io::{Read,Write},path::Path};

pub fn load(path:&Path, external:bool,ctx:&Context)->Result<Book>{
    ctx.checkpoint()?;
    let meta=path.symlink_metadata().map_err(|_|"无法读取动作文件")?;
    if !meta.is_file()||meta.len()>MAX_FILE as u64{return Err("请选择不超过 16 MiB 的普通动作文件".into());}
    let mut bytes=Vec::new();
    File::open(path).map_err(|_|"无法打开动作文件")?.take(MAX_FILE as u64+1).read_to_end(&mut bytes).map_err(|_|"动作文件读取中断")?;
    ctx.checkpoint()?;
    Book::read(&bytes,external)
}

/// A failed write or a race with another creator must not destroy a user file.
pub fn export(path:&Path,book:&Book,as_atn:bool,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    let bytes=if as_atn{atn::write(book.current())?}else{book.encode()?};
    let mut temp=tempfile::NamedTempFile::new_in(path.parent().ok_or("请选择保存位置")?).map_err(|_|"无法建立临时文件")?;
    temp.write_all(&bytes).and_then(|_|temp.as_file().sync_all()).map_err(|_|"写入动作文件失败")?;
    ctx.checkpoint()?;
    temp.persist_noclobber(path).map_err(|_|"动作文件已存在或无法写入，请换一个文件名")?;
    Ok(())
}
