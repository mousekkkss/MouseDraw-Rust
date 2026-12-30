//! Signature-based import, safe for extensionless files from the system picker.
//! Call on a bounded workset job. No path embedded in a file is ever followed.
#![forbid(unsafe_code)]
mod bitmap;
mod ora;
mod svg;
#[cfg(test)]
mod tests;
pub use mousedraw_psd::{CHANNELS_KEY,ICC_KEY,Imported};
pub use mousedraw_psd as photoshop;
pub use ora::write_ora;
pub use svg::write_svg;
use mousedraw_canvas::{Depth,Document,Layer,Tiles,EDGE,tiles};
use mousedraw_workset::Context;
use std::{
    fs::File,
    io::{BufReader,Cursor,Read,Seek,SeekFrom,Write},
    path::Path,
};
use mousedraw_psd::{self as psd,Mode};

pub const ORIGINAL_KEY:&str="interchange.original";
const LIMIT:&str="图像展开后超出工作内存，请缩小源图像或提高内存预算";
const BAD:&str="图片格式暂不支持或文件不完整";
type Result<T>=std::result::Result<T,String>;
fn err(e:impl std::fmt::Display)->String{format!("图片读写失败，{e}")}
fn safe_size(size:[u32;2])->Result<()>{
    if size.into_iter().any(|n|n==0||n>mousedraw_canvas::MAX_SIDE){return Err("图像尺寸超出画布范围".into());}
    Ok(())
}
fn read_all<R:Read>(input:&mut R,max:usize,ctx:&Context)->Result<Vec<u8>>{
    let mut out=vec![];
    let mut temp=[0u8;16384];
    loop{
        ctx.checkpoint()?;
        let n=input.read(&mut temp).map_err(err)?;
        if n==0{return Ok(out);}
        if out.len().saturating_add(n)>max{return Err(LIMIT.into());}
        out.extend_from_slice(&temp[..n]);
    }
}
fn signature<R:Read+Seek>(input:&mut R)->Result<[u8;8]>{
    input.rewind().map_err(err)?;
    let mut data=[0;8];
    input.read_exact(&mut data).map_err(err)?;
    input.rewind().map_err(err)?;
    Ok(data)
}
/// Treat refinement data as passive image data on every entry path, including
/// embedded documents and tab recovery. Keep credentials out of undo snapshots.
pub fn guard_native(doc:&mut Document,budget:usize,ctx:&Context)->Result<Vec<String>>{
    let used=doc.stored_tiles().saturating_mul(tiles::BYTES+512);
    let rest=doc.assets.values().fold(budget.saturating_sub(used),|n,b|n.saturating_sub(b.len()));
    mousedraw_refine::sanitize_with_limit(doc,rest,ctx)
}
fn guarded(mut doc:Document,budget:usize,ctx:&Context)->Result<Imported>{
    let warnings=guard_native(&mut doc,budget,ctx)?;
    Ok(Imported{doc,warnings})
}
pub fn open(path:&Path,budget:usize,ctx:&Context)->Result<Imported>{file(path,Mode::Layers,budget,ctx)}
pub fn open_merged(path:&Path,budget:usize,ctx:&Context)->Result<Imported>{file(path,Mode::Merged,budget,ctx)}
fn file(path:&Path,mode:Mode,budget:usize,ctx:&Context)->Result<Imported>{
    ctx.checkpoint()?;
    let mut f=File::open(path).map_err(err)?;
    let before=f.metadata().map_err(err)?;
    if !before.is_file(){return Err("请选择普通图片或工程文件".into());}
    let tag=signature(&mut f)?;
    let out=if &tag==mousedraw_mds::MAGIC{
        let (doc,_)=mousedraw_mds::load_with_limit(path,budget,ctx)?;
        guarded(doc,budget,ctx)?
    }else if &tag==mousedraw_legacy::MAGIC||&tag==mousedraw_legacy::MDRAW{
        let result=mousedraw_legacy::read(path,false,budget,ctx)?;
        Imported{doc:result.doc,warnings:result.warnings}
    }else{
        decode(&mut f,tag,mode,budget,ctx)?
    };
    let after=f.metadata().map_err(err)?;
    if before.len()!=after.len()||before.modified().ok()!=after.modified().ok(){
        return Err("读取过程中原始文件发生变化，请重试".into());
    }
    Ok(out)
}
pub fn from_bytes(data:&[u8],budget:usize,ctx:&Context)->Result<Imported>{
    let mut input=Cursor::new(data);
    let tag=signature(&mut input)?;
    if &tag==mousedraw_mds::MAGIC{
        return guarded(mousedraw_mds::decode_with_limit(data,budget,ctx)?,budget,ctx);
    }
    decode(&mut input,tag,Mode::Layers,budget,ctx)
}
fn decode<R:Read+Seek>(input:&mut R,tag:[u8;8],mode:Mode,budget:usize,ctx:&Context)->Result<Imported>{
    ctx.checkpoint()?;
    if budget<2<<20{return Err(LIMIT.into());}
    if tag.starts_with(psd::SIGNATURE){return psd::read_editable(input,mode,budget,ctx);}
    if tag.starts_with(b"PK\x03\x04"){return ora::open(input,budget,mode,ctx);}
    if tag.starts_with(b"CSFC"){return Err("请先将 CLIP 导出为分层 PSD 或透明 PNG，原文件未更改".into());}
    let size=input.seek(SeekFrom::End(0)).map_err(err)?;
    input.rewind().map_err(err)?;
    if tag.starts_with(b"\xef\xbb\xbf")||tag.iter().find(|c|!c.is_ascii_whitespace())==Some(&b'<'){
        let max=(budget/8).min(8<<20);
        if size>max as u64{return Err(LIMIT.into());}
        return svg::open(read_all(input,max,ctx)?,budget,ctx);
    }
    let mut doc=Document::new(1,1,Depth::Eight)?;
    doc.paper=None;
    doc.dpi=72.;
    let mut layer=Layer::empty(1,"原图");
    let mut warnings=vec![];
    let mut free=budget;
    let stats=bitmap::decode(BufReader::new(&mut *input),&mut layer,[0,0],None,&mut free,ctx)?;
    doc.width=stats.size[0];doc.height=stats.size[1];
    doc.depth=stats.depth;
    if let Some(dpi)=stats.dpi{doc.dpi=dpi;}
    if let Some(icc)=stats.icc{doc.assets.insert(ICC_KEY.into(),icc.into());}
    if stats.animated{warnings.push("已取静态画面，未导入动画时间轴".into());}
    if stats.native&&size<=128<<20&&size*2<free as u64{
        input.rewind().map_err(err)?;
        let data=read_all(input,size as usize,ctx)?;
        doc.assets.insert(ORIGINAL_KEY.into(),data.into());
        layer.metadata.insert("interchange.source".into(),serde_json::json!(ORIGINAL_KEY).to_string().into());
    }else if stats.native{warnings.push("大图原件未内嵌，请保留源文件".into());}
    doc.layers=vec![layer,Layer::empty(2,"图层 1")];
    doc.active=2;
    doc.validate()?;
    Ok(Imported{doc,warnings})
}

