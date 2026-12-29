use super::*;
use mousedraw_workset::Context as Work;
const LIMITED:&str="取样标记超出本次预算，请缩小笔尖或标记范围";

/// Build a brush capsule row by row. Processing each capsule along its long
/// axis bounds work by the swept brush area, even for a large input gap.
fn paint(s:&mut Selection,m:&Mark,factor:[f32;2],max_bytes:usize,ctx:&Work)->Result<(),String>{
    let [width,height]=s.size();
    let r=(m.radius*factor[0].min(factor[1])).clamp(0.5,1200.);
    let [sx,sy]=factor;
    let mut prev=None;
    for &[cx,cy]in &m.points{
        ctx.checkpoint()?;
        let b=pos2(cx*sx,cy*sy);
        if !b.is_finite(){return Err("修复笔迹坐标无效".into())}
        let a=prev.replace(b).unwrap_or(b);
        let delta=b-a;let len=delta.length_sq();
        let low=((a.y.min(b.y)-r-1.).floor()as u32).min(height);
        let high=((a.y.max(b.y)+r+1.).ceil()as u32).min(height);
        for y in low..high{
            if y&31==0{ctx.checkpoint()?}
            let yc=y as f32+0.5;
            let (x0,x1)=if delta.y.abs()<0.01{(a.x,b.x)}
                else{let point=|v:f32|a.x+delta.x*((yc+v-a.y)/delta.y).clamp(0.,1.);(point(-r-1.),point(r+1.))};
            let mut x=((x0.min(x1)-r-1.).floor()as u32).min(width);
            let end=((x0.max(x1)+r+1.).ceil()as u32).min(width);
            while x<end{
                let count=tiles::span(x,end);
                if s.bytes()>max_bytes{return Err(LIMITED.into())}
                let row=s.row_mut(x,y);
                for (i,v) in row[..count].iter_mut().enumerate(){
                    let p=pos2(x as f32+i as f32+0.5,yc);
                    let t=if len>0.{(p-a).dot(delta)/len}else{0.};
                    let opacity=(r+0.5-p.distance(a+delta*t.clamp(0.,1.))).clamp(0.,1.);
                    let n=(opacity*65535.).round()as u16;
                    *v=if m.add{(*v).max(n)}else{(*v).min(!n)};
                }
                x+=count as u32;
            }
        }
    }
    Ok(())
}
pub(super) fn masks(doc:&Document,edit:&Edit,factor:[f32;2],budget:usize,ctx:&Work)->Result<(Selection,Selection),String>{
    let size=doc.dimensions();
    let mut target=doc.selection.clone().unwrap_or_else(||Selection::new(size,0));
    for s in edit.marks.iter().filter(|m|m.target){paint(&mut target,s,factor,budget/3,ctx)?;}
    target.trim();
    let mut allowed=match edit.o.area{
        Area::Auto=>Selection::new(size,65535),
        Area::Custom=>Selection::new(size,0),
        Area::Rectangle=>{
            if let Some([l,t,r,b])=target.bounds(){
                let pad=(edit.o.margin as f32*factor[0].min(factor[1])).round()as u32;
                let min=[l.saturating_sub(pad),t.saturating_sub(pad)];
                let max=[r.saturating_add(pad).min(size[0]),b.saturating_add(pad).min(size[1])];
                let pages=[0,1].map(|k|(max[k].div_ceil(tiles::EDGE)-min[k]/tiles::EDGE)as usize);
                if (min!=[0;2]||max!=size)&&pages[0].saturating_mul(pages[1]).saturating_mul(tiles::PIXELS*2)>budget/3{return Err(LIMITED.into())}
                Selection::rectangle(size,min,max)
            }else{Selection::new(size,0)}
        }
    };
    for s in edit.marks.iter().filter(|m|!m.target){paint(&mut allowed,s,factor,budget/3,ctx)?;}
    allowed.trim();
    Ok((target,allowed))
}
fn cache(doc:&Document,o:Repair,max:u32,ctx:&Work)->Result<Cache,String>{
    let longest=doc.width.max(doc.height);
    let [w,h]=doc.dimensions().map(|n|((n as f64*(max.min(longest)as f64)/longest as f64).round()as u32).max(1));
    let scale=[w as f32/doc.width as f32,h as f32/doc.height as f32];
    let mut thumb=Document::new(w,h,Depth::Sixteen)?;
    let source=Reference::from_doc(doc,doc.active,doc.edit_mask,o.range,o.ignore_adjust)?;
    let mut sampler=Sampler::new(source.clone(),Map::default(),false)?.sparse();
    let mut selection=doc.selection.as_ref().map(|s|Selection::new([w,h],s.base()));
    let mut row=vec![[0;4];w as usize];
    for y in 0..h{
        ctx.checkpoint()?;
        let v=(((y as f32+0.5)/scale[1])as u32).min(doc.height-1);
        if longest<=max{source.row(0,y,&mut row);}
        else{
            for (x,p)in row.iter_mut().enumerate(){
                let u=(((x as f32+0.5)/scale[0])as u32).min(doc.width-1);
                *p=sampler.get(u as f64,v as f64);
            }
        }
        let mut x=0;
        while x<w{
            let n=tiles::span(x,w);
            let chunk=&row[x as usize..x as usize+n];
            if chunk.iter().any(|v|v[3]>0){thumb.active_mut().pixels.row_mut(x,y,w).copy_from_slice(chunk);}
            if let (Some(dst),Some(src))=(&mut selection,&doc.selection){
                for i in x..x+n as u32{
                    let u=(((i as f32+0.5)/scale[0])as u32).min(doc.width-1);
                    let a=src.value(u,v);
                    if a!=dst.base(){dst.row_mut(i,y)[0]=a;}
                }
            }
            x+=n as u32;
        }
    }
    if let (Some(mask),Some(full))=(&mut selection,&doc.selection)&&mask.bounds().is_none()
        &&let Some([l,t,r,b])=full.bounds(){
        let x=((((l+r)as f32*0.5)*scale[0])as u32).min(w-1);
        let y=((((t+b)as f32*0.5)*scale[1])as u32).min(h-1);
        mask.row_mut(x,y)[0]=65535;
    }
    thumb.selection=selection;
    Ok(Cache{range:o.range,ignore:o.ignore_adjust,doc:thumb,scale})
}
fn opaque(c:Color,x:u32,y:u32,lut:Option<&Lut>)->Color{
    let p=icc::lookup(lut,c);
    let gray=if (x/12+y/12)%2==0{48059}else{53199};
    interpolate([gray,gray,gray,65535],[p[0],p[1],p[2],65535],p[3])
}
fn shade(c:Color,tint:[u8;3],opacity:u8)->Color{
    interpolate(c,[tint[0]as u16*257,tint[1]as u16*257,tint[2]as u16*257,65535],(opacity as u32*65535/100)as u16)
}
pub(super) fn preview(source:&Document,edit:Edit,old:Option<Cache>,side:u32,lut:Option<&Lut>,budget:usize,ctx:&Work)->Result<Preview,String>{
    let o=edit.o.settings;
    let cache=match old{
        Some(c) if c.range==o.range&&c.ignore==o.ignore_adjust=>c,
        _=>cache(source,o,side,ctx)?,
    };
    let doc=&cache.doc;
    let (target,allowed)=masks(doc,&edit,cache.scale,budget,ctx)?;
    let request=Repair{method:Method::Content,range:Range::Current,output:Output::Current,..o};
    let result=repair::solve(doc,request,&target,Some(&allowed),None,budget.saturating_sub(15<<20),ctx);
    let mut warning=String::new();
    let solved=match result{Ok(v)=>Some(v),Err(e)=>{ctx.checkpoint()?;warning=e;None}};
    let [w,h]=doc.dimensions();
    let n=w as usize*h as usize*4;
    let mut original=Vec::with_capacity(n);let mut sampled=Vec::with_capacity(n);
    let mut output=solved.as_ref().map(|_|Vec::with_capacity(n));
    let mut donors=0;let mut filled=0;
    for y in 0..h{
        ctx.checkpoint()?;
        for x in 0..w{
            let raw=doc.active_layer().pixels.pixel(x,y);
            let mut p=opaque(raw,x,y,lut);
            original.extend_from_slice(&rgba8(p));
            let mask=target.value(x,y);let donor=mask==0&&raw[3]!=0&&allowed.value(x,y)>=32768;
            donors+=usize::from(donor);filled+=usize::from(mask>0);
            if mask!=0{p=shade(p,[221,55,81],56);}
            else if edit.o.show&&donor!=edit.o.excluded{p=shade(p,edit.o.overlay,edit.o.opacity);}
            sampled.extend_from_slice(&rgba8(p));
            if let (Some(bytes),Some(v))=(&mut output,&solved){
                bytes.extend_from_slice(&rgba8(opaque(v.pixels.pixel(x,y),x,y,lut)));
            }
        }
    }
    let image=|pixels:Vec<u8>|egui::ColorImage::from_rgba_unmultiplied([w as usize,h as usize],&pixels);
    Ok(Preview{cache,original:image(original),sampled:image(sampled),result:output.map(image),donors,filled,warning})
}
