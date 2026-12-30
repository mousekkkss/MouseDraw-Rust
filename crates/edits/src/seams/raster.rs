use super::*;
use super::energy::{Grid,Field};

struct Plane<'a>{
    data:&'a Tiles,mask:bool,base:Color,depth:Depth,locked:bool,
    selection:Option<&'a Selection>,q:&'a State,field:&'a Field,
}
#[derive(Default)]
struct Sample{pixel:Color,coverage:u16}

fn word(n:f64)->u16{n.round().clamp(0.,65535.)as u16}
impl<'a> Plane<'a>{
    fn new(d:&'a Document,mask:bool,q:&'a State,field:&'a Field)->Self{
        let l=d.active_layer();
        Self{data:l.plane(mask),mask,base:if mask{alpha(l.mask_default)}else{CLEAR},depth:d.depth,
            locked:!mask&&l.alpha_lock,selection:if q.scope==Scope::Selection{d.selection.as_ref()}else{None},q,field}
    }
    fn original(&self,x:u32,y:u32)->Color{
        self.data.tile(tiles::coord(x,y)).map_or(self.base,|t|t.pixels()[tiles::offset(x,y)])
    }
    fn sample(&self,point:Point)->Sample{
        let [x,y]=point;
        let target=self.q.target;
        let edge=|a:f64,b:f64|(a.min(b)+0.5).clamp(0.,1.);
        let cover=edge(x-target.x,target.x+target.w-x)*edge(y-target.y,target.y+target.h-y);
        if cover<=0.{return Sample::default();}
        let src=self.q.source;
        let uv=target.uv([x,y]).map(|v|v.clamp(0.,1.));
        let [x,y]=src.at(self.field.source(uv));
        let ix=|v:i32|v.clamp(src.x as i32,(src.x+src.w)as i32-1)as u32;
        let iy=|v:i32|v.clamp(src.y as i32,(src.y+src.h)as i32-1)as u32;
        let kernel=self.q.kernel;
        if kernel==Kernel::Nearest{
            let (a,b)=(ix(x.floor()as i32),iy(y.floor()as i32));
            let mut pixel=self.original(a,b);
            let coverage=word(self.selection.map_or(FULL,|s|s.value(a,b))as f64*cover);
            pixel[3]=mul(pixel[3],coverage);
            return Sample{pixel,coverage}
        }
        let (u,v)=(x-0.5,y-0.5);
        let radius=kernel.radius().ceil() as i32;
        let mut weighted=[0.;4];let mut selected=0.;let mut sum=0.;
        let (left,top)=(u.floor()as i32,v.floor()as i32);
        for j in top+1-radius..=top+radius{
            let wy=kernel.value(j as f64-v);
            if wy.abs()<1e-12{continue;}
            for i in left+1-radius..=left+radius{
                let weight=wy*kernel.value(i as f64-u);
                if weight.abs()<1e-12{continue;}
                let (a,b)=(ix(i),iy(j));
                let pixel=self.original(a,b);
                let m=self.selection.map_or(FULL,|s|s.value(a,b))as f64;
                let alpha=pixel[3]as f64*(m/65535.)*weight;
                for k in 0..3{weighted[k]+=pixel[k]as f64*alpha;}
                weighted[3]+=alpha;
                selected+=m*weight;sum+=weight;
            }
        }
        if sum.abs()<1e-12{return Sample::default();}
        let mut pixel=CLEAR;
        let coverage=word(selected*cover/sum);
        if weighted[3]>1e-9{
            for k in 0..3{pixel[k]=word(weighted[k]/weighted[3]);}
            pixel[3]=word(weighted[3]*cover/sum).min(coverage);
        }
        Sample{pixel,coverage}
    }
    fn render(&self,x:u32,y:u32)->Sample{
        let mut out=self.sample([x as f64+0.5,y as f64+0.5]);
        if let Some(area)=self.selection{
            let mut base=self.original(x,y);
            let old=area.value(x,y);
            base[3]=mul(base[3],!old);
            if self.mask{
                out.pixel=alpha(mul(base[3],!out.coverage).saturating_add(out.pixel[3]));
            }else{
                if base[3]==0{base=CLEAR;}
                out.pixel=mousedraw_canvas::blend(base,out.pixel,FULL,Blend::Normal);
            }
        }else if self.mask{
            out.pixel=alpha(mul(self.base[3],!out.coverage).saturating_add(out.pixel[3]));
        }
        if self.locked{
            let old=self.original(x,y);
            if out.pixel[3]==0||old[3]==0{out.pixel=old;}else{out.pixel[3]=old[3];}
        }
        if !self.mask{out.pixel=quantize(out.pixel,self.depth);}
        out
    }
    fn tiles(&self,size:Coord,w:&mut Work<'_>,progress:&mut dyn FnMut(f32))->Result<(Tiles,Option<Selection>)>{
        let mut keys=std::collections::BTreeSet::new();
        let page_cost=BYTES+112+if self.selection.is_some(){sel::PAGE_BYTES+112}else{0};
        for r in [Some(self.q.target), (self.selection.is_some()||self.locked).then_some(self.q.source)].into_iter().flatten(){
            let x0=(r.x.floor()as u32)/EDGE;
            let y0=(r.y.floor()as u32)/EDGE;
            let x1=((r.x+r.w).ceil()as u32).min(size[0]).div_ceil(EDGE);
            let y1=((r.y+r.h).ceil()as u32).min(size[1]).div_ceil(EDGE);
            let count=(x1.saturating_sub(x0)as usize).saturating_mul(y1.saturating_sub(y0)as usize);
            if count.saturating_mul(page_cost)>w.remaining(){return Err("缩放区域需要更多内存，请缩小目标范围".into());}
            for y in y0..y1{for x in x0..x1{keys.insert([x,y]);}}
        }
        let mut out=if self.selection.is_some(){self.data.clone()}else{Tiles::default()};
        let mut selection=self.selection.map(|_|Selection::new(size,0));
        let count=keys.len().max(1);
        for (index,key) in keys.into_iter().enumerate(){
            w.reserve(page_cost)?;
            let mut tile=vec![self.base;PIXELS];
            let mut coverage=selection.as_ref().map(|_|vec![0;PIXELS]);
            let (x,y)=(key[0]*EDGE,key[1]*EDGE);
            for j in 0..(size[1]-y).min(EDGE){
                if j.is_multiple_of(16){w.checkpoint()?;}
                for i in 0..(size[0]-x).min(EDGE){
                    let Sample{pixel,coverage:a}=self.render(x+i,y+j);
                    let at=j as usize*SIDE+i as usize;
                    tile[at]=pixel;
                    if let Some(mask)=&mut coverage{mask[at]=a;}
                }
            }
            if let (Some(next),Some(page))=(&mut selection,coverage)&&page.iter().any(|&v|v!=0){
                next.set_page(key,page)?;
            }
            store(&mut out,key,tile,self.base);
            progress((index+1)as f32/count as f32);
        }
        Ok((out,selection))
    }
}
fn duplicate(d:&mut Document,l:&Layer,w:&mut Work<'_>)->Result<()>{
    let mut copy=l.clone();
    copy.name=format!("{} · 内容识别缩放",l.name);
    copy.link=None;
    copy.locked=false;
    copy.lock_pixels=false;copy.lock_position=false;
    let special=effect::protected(l)||effect::has_stack(l);
    let mask=mousedraw_paths::layer_mask(l)?;
    if special{copy.metadata.clear();}
    copy.forget_exterior(false);
    let id=crate::insert_layer(d,copy)?;
    if special{
        if let Some(mask)=&mask{
            mousedraw_paths::set_mask(d,id,Some(mask),sel::Work::new(w.ctx,w.remaining()))?;
            if let Some((p,_))=vector_mask::get(d,id){w.reserve(p.len().saturating_mul(BYTES+96))?;}
        }
    }else{vector_mask::duplicate(d,l.id,id);}
    d.layer_mut(l.id).ok_or(CHANGED)?.visible=false;
    Ok(())
}
pub(super) fn apply(next:&mut Document,source:&Document,q:&State,field:&Field,w:&mut Work<'_>,progress:&mut dyn FnMut(f32))->Result<()>{
    let l=source.active_layer();
    let mask=source.edit_mask;
    let linked=!mask&&q.linked_masks&&q.scope!=Scope::Selection;
    let raster=linked&&l.mask.is_some()&&l.mask_linked;
    let vector=linked&&mousedraw_paths::layer_mask(l)?.is_some_and(|m|m.linked);
    let split=if raster{0.67}else{1.};
    let plane=Plane::new(source,mask,q,field);
    let (pixels,area)=plane.tiles(source.dimensions(),w,&mut |p|progress(p*split))?;
    if q.copy{duplicate(next,l,w)?;}
    let layer=next.active_mut();
    layer.forget_exterior(mask);
    *layer.plane_mut(mask)=pixels;
    if q.scope==Scope::Selection{next.selection=area;}
    if raster{
        let mask=Plane::new(source,true,q,field);
        let (pixels,_)=mask.tiles(source.dimensions(),w,&mut |p|progress(split+(1.-split)*p))?;
        let l=next.active_mut();l.forget_exterior(true);l.mask=Some(pixels);
    }
    if vector{
        let id=next.active;
        mousedraw_paths::transform(next,Some(&[id]),|p|q.target.at(field.target(q.source.uv(p))))?;
        let mask=mousedraw_paths::layer_mask(next.active_layer())?;
        mousedraw_paths::set_mask(next,id,mask.as_ref(),sel::Work::new(w.ctx,w.remaining()))?;
    }
    Ok(())
}
fn display(mut p:Color,mask:bool,weight:u16)->[u8;4]{
    if mask{p=[p[3],p[3],p[3],FULL];}
    else{p[3]=mul(p[3],weight);}
    rgba8(p)
}
pub(super) fn preview(d:&Document,q:&State,field:&Field,grid:Grid,side:u32,w:&mut Work<'_>)->Result<Preview>{
    let scale=(side as f64/d.width.max(d.height)as f64).min(1.);
    let size=d.dimensions().map(|n|(n as f64*scale).round().max(1.)as u32);
    let count=size[0]as usize*size[1]as usize;
    w.reserve(count*8+grid.guard.len()*4)?;
    let mask=d.edit_mask;
    let l=d.active_layer();
    let linked=q.linked_masks&&q.scope!=Scope::Selection&&!mask;
    let raster=linked&&l.mask_linked&&l.mask.is_some()&&l.mask_enabled;
    let vector=vector_mask::for_layer(d,l);
    let move_vector=linked&&vector.is_some()&&mousedraw_paths::layer_mask(l)?.is_some_and(|m|m.linked);
    let plane=Plane::new(d,mask,q,field);
    let matte=raster.then(||Plane::new(d,true,q,field));
    let mut base=Vec::with_capacity(count*4);let mut result=Vec::with_capacity(count*4);
    let changed=q.changed();
    for row in 0..size[1]{
        w.checkpoint()?;
        for col in 0..size[0]{
            let x=((col as f64+0.5)*d.width as f64/size[0] as f64)as u32;
            let y=((row as f64+0.5)*d.height as f64/size[1]as f64)as u32;
            let old=plane.original(x,y);
            let before=display(old,mask,vector_mask::weight(d,l,x,y));
            base.extend(before);
            if !changed{result.extend(before);continue;}
            let sample=plane.render(x,y);
            let mut weight=matte.as_ref().map_or_else(||l.mask_weight_at(d.dimensions(),x,y),|p|l.mask_strength(p.render(x,y).pixel[3]));
            if let Some((tiles,blank))=vector{
                let [a,b]=if move_vector{
                    q.source.at(field.source(q.target.uv([x as f64+0.5,y as f64+0.5]))).map(|n|n.floor()as u32)
                }else{[x,y]};
                let value=tiles.tile(tiles::coord(a,b)).map_or(blank,|p|p.pixels()[tiles::offset(a,b)][3]);
                weight=mul(weight,value);
            }
            result.extend(display(sample.pixel,mask,weight));
        }
    }
    let mut overlay=Vec::with_capacity(grid.guard.len()*4);
    for importance in grid.guard{
        let mut color=if importance>=0.{[245,73,54,0]}else{[34,119,245,0]};
        color[3]=(importance.abs()*255.).round() as u8;
        overlay.extend(color);
    }
    Ok(Preview{size,base,result,overlay,analysis:grid.size})
}