/// A direct read preserves RGB at A=0. Never bypass an ancestor, either
/// mask, live appearance or adjustment just because it has no paint of its own.
pub fn direct(doc:&Document,paper:bool)->Option<&Tiles>{
    use mousedraw_canvas::{Blend,effect,vector_mask};
    if paper&&doc.paper.is_some()||mousedraw_canvas::style::present(doc){return None;}
    let mut visible=doc.layers.iter().filter(|l|l.visible&&(!l.pixels.is_empty()||l.clip||l.group||effect::adjustment(l)));
    let l=visible.next()?;
    (visible.next().is_none()&&l.parent.is_none()&&!l.group&&!l.clip&&l.mask.is_none()
        &&vector_mask::for_layer(doc,l).is_none()&&!effect::adjustment(l)
        &&l.blend==Blend::Normal&&l.opacity==65535&&l.fill_opacity==65535).then_some(&l.pixels)
}
/// Composite pixels, including the optional document paper.
pub fn flatten(doc:&Document,paper:bool,budget:usize,ctx:&Context)->Result<Tiles>{
    doc.validate()?;
    ctx.checkpoint()?;
    if let Some(p)=direct(doc,paper){return Ok(p.clone());}
    let mut result=Tiles::default();
    let mut free=budget;
    let dense=paper&&doc.paper.is_some_and(|c|c[3]!=0);
    let cols=doc.width.div_ceil(EDGE);
    let rows=doc.height.div_ceil(EDGE);
    let mut project=|key|->Result<()>{
        ctx.checkpoint()?;
        let pixels=mousedraw_canvas::flatten_tile(doc,key,paper);
        if pixels.iter().all(|&p|p==[0;4]){return Ok(());}
        free=free.checked_sub(tiles::BYTES+512).ok_or(LIMIT)?;
        let tile=mousedraw_canvas::Tile::from_pixels(pixels).ok_or(LIMIT)?;
        result.set(key,Some(std::sync::Arc::new(tile)));
        Ok(())
    };
    if dense{
        for y in 0..rows{for x in 0..cols{project([x,y])?;}}
    }else if (cols as usize)*(rows as usize)*64<=budget/8{
        for key in doc.content_coords(){project(key)?;}
    }else{
        // Cap the temporary coordinate set on large, sparse canvases. The
        // canvas expands each query by the effect reach of source and groups.
        let band=(budget/8/64/cols as usize).clamp(1,rows as usize);
        for top in (0..rows).step_by(band){
            ctx.checkpoint()?;
            for key in doc.content_in([0,top],[cols-1,top+band as u32-1]){project(key)?;}
        }
    }
    Ok(result)
}
