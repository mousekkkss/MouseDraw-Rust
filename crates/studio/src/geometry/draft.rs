//! While the pointer is moving, upload only the lifted subject and the
//! stationary upper layers. A stationary preview and the committed image
//! always use the original document and full resolution.
use super::*;
use frame::{pos,unit};
use mousedraw_composite_gpu::Lut;
use mousedraw_canvas::{self as canvas,Color,EDGE,Selection,Tiles,tiles,rgba8,flatten_tile,mul};
use egui::{TextureHandle,TextureOptions,Mesh,Shape,ColorImage,Color32,epaint::Vertex};

pub(super) struct Draft<T>{
    pub backdrop:Document,
    subject:T,cover:Option<T>,
}
pub(super) type Images=Draft<ColorImage>;
pub(super) type Textures=Draft<TextureHandle>;

fn crop_plane(data:&mut Tiles,clip:&Selection,budget:&mut usize,ctx:&WorkContext)->Result<()>{
    for key in data.iter().filter_map(|(key,_)|(clip.base()!=0||clip.page(key).is_some()).then_some(key)).collect::<Vec<_>>(){
        ctx.checkpoint()?;
        let mask=clip.page(key);
        if mask.is_none()&&clip.base()==u16::MAX{data.set(key,None);continue;}
        let Some(v)=data.tile(key)else{continue;};
        *budget=budget.checked_sub(tiles::BYTES).ok_or("移动预览超出工作内存")?;
        let mut values=v.read_pixels().into_owned();
        for (i,p) in values.iter_mut().enumerate(){
            p[3]=mul(p[3],!mask.map_or(clip.base(),|a|a[i]));
        }
        data.set(key,canvas::Tile::from_pixels(values).map(std::sync::Arc::new));
    }
    Ok(())
}
fn tint([r,g,b,a]:Color)->Color32{
    let [r,g,b,a]=rgba8([r,g,b,a]);
    Color32::from_rgba_unmultiplied(r,g,b,a)
}
pub(super) fn image(doc:&Document,clip:Option<&Selection>,rect:tx::Bounds,edge:u32,budget:&mut usize,ctx:&WorkContext,lut:Option<&Lut>)->Result<ColorImage>{
    let [l,t,r,b]=rect.map(|v|v as u32);
    let span=[r.saturating_sub(l).max(1),b.saturating_sub(t).max(1)];
    let div=span[0].max(span[1]).div_ceil(edge.max(1)).max(1);
    let [w,h]=span.map(|v|v.div_ceil(div) as usize);
    *budget=budget.checked_sub(w*h*4).ok_or("变换预览超出内存预算")?;
    let mut img=ColorImage::new([w,h],Color32::TRANSPARENT);
    let tx=tiles::coord(l,t);
    let ty=tiles::coord(r-1,b-1);
    let sample=|n:u32,count:usize,x:usize|(n as u64*(2*x+1) as u64/(count*2) as u64) as u32;
    let start=|x:u32,o:u32,n:u32,count:usize|{
        ((x.saturating_sub(o) as u64*count as u64+n as u64/2)/n as u64) as usize
    };
    for key in doc.content_in(tx,ty){
        ctx.checkpoint()?;
        let [x0,y0]=key.map(|v|v*EDGE);
        let x1=x0+EDGE;let y1=y0+EDGE;
        let x=start(x0,l,span[0],w).saturating_sub(1)..(start(x1,l,span[0],w)+1).min(w);
        let y=start(y0,t,span[1],h).saturating_sub(1)..(start(y1,t,span[1],h)+1).min(h);
        let page=flatten_tile(doc,key,false);
        for v in y{
            let py=t+sample(span[1],h,v);
            if py<y0||py>=y1{continue;}
            for u in x.clone(){
                let px=l+sample(span[0],w,u);
                if px<x0||px>=x1{continue;}
                let mut p=page[tiles::offset(px,py)];
                if let Some(s)=clip{p[3]=mul(p[3],s.value(px,py));}
                img.pixels[v*w+u]=tint(crate::display::in_proof(p,lut));
            }
        }
    }
    Ok(img)
}
pub(super) fn prepare(doc:Document,ids:&[u64],options:Options,rect:tx::Bounds,edge:u32,mut budget:usize,ctx:&WorkContext,lut:Option<&Lut>)->Result<Images>{
    let selected=tx::targets(&doc,ids,options)?;
    if matches!(options.scope,Scope::Selection|Scope::Mask){
        let [l,t,r,b]=rect.map(|v|v as u32);
        let dims=[r-l,b-t];
        let div=dims[0].max(dims[1]).div_ceil(edge.max(1)).max(1);
        let [w,h]=dims.map(|v|v.div_ceil(div) as usize);
        if w*h*4>budget{return Err("变换预览超出内存预算".into());}
        let mut img=ColorImage::new([w,h],Color32::TRANSPARENT);
        let layer=doc.active_layer();
        for y in 0..h{
            ctx.checkpoint()?;
            for x in 0..w{
                let [x0,y0]=[l+(x as u32*div+div/2).min(dims[0]-1),t+(y as u32*div+div/2).min(dims[1]-1)];
                let a=doc.selection.as_ref().map_or(u16::MAX,|s|s.value(x0,y0));
                let a=if options.scope==Scope::Mask{mul(a,layer.mask_weight_at(doc.dimensions(),x0,y0))}else{a};
                img.pixels[y*w+x]=Color32::from_rgba_unmultiplied(205,38,78,(a as u32*120/65535) as u8);
            }
        }
        return Ok(Draft{backdrop:doc,subject:img,cover:None});
    }
    let mut backdrop=doc.clone();
    let mut front=doc.clone();
    let mut subject=doc.clone();
    let top=doc.layers.iter().rposition(|l|selected.contains(&l.id)).ok_or("找不到所选图层")?;
    let flat=doc.layers.iter().all(|l|l.parent.is_none()&&!l.clip&&!l.group);
    let mut has_upper=false;
    for (i,l) in doc.layers.iter().enumerate(){
        let hit=selected.contains(&l.id);
        let upper=flat&&i>top&&l.visible;
        has_upper|=upper;
        front.layers[i].visible=upper;
        if upper{backdrop.layers[i].visible=false;}
        if !hit{
            subject.layers[i].visible=l.visible&&l.group&&selected.iter().any(|&id|doc.inside(id,l.id));
            continue;
        }
        if !options.copy{
            if let Some(s)=&doc.selection{
                crop_plane(&mut backdrop.layers[i].pixels,s,&mut budget,ctx)?;
            }else{
                backdrop.layers[i].visible=false;
            }
        }
        if l.clip&&doc.layers[..i].iter().rev().find(|p|p.parent==l.parent&&!p.clip).is_none_or(|p|!selected.contains(&p.id)){
            subject.layers[i].clip=false;
        }
    }
    let top=image(&subject,doc.selection.as_ref(),rect,edge,&mut budget,ctx,lut)?;
    let cover=if has_upper{Some(image(&front,None,tx::canvas(doc.dimensions()),edge,&mut budget,ctx,lut)?)}else{None};
    Ok(Draft{backdrop,subject:top,cover})
}
impl Images{
    pub fn upload(self,ctx:&egui::Context,kernel:Kernel)->Textures{
        let opts=if kernel==Kernel::Nearest{TextureOptions::NEAREST}else{TextureOptions::LINEAR};
        Draft{backdrop:self.backdrop,subject:ctx.load_texture("transform-motion",self.subject,opts),
            cover:self.cover.map(|image|ctx.load_texture("stationary-layers",image,TextureOptions::LINEAR))}
    }
}
#[derive(Clone,Copy)]
struct Texel{p:tx::Pt,uv:tx::Pt}
fn clip(input:&[Texel],axis:usize,edge:f64,sign:f64,out:&mut Vec<Texel>){
    let Some(mut last)=input.last().copied()else{return;};
    let mut inside=(last.p[axis]-edge)*sign>=0.;
    for &v in input{
        let now=(v.p[axis]-edge)*sign>=0.;
        if now!=inside{
            let t=(edge-last.p[axis])/(v.p[axis]-last.p[axis]);
            out.push(Texel{p:tx::mix(last.p,v.p,t),uv:tx::mix(last.uv,v.uv,t)});
        }
        if now{out.push(v);}
        last=v;inside=now;
    }
}
impl Textures{
    pub fn draw(&self,ui:&Ui,view:&View,frame:&Frame,grid:&tx::Mesh){
        let painter=ui.painter().with_clip_rect(view.rect);
        let mut mesh=Mesh::with_texture(self.subject.id());
        let mut a=Vec::with_capacity(10);let mut b=Vec::with_capacity(10);
        let size=self.backdrop.dimensions().map(f64::from);
        let source=frame.source_rect();
        for [l,r,u,v] in grid.cells(){
            for tri in [[l,r,u],[l,u,v]]{
                a.clear();
                for i in tri{a.push(Texel{p:grid.destination[i],uv:unit(grid.source[i],source)});}
                if !a.iter().all(|t|t.p[0]>=0.&&t.p[1]>=0.&&t.p[0]<=size[0]&&t.p[1]<=size[1]){
                    // Clip in document space. A screen-space scissor cuts
                    // the wrong edge in rotated or reflected views.
                    for (axis,edge,sign) in [(0,0.,1.),(0,size[0],-1.),(1,0.,1.),(1,size[1],-1.)]{
                        b.clear();clip(&a,axis,edge,sign,&mut b);std::mem::swap(&mut a,&mut b);
                        if a.len()<3{break;}
                    }
                }
                if a.len()<3{continue;}
                let n=mesh.vertices.len() as u32;
                mesh.vertices.extend(a.iter().map(|v|Vertex{pos:view.screen(pos(v.p)),uv:pos(v.uv),color:Color32::WHITE}));
                for i in 2..a.len() as u32{mesh.indices.extend_from_slice(&[n,n+i-1,n+i]);}
            }
        }
        if !mesh.indices.is_empty(){painter.add(Shape::mesh(mesh));}
        if let Some(top)=&self.cover{
            let mut mesh=Mesh::with_texture(top.id());
            for p in tx::rectangle(tx::canvas(self.backdrop.dimensions())){
                mesh.vertices.push(Vertex{pos:view.screen(pos(p)),uv:pos([p[0]/size[0],p[1]/size[1]]),color:Color32::WHITE});
            }
            mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);painter.add(Shape::mesh(mesh));
        }
    }
}
