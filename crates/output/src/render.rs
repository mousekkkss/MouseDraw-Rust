use super::*;
use mousedraw_canvas::{EDGE,tiles,sample_span};
use moxcms::{ColorProfile,Layout};
use std::collections::VecDeque;

mod sweep;
#[cfg(test)]
mod scale_checks;
const CACHE_ROWS:usize=8;

#[derive(Clone,Copy)]
struct Crop{x:i32,y:i32,w:u32,h:u32}
impl Crop{
    fn full(d:&Document)->Self{Self{x:0,y:0,w:d.width,h:d.height}}
    fn size(self)->Coord{[self.w,self.h]}
}
pub fn isolate(doc:&Document,id:LayerId)->Result<Document>{
    let current=doc.layer(id).ok_or(MISSING)?;
    let mut d=doc.try_history_copy().ok_or(LIMIT)?;
    d.layers.retain(|l|l.id==id||current.group&&doc.inside(l.id,id));
    d.active=id;d.edit_mask=false;d.selection=None;d.paper=None;
    let l=d.active_mut();
    if !l.group&&mousedraw_canvas::effect::adjustment(l){
        return Err("调整图层没有独立像素，请先合并到图像副本".into());
    }
    l.parent=None;l.visible=true;l.clip=false;l.blend=Blend::Normal;
    d.validate()?;
    Ok(d)
}
fn subject(doc:&Document,s:&Settings)->Result<Document>{
    let mut d=match s.source{Source::Composite=>doc.try_history_copy().ok_or(LIMIT)?,Source::Layer(id)=>isolate(doc,id)?};
    if !s.paper{d.paper=None;}
    Ok(d)
}
fn region(doc:&Document,s:&Settings,ctx:&Context)->Result<Crop>{
    let full=if let Some([x,y,w,h])=s.area{
        valid([w as u32,h as u32])?;
        Crop{x,y,w:w as u32,h:h as u32}
    }else{Crop::full(doc)};
    if !s.trim{return Ok(full);}
    let x0=full.x.max(0) as u32;
    let y0=full.y.max(0) as u32;
    let x1=(full.x.saturating_add(full.w as i32).max(0) as u32).min(doc.width);
    let y1=(full.y.saturating_add(full.h as i32).max(0) as u32).min(doc.height);
    if x1<=x0||y1<=y0{return Ok(full);}
    if doc.paper.is_some_and(|c|c[3]!=0){return Ok(Crop{x:x0 as i32,y:y0 as i32,w:x1-x0,h:y1-y0});}
    let mut min=[doc.width,doc.height];
    let mut max=[0,0];
    let mut row=[[0u16;4];tiles::SIDE];
    let styled=mousedraw_canvas::style::present(doc);
    // Empty source tiles may still contain an outline, glow or shadow,
    // including pixels originating outside an exported slice.
    for first in (y0/EDGE..y1.div_ceil(EDGE)).step_by(32){
        ctx.checkpoint()?;
        let last=(first+31).min((y1-1)/EDGE);
        for [cx,cy] in doc.content_in([x0/EDGE,first],[(x1-1)/EDGE,last]){
            ctx.checkpoint()?;
            let x=(cx*EDGE).max(x0);
            let n=tiles::span(x,x1);
            let page=styled.then(||mousedraw_canvas::flatten_tile(doc,[cx,cy],false));
            for y in (cy*EDGE).max(y0)..((cy+1)*EDGE).min(y1){
                let line=if let Some(pixels)=&page{
                    let start=tiles::offset(x,y);
                    &pixels[start..start+n]
                }else{
                    sample_span(doc,x,y,false,&mut row[..n]);
                    &row[..n]
                };
                let Some(left)=line.iter().position(|c|c[3]>0)else{continue;};
                let right=line.iter().rposition(|c|c[3]>0).unwrap_or(left);
                min[0]=min[0].min(x+left as u32);
                min[1]=min[1].min(y);
                max[0]=max[0].max(x+right as u32+1);
                max[1]=max[1].max(y+1);
            }
        }
    }
    if max[0]==0{Ok(full)}else{Ok(Crop{x:min[0] as i32,y:min[1] as i32,w:max[0]-min[0],h:max[1]-min[1]})}
}
pub fn trim(doc:&Document,ctx:&Context)->Result<[u32;4]>{
    let r=region(doc,&Settings{trim:true,..Default::default()},ctx)?;
    Ok([r.x as u32,r.y as u32,r.w,r.h])
}
fn valid([w,h]:Coord)->Result<Coord>{
    if w==0||h==0||w.max(h)>mousedraw_canvas::MAX_SIDE{return Err("请检查导出图像和画布尺寸".into());}
    Ok([w,h])
}
pub fn dimensions(doc:&Document,s:&Settings,ctx:&Context)->Result<Coord>{
    ctx.checkpoint()?;
    if let Some(size)=s.canvas.or(s.image){return valid(size);}
    if s.trim||s.area.is_some(){return Ok(region(&subject(doc,s)?,s,ctx)?.size());}
    Ok(doc.dimensions())
}
fn kernel(method:Sampler,x:f64)->f64{
    let u=x.abs();
    match method{
        Sampler::Linear=>(1.-u).max(0.),
        Sampler::Detail=>{
            if u<1e-9{1.}else if u>=3.{0.}else{
                let a=std::f64::consts::PI*u;
                (a.sin()/a)*((a/3.).sin()/(a/3.))
            }
        }
        _=>{
            let a=match method{Sampler::Sharp=>-0.85,Sampler::Smooth=>-0.25,_=>-0.5};
            if u<1.{((a+2.)*u-(a+3.))*u*u+1.}
            else if u<2.{((a*u-5.*a)*u+8.*a)*u-4.*a}else{0.}
        }
    }
}
struct Span{start:usize,offset:usize,count:usize}
struct Axis{spans:Vec<Span>,values:Vec<f64>}
impl Axis{
    #[cfg(test)]
    fn new(src:u32,dst:u32,canvas:u32,method:Sampler)->Self{
        Self::try_new(src,dst,canvas,method).unwrap()
    }
    fn try_new(src:u32,dst:u32,canvas:u32,method:Sampler)->Result<Self>{
        let mut spans=buffer(canvas as usize)?;
        let mut values=Vec::new();
        let offset=(i64::from(canvas)-i64::from(dst)).div_euclid(2);
        let scale=src as f64/dst as f64;
        let stretch=scale.max(1.);
        let method=if method==Sampler::Auto{if dst<src{Sampler::Sharp}else{Sampler::Smooth}}else{method};
        let radius=stretch*match method{Sampler::Detail=>3.,Sampler::Linear=>1.,_=>2.};
        for point in 0..canvas{
            let p=i64::from(point)-offset;
            let idx=values.len();
            if p<0||p>=i64::from(dst){spans.push(Span{start:0,offset:idx,count:0});continue;}
            let center=(p as f64+0.5)*scale-0.5;
            if src==dst||method==Sampler::Nearest{
                values.try_reserve(1).map_err(|_|LIMIT)?;
                values.push(1.);
                spans.push(Span{start:(center.round() as usize).min(src as usize-1),offset:idx,count:1});continue;
            }
            let a=(center-radius).ceil().max(0.) as usize;
            let b=(center+radius).floor().min(src as f64-1.) as usize;
            values.try_reserve(b+1-a).map_err(|_|LIMIT)?;
            let mut total=0.;
            for j in a..=b{
                let value=kernel(method,(j as f64-center)/stretch);
                total+=value;values.push(value);
            }
            for value in &mut values[idx..]{*value/=total;}
            spans.push(Span{start:a,offset:idx,count:values.len()-idx});
        }
        Ok(Self{spans,values})
    }
    fn span(&self,i:usize)->(usize,&[f64]){
        let p=&self.spans[i];(p.start,&self.values[p.offset..p.offset+p.count])
    }
}

