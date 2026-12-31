use super::*;
use egui::{ColorImage,Mesh,epaint::Vertex};
use mousedraw_canvas::{rgba8,Color,Blend,mul,EDGE,tiles};
use mousedraw_composite_gpu::Lut;

pub(super) fn fast(doc:&Document)->bool{
    let l=doc.active_layer();
    !l.alpha_lock&&doc.selection.is_none()&&!l.clip&&l.blend==Blend::Normal
        &&l.mask.is_none()&&mousedraw_canvas::vector_mask::for_layer(doc,l).is_none()
}
fn colour(p:Color,lut:Option<&Lut>)->C{
    let [r,g,b,a]=rgba8(crate::display::in_proof(p,lut));
    C::from_rgba_unmultiplied(r,g,b,a)
}
pub(super) fn motif(
    doc:&Document,src:&repeat::Source,edge:u32,budget:usize,ctx:&Worker,lut:Option<&Lut>,
)->Result<ColorImage,String>{
    let [x,y,r,b]=src.bounds.map(|v|v as u32);
    let layer=doc.active_layer();
    let (w,h)=(r-x,b-y);
    let edge=edge.max(1).min(((budget/40)as f64).sqrt()as u32);
    if edge==0{return Err("重复预览超出内存额度".into());}
    let step=w.max(h).div_ceil(edge).max(1);
    let [cols,rows]=[w,h].map(|d|d.div_ceil(step)as usize);
    if cols*rows*8>budget{return Err("重复预览超出内存额度".into());}
    let amount=mul(layer.opacity,layer.fill_opacity);
    let mut image=ColorImage::new([cols,rows],C::TRANSPARENT);
    if step>1{
        // Accumulate occupied source pages. Nearest-centre sampling can
        // miss every pixel of a one-pixel line on a large empty canvas.
        let mut sums=vec![[0u64;4];cols*rows];
        let index=|k:u32,n:usize,span:u32|(u64::from(k)*n as u64/u64::from(span))as usize;
        for ([cx,cy],tile) in layer.pixels.iter_rect(tiles::coord(x,y),[r.div_ceil(EDGE),b.div_ceil(EDGE)]){
            ctx.checkpoint()?;
            let first=(cx*EDGE).max(x);
            let end=((cx+1)*EDGE).min(r);
            if first>=end{continue;}
            for sy in (cy*EDGE).max(y)..((cy+1)*EDGE).min(b){
                let row=index(sy-y,rows,h)*cols;
                let start=tiles::offset(first,sy);
                for (k,v) in tile.span(start,(end-first)as usize).iter().enumerate(){
                    if v[3]==0{continue;}
                    let cell=&mut sums[row+index(first+k as u32-x,cols,w)];
                    let alpha=u64::from(v[3]);
                    for c in 0..3{cell[c]+=u64::from(v[c])*alpha;}
                    cell[3]+=alpha;
                }
            }
        }
        let span=|i:usize,n:usize,w:u32|{
            let start=|t:usize|(t as u64*u64::from(w)).div_ceil(n as u64);
            start(i+1)-start(i)
        };
        for (i,(p,sum)) in image.pixels.iter_mut().zip(sums).enumerate(){
            if i%8192==0{ctx.checkpoint()?;}
            let mass=sum[3];
            if mass==0{continue;}
            let count=span(i%cols,cols,w)*span(i/cols,rows,h);
            let mut v=sum.map(|s|((s+mass/2)/mass)as u16);
            v[3]=mul(((mass+count/2)/count)as u16,amount);
            *p=colour(v,lut);
        }
        return Ok(image);
    }
    for j in 0..rows{
        if j%16==0{ctx.checkpoint()?;}
        let py=y+(((2*j+1)as u64*u64::from(h))/(rows*2)as u64)as u32;
        for i in 0..cols{
            let px=x+(((2*i+1)as u64*u64::from(w))/(cols*2)as u64)as u32;
            let mut p=layer.pixels.pixel(px,py);
            p[3]=mul(p[3],amount);
            image.pixels[j*cols+i]=colour(p,lut);
        }
    }
    Ok(image)
}

