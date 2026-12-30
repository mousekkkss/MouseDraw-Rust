use super::*;
use std::borrow::Cow;

/// Selection::bounds returns half-open limits; external regions use x,y,w,h.
pub fn selection_bounds(doc:&Document)->Option<Area>{
    let [l,t,r,b]=doc.selection.as_ref()?.bounds()?;
    Some([l as i32,t as i32,(r-l)as i32,(b-t)as i32])
}
fn choose<'a>(doc:&'a Document,p:&Params)->Result<Cow<'a,Document>>{
    match p.source{
        Source::All=>Ok(Cow::Borrowed(doc)),
        Source::Layer=>{
            let l=doc.active_layer();
            if l.group||canvas::effect::adjustment(l){return Err("请选择有原图的普通图层".into());}
            Ok(Cow::Borrowed(doc))
        }
        Source::Picked=>{
            let ids=p.source_ids.iter().map(String::as_str).collect::<BTreeSet<_>>();
            if ids.is_empty(){return Err("请勾选用于生成的图层".into());}
            let mut included=BTreeSet::new();
            let mut basic=false;
            let mut found=0;
            for l in &doc.layers{
                if !ids.contains(layer_key(l).as_str()){continue;}
                if !doc.effective_visible(l.id)||l.group{return Err("指定图层已隐藏或为图层组，请重新选择".into());}
                basic|=!l.clip&&!canvas::effect::adjustment(l);
                found+=1;included.insert(l.id);
                included.extend(doc.ancestors(l.id).map(|row|row.id));
            }
            if found!=ids.len(){return Err("图层已变化，请重新选择".into());}
            if !basic{return Err("至少选择一个可见的基础像素图层".into());}
            let mut filtered=doc.clone();
            // Leave hidden rows in the stack. Deleting them could redirect a clip.
            for l in &mut filtered.layers{l.visible&=included.contains(&l.id);}
            filtered.paper=None;
            Ok(Cow::Owned(filtered))
        }
    }
}
fn read(doc:&Document,source:Source,x:u32,y:u32,out:&mut[Color]){
    if source==Source::Layer{
        let mut at=x;
        let mut start=0;
        while start<out.len(){
            let src=doc.active_layer().pixels.row(at,y,doc.width);
            let n=(out.len()-start).min(src.len());
            if n==0{out[start..].fill(CLEAR);break;}
            out[start..start+n].copy_from_slice(&src[..n]);start+=n;at+=n as u32;
        }
    }else{canvas::sample_span(doc,x,y,false,out);}
}
/// Copy-on-write fast path for the active layer. A flattened base uses the
/// same high-precision compositor as painting, never the preview framebuffer.
pub fn snapshot(doc:&Document,p:&Params,budget:usize,ctx:&Context)->Result<Plane>{
    ctx.checkpoint()?;
    let d=choose(doc,p)?;
    let area=whole(doc.dimensions());
    if p.source==Source::Layer{return Ok(Plane{area,pixels:d.active_layer().pixels.clone()});}
    let width=doc.width as usize;
    reserve(budget,storage(doc.dimensions()).saturating_add(width*8))?;
    let mut row=buf(width,CLEAR)?;
    let mut out=Tiles::default();
    for y in 0..doc.height{
        step(ctx,y)?;
        read(&d,p.source,0,y,&mut row);
        out.blit([0,y],[doc.width,1],&row,doc.width);
    }
    Ok(Plane{area,pixels:out})
}
pub fn prepare(plan:&Plan,doc:&Document,budget:usize,ctx:&Context)->Result<Input>{
    if doc.dimensions()!=plan.canvas{return Err("画布尺寸已变化，请重新确认生成范围".into());}
    if !plan.uploads_source(){return Ok(Input::default());}
    if plan.frame_mask{return Err("请在精修工作台中读取框内蒙版".into());}
    let source=choose(doc,&plan.params)?;
    let selection=if plan.selection{
        let sel=doc.selection.as_ref().ok_or("选区已变化，请重新确认")?;
        let bounds=selection_bounds(doc).ok_or("选区为空")?;
        if padded(bounds,doc.dimensions(),plan.params.padding)?!=plan.target()
            &&!(plan.params.mode==Mode::Inpaint&&!plan.params.focused){
            return Err("选区范围已变化，请重新确认".into());
        }
        Some(sel)
    }else{None};
    prepare_rows(plan,selection,None,|x,y,r|read(&source,plan.params.source,x,y,r),budget,ctx)
}
pub fn prepare_plane(plan:&Plan,base:&Plane,mask:Option<&Mask>,budget:usize,ctx:&Context)->Result<Input>{
    if !plan.uploads_source(){return Ok(Input::default());}
    let matte=if plan.frame_mask{
        let m=mask.filter(|m|m.enabled).ok_or("精修框的蒙版已改变")?;
        Some(Plane::decode(&m.data,m.area,budget,ctx)?)
    }else{None};
    let room=reserve(budget,matte.as_ref().map_or(0,Plane::bytes))?;
    let [x,y,w,h]=plan.target();
    if !inside([x-base.area[0],y-base.area[1],w,h],base.size()){
        return Err("精修裁片超出冻结底图范围".into());
    }
    prepare_rows(plan,None,matte.as_ref(),|x,y,row|{
        for (k,c) in row.iter_mut().enumerate(){*c=base.sample(x as i32+k as i32,y as i32);}
    },room,ctx)
}
/// Exact area downsampling and centred bilinear upsampling in integer
/// lattice coordinates. A tiny selection contributes even if no sample
/// centre hits it. Work is one source row plus two output rows.
#[derive(Clone,Copy)]
struct Window{lo:u32,end:u32,start:i64,finish:i64,den:i64}
impl Window{
    fn new(dst:u32,from:u32,to:u32)->Self{
        if from>=to{
            let start=i64::from(dst)*i64::from(from);
            let finish=start+i64::from(from);let den=i64::from(to);
            Self{lo:(start/den)as u32,end:((finish+den-1)/den)as u32,start,finish,den}
        }else{
            let den=2*i64::from(to);
            let left=((2*i64::from(dst)+1)*i64::from(from)-i64::from(to)).clamp(0,i64::from(from-1)*den);
            let i=(left/den)as u32;
            Self{lo:i,end:(i+2).min(from),start:left,finish:left+den,den}
        }
    }
    fn weight(self,i:u32)->f64{
        let x=i64::from(i)*self.den;
        (self.finish.min(x+self.den)-self.start.max(x)).max(0)as f64/(self.finish-self.start)as f64
    }
}
fn capture_alpha(out:&mut Selection,row:&[Color],input:Option<&Selection>,mask:Option<&Plane>,x:u32,y:u32,use_src:bool,
    cap:usize)->Result<()>{
    let mut offset=0;
    while offset<row.len(){
        let u=x+offset as u32;
        let n=canvas::tiles::span(u,x+row.len()as u32);
        let mut values=[0u16;canvas::SIDE];
        let mut used=false;
        for (k,a) in values[..n].iter_mut().enumerate(){
            let px=u+k as u32;
            let selection=if let Some(s)=input{s.value(px,y)}else if let Some(m)=mask{m.sample(px as i32,y as i32)[3]}else{65535};
            *a=if use_src{mul(row[offset+k][3],selection)}else{selection};
            used|=*a!=out.base();
        }
        if used{
            if out.page([u/EDGE,y/EDGE]).is_none()&&out.bytes()+canvas::PIXELS*2+512>cap{return Err(BUDGET.into());}
            out.row_mut(u,y)[..n].copy_from_slice(&values[..n]);
        }
        offset+=n;
    }
    Ok(())
}
fn prepare_rows(plan:&Plan,selection:Option<&Selection>,frame_mask:Option<&Plane>,mut read:impl FnMut(u32,u32,&mut[Color]),
    budget:usize,ctx:&Context)->Result<Input>{
    ctx.checkpoint()?;
    let area=plan.target();
    let p=&plan.params;
    if !inside(area,plan.canvas)||p.width==0||p.height==0||p.width>MAX_SIDE||p.height>MAX_SIDE||
        p.width.saturating_mul(p.height)>MAX_PIXELS{return Err(SIZE_ERROR.into());}
    let [x,y,w,h]=area.map(|v|v as u32);
    let [ow,oh]=p.size();
    let count=pixels(p.size())?;
    let painted=p.mode==Mode::Inpaint;
    let preserve=p.preserve_alpha&&!painted;
    let needed=count*(if painted{5}else{4})+w as usize*8+ow as usize*128+MIB;
    let mut room=reserve(budget,needed)?;
    let mut samples=buf(w as usize,CLEAR)?;
    let mut straight=buf(count*4,0u8)?;
    let mut mask=if painted{buf(count,0u8)?}else{vec![]};
    let mut coverage=match (selection,preserve,frame_mask){
        (Some(s),false,None)=>Some(s.clone()),
        (None,false,None)=>None,
        _=>Some(Selection::new(plan.canvas,if selection.is_none()&&frame_mask.is_none(){65535}else{0})),
    };
    if painted&&coverage.is_none(){return Err("局部重绘需要有效蒙版".into());}
    let cols:Vec<_>=(0..ow).map(|i|Window::new(i,w,ow)).collect();
    let mut accum=buf(ow as usize,[0.;5])?;
    let mut previous=None;
    let mut cached=buf(ow as usize,[0.;5])?;
    let mut seen=false;
    for j in 0..oh{
        step(ctx,j)?;
        let r=Window::new(j,h,oh);
        accum.fill([0.;5]);
        for sy in r.lo..r.end{
            let wy=r.weight(sy);
            if wy==0.{continue;}
            if previous!=Some(sy){
                if h>oh&&sy%64==0{ctx.checkpoint()?;}
                read(x,y+sy,&mut samples);
                if (preserve||frame_mask.is_some())&&let Some(s)=&mut coverage{
                    capture_alpha(s,&samples,selection,frame_mask,x,y+sy,preserve,room)?;
                }
                for (cell,col) in cached.iter_mut().zip(&cols){
                    cell.fill(0.);
                    for sx in col.lo..col.end{
                        let weight=col.weight(sx);
                        let pixel=samples[sx as usize];
                        let alpha=f64::from(pixel[3])/65535.;
                        for k in 0..3{cell[k]+=weight*alpha*f64::from(pixel[k]);}
                        cell[3]+=weight*alpha;
                        if painted&&let Some(s)=&coverage{
                            cell[4]+=weight*f64::from(s.value(x+sx,y+sy));
                        }
                    }
                }
                previous=Some(sy);
            }
            for (a,b) in accum.iter_mut().zip(&cached){for k in 0..5{a[k]+=b[k]*wy;}}
        }
        for (i,c) in accum.iter().enumerate(){
            let at=j as usize*ow as usize+i;
            let a=c[3].clamp(0.,1.);
            for k in 0..3{
                let value=if p.white_base{c[k]+65535.*(1.-a)}else if a>0.{c[k]/a}else{0.};
                straight[at*4+k]=(value/257.).round()as u8;
            }
            straight[at*4+3]=if p.white_base{255}else{(a*255.).round()as u8};
            if painted&&c[4]>0.{
                mask[at]=(c[4]/257.).round().max(1.)as u8;seen=true;
            }
        }
    }
    if painted&&!seen{return Err("重绘区域没有有效像素，未发送".into());}
    if let Some(c)=&coverage{
        if c.base()==65535&&c.bytes()==0{coverage=None;}
        else{room=reserve(room,c.bytes())?;}
    }
    ctx.checkpoint()?;
    let image=png(&straight,p.size(),Kind::Rgba8,room,p.compact)?;
    room=reserve(room,image.len())?;
    let mask=if painted{Some(png(&mask,p.size(),Kind::L8,room,true)?)}else{None};
    Ok(Input{image:Some(image),mask,coverage})
}