pub(super) fn profile(doc:&Document,s:&Settings)->Result<Vec<u8>>{
    if !s.embed{return Ok(vec![]);}
    use mousedraw_filters::icc::{Kind,Profile};
    let data=if !s.convert_srgb&&let Some(raw)=doc.assets.get(interchange::ICC_KEY){
        if raw.len()>8<<20{return Err("RGB 配置超过 8 MiB".into());}
        raw.clone()
    }else{Profile::builtin(Kind::Srgb).bytes()?};
    let mut owned=Vec::new();
    owned.try_reserve_exact(data.len()).map_err(|_|LIMIT)?;
    owned.extend_from_slice(&data);
    Ok(owned)
}
type Linear=[f64;4];
fn horizontal(row:&[Color],axis:&Axis,out:&mut [Linear]){
    for (x,q) in out.iter_mut().enumerate(){
        let (p,weights)=axis.span(x);
        *q=[0.;4];
        for (i,&w) in weights.iter().enumerate(){
            let v=row[p+i];let a=v[3] as f64*w;
            for c in 0..3{q[c]+=v[c] as f64*a;}
            q[3]+=a;
        }
    }
}
fn quantize(v:Linear)->Color{
    let alpha=v[3].round().clamp(0.,65535.) as u16;
    if alpha==0{return [0;4];}
    [0,1,2,3].map(|i|if i==3{alpha}else{(v[i]/v[3]).round().clamp(0.,65535.) as u16})
}
fn original(doc:&Document)->Option<&Tiles>{
    interchange::direct(doc,true)
}
fn source(doc:&Document,direct:Option<&Tiles>,x:i32,y:i32,out:&mut [Color]){
    #[cfg(test)]
    scale_checks::read_row();
    let dx=x.saturating_neg().max(0) as usize;
    if y<0||y>=doc.height as i32||dx>=out.len()||x>=doc.width as i32{out.fill([0;4]);return;}
    let x=x.max(0) as u32;
    let y=y as u32;
    let end=(dx+(doc.width-x) as usize).min(out.len());
    out[..dx].fill([0;4]);out[end..].fill([0;4]);
    let out=&mut out[dx..end];
    if let Some(tiles)=direct{
        tiles.copy_row_into(x,y,out);
    }else{sample_span(doc,x,y,true,out);}
}
// A worker reservation does not guarantee a contiguous scanline or strip.
pub(super) fn buffer<T>(len:usize)->Result<Vec<T>>{
    let mut data=Vec::new();
    data.try_reserve_exact(len).map_err(|_|LIMIT)?;
    Ok(data)
}
fn line<T:Copy>(len:usize,zero:T)->Result<Vec<T>>{
    let mut data=buffer(len)?;
    data.resize(len,zero);
    Ok(data)
}
struct Resize{
    ax:Axis,ay:Axis,
    input:Vec<Color>,acc:Vec<Linear>,
    slots:Option<usize>,
}
pub(super) struct Prepared<'a>{
    d:Document,r:Crop,size:Coord,ctx:&'a Context,
    transform:Option<std::sync::Arc<moxcms::Transform16BitExecutor>>,
    opaque:bool,converted:Vec<Color>,result:Vec<Color>,resize:Option<Resize>,
}

