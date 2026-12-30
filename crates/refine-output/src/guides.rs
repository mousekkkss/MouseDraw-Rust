//! Transparent frame overlays and editable PSD marker layers. Typeface
//! bytes are borrowed for rendering only and never attached to an export.
use super::*;
use mousedraw_typography as text;
use std::sync::Arc;

fn tint(f:&Frame)->Result<Color>{
    let value=f.color.strip_prefix('#').ok_or(INVALID)?;
    let n=u32::from_str_radix(value,16).map_err(|_|INVALID)?;
    Ok(canvas::rgba16([(n>>16)as u8,(n>>8)as u8,n as u8,255]))
}
fn opacity(value:f64)->u16{(value.clamp(0.,1.)*65535.).round()as u16}

/// Reuse one page for the solid interior, regardless of the extent of the
/// editable marker. Corner and edge pages carry precisely clipped pixels.
pub(super) fn patch(f:&Frame,area:Area,w:&mut Work<'_>)->Result<Tiles>{
    let [x,y,width,height]=area.map(|n|n as u32);
    let mut result=Tiles::default();
    let color=tint(f)?;
    let mut solid=None;
    let right=x+width;let bottom=y+height;
    for cy in y/EDGE..bottom.div_ceil(EDGE){
        for cx in x/EDGE..right.div_ceil(EDGE){
            let a=cx*EDGE;let b=cy*EDGE;
            if a>=x&&b>=y&&a+EDGE<=right&&b+EDGE<=bottom{
                if solid.is_none(){
                    w.take(PAGE)?;
                    solid=Some(Arc::new(canvas::Tile::from_pixels(vec![color;canvas::PIXELS]).ok_or(SIZE)?));
                }
                w.take(144)?;
                result.set([cx,cy],solid.clone());
                continue;
            }
            w.take(PAGE)?;
            let left=a.max(x);
            for j in b.max(y)..bottom.min(b+EDGE){
                result.row_mut(left,j,right).fill(color);
            }
        }
    }
    Ok(result)
}

fn put(
    dst:&mut Tiles,area:Area,color:Color,alpha:u16,dash:Option<[u32;2]>,vertical:bool,w:&mut Work<'_>,
)->Result<()>{
    if alpha==0||area[2]<=0||area[3]<=0{return Ok(());}
    let [x,y,width,height]=area.map(|n|n as u32);
    let right=x+width;
    for j in y..y+height{
        if j%32==0{w.ctx.checkpoint()?;}
        let mut at=x;
        while at<right{
            if dst.tile(tiles::coord(at,j)).is_none(){w.take(PAGE)?;}
            let output=dst.row_mut(at,j,right);
            if alpha==65535&&dash.is_none(){output.fill(color);}
            else{
                for (i,p) in output.iter_mut().enumerate(){
                    if let Some([on,period])=dash{
                        let delta=if vertical{j-y}else{at-x+i as u32};
                        if delta%period>=on{continue;}
                    }
                    *p=canvas::blend(*p,color,alpha,canvas::Blend::Normal);
                }
            }
            at+=output.len()as u32;
        }
    }
    Ok(())
}
fn border(
    dst:&mut Tiles,area:Area,color:Color,n:i32,alpha:u16,dash:Option<[u32;2]>,w:&mut Work<'_>,
)->Result<()>{
    let [x,y,a,b]=area;
    let n=n.max(1).min(a).min(b);
    put(dst,[x,y,a,n],color,alpha,dash,false,w)?;
    let tail=n.min(b-n);
    put(dst,[x,y+b-tail,a,tail],color,alpha,dash,false,w)?;
    put(dst,[x,y+n,n,b-2*n],color,alpha,dash,true,w)?;
    let tail=n.min(a-n);
    put(dst,[x+a-tail,y+n,tail,b-2*n],color,alpha,dash,true,w)
}
fn label(
    dst:&mut Tiles,index:usize,f:&Frame,board:&Board,opt:Options<'_>,w:&mut Work<'_>,
)->Result<()>{
    let [x,y,width,height]=f.area;
    let em=((board.size[0].min(board.size[1])+21)/42).clamp(10,48)as i32;
    if width*2<=3*em||height<=em+8{return Ok(());}
    let mut faces=vec![];
    if let Some(bytes)=opt.font{faces.push(text::Face{key:"sans-serif",data:bytes,index:0});}
    faces.push(text::Face{key:"sans-serif",data:epaint_default_fonts::UBUNTU_LIGHT,index:0});
    let mut spec=text::Spec::default();
    spec.x=4.;spec.y=1.;
    spec.character.size=em as f32;
    spec.character.weight=true;
    spec.character.color.clone_from(&f.color);
    spec.value=format!("{}  {}",index+1,f.name.replace(['\r','\n','\t']," "));
    let view=text::Viewport::full([width as u32,(em+8)as u32],opt.depth);
    let mut rendered=text::render(&spec,&faces,view,w.left,w.ctx)?;
    if rendered.metrics.missing!=0{
        w.warn("部分区域名称缺少可用字体，标注已保留区域编号");
        drop(rendered);
        spec.value=(index+1).to_string();
        rendered=text::render(&spec,&faces,view,w.left,w.ctx)?;
    }
    let Some([left,_,extent,_])=rendered.metrics.ink else{return Ok(());};
    let span=((left+extent).ceil()as i32+5).clamp(1,width);
    let held=rendered.pixels.len()*PAGE;
    w.take(held)?;
    put(dst,[x,y,span,em+8],canvas::rgba16([23,24,29,255]),opacity(0.85),None,false,w)?;
    for j in 0..em+8{
        for i in 0..span{
            let color=rendered.pixels.pixel(i as u32,j as u32);
            if color[3]==0{continue;}
            let p=&mut dst.row_mut((x+i)as u32,(y+j)as u32,(x+span)as u32)[0];
            *p=canvas::blend(*p,color,65535,canvas::Blend::Normal);
        }
    }
    w.left+=held;
    Ok(())
}
pub(super) fn draw(board:&Board,opt:Options<'_>,w:&mut Work<'_>)->Result<Tiles>{
    let mut result=Tiles::default();
    let mut remaining=if cfg!(target_os="android"){128u64<<20}else{384u64<<20};
    for (i,f) in order(board){
        let outer=fit::crop_bounds(f,board.size)?;
        let color=tint(f)?;
        let stroke=f.stroke.round().clamp(1.,8.)as i32;
        let length=stroke as u32;
        if outer!=f.area{
            border(&mut result,outer,color,stroke.min(2),opacity(0.6),Some([3*length,5*length]),w)?;
        }
        if f.fill>0.{
            remaining=remaining.checked_sub(f.area[2]as u64*f.area[3]as u64)
                .ok_or("区域填色重叠过多，请减少标注或分组导出")?;
        }
        put(&mut result,f.area,color,opacity(f.fill),None,false,w)?;
        let dash=(!f.enabled).then_some([2*length,4*length]);
        border(&mut result,f.area,color,stroke,opacity(f.border),dash,w)?;
        label(&mut result,i,f,board,opt,w)?;
    }
    Ok(result)
}