fn image(p:repeat::Patch,lut:Option<&Lut>,ctx:&Worker)->Result<ColorImage,String>{
    let [w,h]=p.size;
    let mut image=ColorImage::new([w as usize,h as usize],C::TRANSPARENT);
    for y in 0..h{
        if y%8==0{ctx.checkpoint()?;}
        let mut x=0;
        while x<w{
            let src=p.pixels.row(x,y,w);
            let i=(y*w+x)as usize;
            for (pixel,&v) in image.pixels[i..].iter_mut().zip(src){*pixel=colour(v,lut);}
            x+=src.len()as u32;
        }
    }
    Ok(image)
}
fn texture(ctx:&Context,image:ColorImage)->TextureHandle{
    ctx.load_texture("repeat-draft",image,egui::TextureOptions::LINEAR)
}
#[derive(Default)]
pub(super) struct Draft{
    motif:Option<TextureHandle>,overlay:Option<TextureHandle>,serial:u64,
}
impl Draft{
    pub fn new(src:Option<ColorImage>,ctx:&Context)->Self{
        Self{motif:src.map(|image|texture(ctx,image)),..Default::default()}
    }
    pub fn clear(&mut self){*self=Self::default();}
    pub fn paint(&self,painter:&egui::Painter,view:&View,s:&Spec,src:&repeat::Source){
        if let Some(tex)=&self.motif{
            let Ok(stamps)=repeat::placements(src,s)else{return;};
            let [l,t,r,b]=src.bounds.map(|v|v as f32);
            let mut mesh=Mesh::with_texture(tex.id());
            for stamp in stamps{
                let corners=[pos2(l,t),pos2(r,t),pos2(r,b),pos2(l,b)].map(|q|{
                    let p=stamp.map([f64::from(q.x),f64::from(q.y)]);
                    pos2(p[0]as f32,p[1]as f32)
                });
                quad(&mut mesh,view,corners);
            }
            if !mesh.indices.is_empty(){painter.add(egui::Shape::mesh(mesh));}
        }else if let Some(tex)=&self.overlay{
            let mut mesh=Mesh::with_texture(tex.id());
            let p=view.size;
            quad(&mut mesh,view,[Pos2::ZERO,pos2(p.x,0.),p.to_pos2(),pos2(0.,p.y)]);
            painter.add(egui::Shape::mesh(mesh));
        }
    }
}

fn quad(mesh:&mut Mesh,view:&View,corners:[Pos2;4]){
    let mut poly=corners.into_iter().zip([Pos2::ZERO,pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]).collect::<Vec<_>>();
    let mut scratch=Vec::with_capacity(8);
    for (axis,edge,positive) in [(0,0.,true),(0,view.size.x,false),(1,0.,true),(1,view.size.y,false)]{
        let Some(&(mut a,mut uv))=poly.last()else{return;};
        let inside=|p:Pos2|if positive{p[axis]>=edge}else{p[axis]<=edge};
        scratch.clear();
        for &(b,st) in &poly{
            if inside(a)!=inside(b){
                let t=(edge-a[axis])/(b[axis]-a[axis]);
                scratch.push((a+(b-a)*t,uv+(st-uv)*t));
            }
            if inside(b){scratch.push((b,st));}
            a=b;uv=st;
        }
        std::mem::swap(&mut poly,&mut scratch);
    }
    let n=mesh.vertices.len()as u32;
    for i in 2..poly.len()as u32{mesh.indices.extend([n,n+i-1,n+i]);}
    mesh.vertices.extend(poly.into_iter().map(|(q,uv)|Vertex{pos:view.screen(q),uv,color:C::WHITE}));
}

impl Session{
    pub(super) fn schedule(&mut self,d:&Desk){
        if let Some((serial,task))=&mut self.coarse&&let Some(r)=task.try_take(){
            let serial=*serial;
            self.coarse=None;
            if self.result.is_none()&&self.spec.ready(){
                match r{
                    Ok(img)=>self.draft.overlay=Some(texture(&d.context,img)),
                    Err(e) if serial==self.serial=>self.warning=e,
                    _=>{}
                }
                self.draft.serial=serial;
                d.context.request_repaint();
            }
        }
        if let Some(v)=self.precise.as_mut().and_then(Ticket::try_take){
            self.precise=None;
            match v{
                Ok(out)=>{
                    self.projection=Default::default();
                    self.result=Some(out);
                    self.draft.overlay=None;
                    self.warning.clear();
                }
                Err(e)=>self.warning=e,
            }
            d.context.request_repaint();
        }
        if !self.spec.ready(){self.draft.overlay=None;return;}
        if self.result.is_some()||self.precise.is_some(){return;}
        if self.drag.is_none()&&d.now>=self.due{
            if self.due.is_infinite(){return;}
            self.due=f64::INFINITY;
            let budget=d.resources.limits.bytes()/if d.low_memory(){6}else{3};
            let mut doc=d.editor.doc().clone();let src=self.source.clone();let spec=self.spec.clone();
            match d.resources.queue().and_then(|q|q.submit(Priority::Interactive,budget,move|ctx|{
                let changed=repeat::apply(&mut doc,&src,&spec,budget,ctx)?;
                Ok((doc,changed))
            })){
                Ok(t)=>self.precise=Some(t),Err(e)=>self.warning=e,
            }
            return;
        }
        if self.due.is_finite()&&self.due>d.now{
            d.context.request_repaint_after(Duration::from_secs_f64((self.due-d.now).min(0.15)));
        }
        if self.draft.motif.is_some()||self.draft.serial==self.serial||self.coarse.is_some(){return;}
        let doc=d.editor.doc().clone();let src=self.source.clone();let spec=self.spec.clone();
        let lut=d.filters.display_lut(&doc);
        let limit=d.max_texture.min(if d.android||d.low_memory(){512}else{896})as u32;
        let budget=(d.resources.limits.bytes()/8).min(32<<20);
        match d.resources.queue().and_then(|q|q.submit(Priority::Interactive,budget,move|ctx|{
            let p=repeat::preview(&doc,&src,&spec,limit,budget.saturating_sub(4*limit as usize*limit as usize),ctx)?;
            image(p,lut.as_ref(),ctx)
        })){
            Ok(t)=>self.coarse=Some((self.serial,t)),
            Err(e)=>{self.warning=e;self.draft.serial=self.serial;}
        }
    }
}