/// Admit exactly the region and working rows that will be rendered.
/// Streaming encoders call this before they write the container header.
pub(super) fn prepare<'a>(doc:&Document,s:&Settings,budget:usize,ctx:&'a Context)->Result<Prepared<'a>>{
    doc.validate()?;
    ctx.checkpoint()?;
    let d=subject(doc,s)?;
    let r=region(&d,s,ctx)?;
    let image=valid(s.image.unwrap_or_else(||r.size()))?;
    let [w,h]=valid(s.canvas.unwrap_or(image))?;
    let direct=image==r.size()&&[w,h]==image;
    let table=if direct{0}else{(r.w as usize+r.h as usize+w as usize+h as usize)*144+w as usize*352};
    let required=table+(w as usize+r.w as usize)*8+(256<<10);
    if required>budget{return Err(LIMIT.into());}
    let transform=if s.convert_srgb&&let Some(icc)=d.assets.get(interchange::ICC_KEY){
        if icc.len()>8<<20||budget-required<(8<<20)+w as usize*8{return Err(LIMIT.into());}
        let source=ColorProfile::new_from_slice(icc).map_err(err)?;
        Some(source.create_transform_16bit(Layout::Rgba,&ColorProfile::new_srgb(),Layout::Rgba,Default::default()).map_err(err)?)
    }else{None};
    let converted=line(if transform.is_some(){w as usize}else{0},[0;4])?;
    let result=line(w as usize,[0;4])?;
    let resize=if direct{None}else{
        let ax=Axis::try_new(r.w,image[0],w,s.sampler)?;
        let ay=Axis::try_new(r.h,image[1],h,s.sampler)?;
        let slots=if image[1]<r.h && s.sampler!=Sampler::Nearest{sweep::slots(&ay)}else{None};
        Some(Resize{ax,ay,slots,input:line(r.w as usize,[0;4])?,acc:line(w as usize,[0.;4])?})
    };
    let opaque=s.format==Format::Jpeg||!s.alpha;
    ctx.checkpoint()?;
    Ok(Prepared{d,r,size:[w,h],ctx,transform,opaque,converted,result,resize})
}

