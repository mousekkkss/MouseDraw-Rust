//! For mixed files, use the original RGB appearance as the only visible source.
//! Never make a surviving layer its own substitute for a missing clipping base.
use super::*;
use mousedraw_canvas::{Color,MAX_LAYERS};

pub(super) const MISSING:&str="特殊对象没有可用的像素缓存";
const AREA:u64=32_000_000;

#[derive(Clone,Copy)]
struct Axis{near:u32,far:u32,weight:f64}
fn axis(p:u32,source:u32,destination:u32)->Axis{
    let pos=((f64::from(p)+0.5)*f64::from(source)/f64::from(destination)-0.5)
        .clamp(0.,f64::from(source-1));
    let near=pos.floor() as u32;
    Axis{near,far:(near+1).min(source-1),weight:pos.fract()}
}
fn sample(source:&Tiles,x:Axis,y:Axis,depth:Depth)->Color{
    let mut rgb=[0.;3];
    let mut alpha=0.;
    for (j,fy) in [(y.near,1.-y.weight),(y.far,y.weight)]{
        for (i,fx) in [(x.near,1.-x.weight),(x.far,x.weight)]{
            let p=source.pixel(i,j);
            let w=fx*fy*f64::from(p[3]);
            alpha+=w;
            for k in 0..3{rgb[k]+=w*f64::from(p[k]);}
        }
    }
    if alpha==0.{return [0;4];}
    let quantize=|v:f64|if depth==Depth::Eight{((v/257.).round() as u16)*257}else{v.round() as u16};
    let [r,g,b]=rgb.map(|v|quantize(v/alpha));
    [r,g,b,quantize(alpha)]
}

pub(super) fn add(
    doc:&mut Document,raw:&[u8],missing:usize,work:&mut Budget<'_>,notes:&mut Vec<String>,
)->Result<()>{
    if doc.layers.len()+3>MAX_LAYERS{return Err(LIMIT.into());}
    let preview=decode_preview(raw,work)?;
    let [w,h]=doc.dimensions();
    let [pw,ph]=preview.dimensions();
    let source=&preview.layers[0].pixels;
    if preview.depth==Depth::Sixteen{doc.depth=Depth::Sixteen;}
    let ratio=(f64::from(w)/f64::from(pw)).min(f64::from(h)/f64::from(ph));
    let width=(f64::from(pw)*ratio).round().clamp(1.,f64::from(w)) as u32;
    let height=(f64::from(ph)*ratio).round().clamp(1.,f64::from(h)) as u32;
    let x=(w-width)/2;
    let y=(h-height)/2;
    let group_id=doc.next_id();
    let mut image=Layer::empty(group_id+1,"CLIP 原始外观");
    image.locked=true;
    image.metadata.insert("interchange.clip.reference".into(),serde_json::json!({
        "size":[pw,ph],"area":[x,y,width,height],"missing":missing
    }).to_string().into());
    if [pw,ph]==[w,h]{
        image.pixels=source.clone();
    }else{
        if u64::from(width)*u64::from(height)>AREA{return Err(LIMIT.into());}
        let table_bytes=width as usize*std::mem::size_of::<Axis>();
        work.claim(table_bytes)?;
        let columns=(0..width).map(|v|axis(v,pw,width)).collect::<Vec<_>>();
        let depth=doc.depth;
        for j in 0..height{
            if j%4==0{work.ctx.checkpoint()?;}
            let yy=axis(j,ph,height);
            bitmap::row(&mut image,width,[x as i32,(y+j)as i32],[w,h],&mut work.left,|i|{
                sample(source,columns[i],yy,depth)
            })?;
        }
        work.left+=table_bytes;
        notes.push(format!("原始外观来自 {pw} × {ph} 的合成预览。已等比居中，图层仍使用源画布坐标。"));
    }
    let mut group=Layer::empty(group_id,"CLIP 可编辑图层");
    group.group=true;
    group.passthrough=true;
    group.expanded=false;
    group.visible=false;
    for layer in &mut doc.layers{
        if layer.parent.is_none(){layer.parent=Some(group_id);}
    }
    doc.layers.push(group);
    doc.layers.push(image);
    doc.active=group_id+2;
    doc.layers.push(Layer::empty(doc.active,"图层 1"));
    doc.canonicalize()?;
    doc.validate()?;
    notes.push(format!("有 {missing} 个特殊对象没有独立像素缓存。当前显示原始外观，其他图层已保留在隐藏的可编辑组中。"));
    Ok(())
}