pub(super) fn rows(
    doc:&Document,s:&Settings,budget:usize,ctx:&Context,
    emit:impl FnMut(u32,&[Color])->Result<()>
)->Result<()>{
    prepared_rows(prepare(doc,s,budget,ctx)?,emit)
}

/// Interpolate premultiplied values in double precision. Preserve raw
/// straight-alpha words verbatim when there is no spatial filtering.
pub(super) fn prepared_rows(
    prepared:Prepared<'_>,mut emit:impl FnMut(u32,&[Color])->Result<()>
)->Result<()>{
    let Prepared{d,r,size:[w,h],ctx,transform,opaque,mut converted,mut result,resize}=prepared;
    let mut finish=|y,values:&mut [Color]|->Result<()>{
        let values=if let Some(t)=&transform{
            t.transform(values.as_flattened(),converted.as_flattened_mut()).map_err(err)?;
            for (dst,src) in converted.iter_mut().zip(values){dst[3]=src[3];}
            &mut converted[..]
        }else{values};
        if opaque{for p in &mut *values{
            let a=p[3];
            for v in &mut p[..3]{*v=!mousedraw_canvas::mul(!*v,a);}
            p[3]=65535;
        }}
        emit(y,values)
    };
    let raw=original(&d);
    let Some(Resize{ax,ay,mut input,mut acc,slots})=resize else{
        for y in 0..h{
            if y%8==0{ctx.checkpoint()?;}
            source(&d,raw,r.x,r.y.saturating_add(y as i32),&mut result);
            finish(y,&mut result)?;
        }
        return Ok(());
    };
    if let Some(slots)=slots{
        return sweep::rows(&ay,slots,&mut acc,&mut result,ctx,|index,scan|{
            source(&d,raw,r.x,r.y.saturating_add(index as i32),&mut input);
            horizontal(&input,&ax,scan);
        },finish);
    }
    let mut cache=VecDeque::<(usize,Vec<Linear>)>::new();
    cache.try_reserve_exact(CACHE_ROWS).map_err(|_|LIMIT)?;
    for y in 0..h{
        ctx.checkpoint()?;
        let (first,weights)=ay.span(y as usize);
        acc.fill([0.;4]);
        for (i,&weight) in weights.iter().enumerate(){
            if i%16==15{ctx.checkpoint()?;}
            if weight==0.{continue;}
            let index=first+i;
            let data=if let Some(index)=cache.iter().position(|v|v.0==index){
                &cache[index].1
            }else{
                let mut scan=if cache.len()<CACHE_ROWS{line(w as usize,[0.;4])?}else{cache.pop_front().ok_or(LIMIT)?.1};
                source(&d,raw,r.x,r.y.saturating_add(index as i32),&mut input);
                horizontal(&input,&ax,&mut scan);
                cache.push_back((index,scan));
                &cache.back().ok_or(LIMIT)?.1
            };
            for (a,v) in acc.iter_mut().zip(data){for i in 0..4{a[i]+=v[i]*weight;}}
        }
        for (dst,&v) in result.iter_mut().zip(&acc){*dst=quantize(v);}
        finish(y,&mut result)?;
    }
    Ok(())
}

pub struct Preview{pub width:u32,pub height:u32,pub rgba:Vec<u8>}
pub fn preview(doc:&Document,s:&Settings,edge:u32,budget:usize,ctx:&Context)->Result<Preview>{
    let ([width,height],pixels)=preview_into(doc,s,edge,budget,ctx,LIMIT,|p|p)?;
    Ok(Preview{width,height,rgba:pixels.into_flattened()})
}
impl Preview{
    /// Convert straight RGBA8 directly into the caller's display pixels.
    /// Both proof panes can stay live without a third full-sized image.
    pub fn mapped<T:Copy>(
        doc:&Document,s:&Settings,edge:u32,budget:usize,ctx:&Context,map:impl Fn([u8;4])->T,
    )->Result<(Coord,Vec<T>)>{
        preview_into(doc,s,edge,budget,ctx,"校样预览内存不足，请直接导出",map)
    }
}
fn preview_into<T:Copy>(
    doc:&Document,s:&Settings,edge:u32,budget:usize,ctx:&Context,
    refused:&str,map:impl Fn([u8;4])->T,
)->Result<(Coord,Vec<T>)>{
    let dims=dimensions(doc,s,ctx)?;
    let side=dims[0].max(dims[1]);
    let ratio=edge.max(1).min(side) as f64/side as f64;
    let scaled=|n:u32|((n as f64*ratio).round() as u32).max(1);
    let [width,height]=dims.map(scaled);
    let natural=region(&subject(doc,s)?,s,ctx)?.size();
    let mut settings=s.clone();
    settings.canvas=Some([width,height]);
    settings.image=Some(s.image.unwrap_or(natural).map(scaled));
    let count=(width as usize).checked_mul(height as usize).ok_or(LIMIT)?;
    let bytes=count.checked_mul(std::mem::size_of::<T>().max(4)).ok_or(LIMIT)?;
    let cap=budget.checked_sub(bytes).ok_or(LIMIT)?;
    let mut pixels=Vec::new();
    pixels.try_reserve_exact(count).map_err(|_|refused)?;
    rows(doc,&settings,cap,ctx,|_,row|{
        pixels.extend(row.iter().map(|&v|map(rgba8(v))));
        Ok(())
    })?;
    Ok(([width,height],pixels))
}
/// Fit a composited source into a target canvas. Pixels outside the requested
/// image remain transparent, the current project itself is never modified.
pub fn place(doc:&Document,image:Coord,canvas:Coord,depth:Depth,budget:usize,ctx:&Context)->Result<Tiles>{
    let s=Settings{image:Some(image),canvas:Some(canvas),..Default::default()};
    let mut out=Tiles::default();
    let mut page_budget=budget/4*3;
    rows(doc,&s,budget-page_budget,ctx,|y,row|{
        let mut x=0;
        while x<canvas[0]{
            let n=tiles::span(x,canvas[0]);
            let values=&row[x as usize..x as usize+n];
            if values.iter().any(|&p|p!=[0;4]){
                if out.tile(tiles::coord(x,y)).is_none(){page_budget=page_budget.checked_sub(tiles::BYTES+512).ok_or(LIMIT)?;}
                let target=out.row_mut(x,y,canvas[0]);
                if depth==Depth::Sixteen{target.copy_from_slice(values);}
                else{for (d,&v) in target.iter_mut().zip(values){*d=mousedraw_canvas::rgba16(rgba8(v));}}
            }
            x+=n as u32;
        }
        Ok(())
    })?;
    Ok(out)
}
