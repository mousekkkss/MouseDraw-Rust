use super::*;
use mousedraw_canvas::{Color,rgba8,blend_at,sample_span};
use mousedraw_filters::icc::{self,Lut};

#[derive(PartialEq,Clone)]
struct Key{
    project:u64,revision:u64,slot:usize,map:Map,rect:Rect,clip:Option<(Pos2,f32)>,size:[usize;2],
    mode:Blend,invert:bool,opacity:u16,lut:usize,
}
#[derive(Default)]
pub(super) struct Preview{
    job:Option<Ticket<(Key,egui::ColorImage)>>,
    image:Option<(Key,TextureHandle)>,
}
fn generate(k:&Key,doc:&Document,source:Reference,lut:Option<&Lut>,ctx:&mousedraw_workset::Context)->Result<egui::ColorImage,String>{
    let [w,h]=k.size;
    let mut sampler=Sampler::new(source,k.map,false)?.sparse();
    let mut pixels=Vec::with_capacity(4*w*h);
    let step=k.rect.size()/vec2(w as f32,h as f32);
    for y in 0..h{
        ctx.checkpoint()?;
        for x in 0..w{
            let p=k.rect.min+step*vec2(x as f32+0.5,y as f32+0.5);
            if k.clip.is_some_and(|(pos,r)|p.distance_sq(pos)>r*r){pixels.extend_from_slice(&[0;4]);continue}
            let mut c=sampler.get(p.x as f64-0.5,p.y as f64-0.5);
            if k.invert{for v in &mut c[..3]{*v=65535-*v;}}
            let (u,v)=(p.x as u32,p.y as u32);
            if k.mode!=Blend::Normal&&c[3]>0{
                let mut old:Color=[0;4];
                sample_span(doc,u,v,true,std::slice::from_mut(&mut old));
                let q=blend_at(old,[c[0],c[1],c[2],65535],65535,k.mode,u,v);
                c[..3].copy_from_slice(&q[..3]);
            }
            c[3]=mousedraw_canvas::mul(k.opacity,c[3]);
            pixels.extend_from_slice(&rgba8(icc::lookup(lut,c)));
        }
    }
    Ok(egui::ColorImage::from_rgba_unmultiplied(k.size,&pixels))
}
impl Preview{
    pub(super) fn busy(&self)->bool{self.job.is_some()}
    fn poll(&mut self,ctx:&Context){
        if let Some(result)=self.job.as_mut().and_then(Ticket::try_take){
            self.job=None;
            if let Ok((k,image))=result{
                if let Some((key,texture))=&mut self.image{
                    *key=k;texture.set(image,egui::TextureOptions::LINEAR);
                }else{
                    self.image=Some((k,ctx.load_texture("克隆预览",image,egui::TextureOptions::LINEAR)));
                }
            }
        }
    }
}
fn cross(p:&egui::Painter,at:Pos2){
    for s in [Stroke::new(3.,C::BLACK),Stroke::new(1.,C::WHITE)]{
        p.circle_stroke(at,4.,s);
        for v in [vec2(0.,8.),vec2(8.,0.)]{p.line_segment([at-v,at+v],s);}
    }
}
fn visible_rect(d:&Desk)->Rect{
    let r=d.view.rect;
    let mut box_=Rect::NOTHING;
    for corner in [r.left_top(),r.left_bottom(),r.right_top(),r.right_bottom()]{box_.extend_with(d.view.document(corner));}
    box_
}
impl Desk{
    pub fn retouch_overlay(&mut self,ui:&Ui){
        self.retouch.overlay.poll(ui.ctx());
        let Some(code)=self.input.extra.filter(|c|Self::retouch_tool(*c))else{return};
        if self.retouch.sample_drag.is_some(){return}
        if code==281{self.patch_overlay(ui);return}
        if self.retouch.modal()||self.input.space||self.input.pan.is_some()||self.input.picker{return}
        let painter=ui.painter().with_clip_rect(self.view.rect);
        let s=&self.retouch.sources;
        let Some(at)=self.input.hover.filter(|&p|self.view.hit(p))else{
            if code==275&&let Some(a)=s.active(){cross(&painter,self.view.screen(pos2(a.point[0] as f32,a.point[1] as f32)));}
            return
        };
        let p=self.view.document(at);
        let xy=[p.x as f64,p.y as f64];
        let t=&self.retouch.tips[tip_index(code)];
        let brush=if t.current{Some(&self.brushes[0])}else{None};
        let radius=brush.map_or(t.diameter,|b|t.linked_size.unwrap_or(b.size)).clamp(1.,1200.)*0.5;
        let ratio=brush.map_or(t.ratio*0.01,|b|b.ratio);
        let angle=brush.map_or(t.angle.to_radians(),|b|b.angle);
        if code==279&&self.retouch.healing.settings.method==mousedraw_filters::retouch::repair::Method::Eye{
            if let Some(start)=self.retouch.painting.start(){
                let a=self.view.document(start);
                let c=self.view.corners(a.min(p),a.max(p));
                painter.add(egui::Shape::closed_line(c.to_vec(),Stroke::new(2.5,C::BLACK)));
                painter.add(egui::Shape::closed_line(c.to_vec(),Stroke::new(1.,C::WHITE)));
                return
            }
        }
        if code==280&&!self.retouch.healing.pattern{
            if self.raw.modifiers.alt||s.pick{cross(&painter,at);return}
            if let Some(a)=s.active(){
                let m=self.retouch.painting.active_map().unwrap_or_else(||self.retouch.healing.source_map(a,xy));
                if let Some([x,y])=m.at(xy){cross(&painter,self.view.screen(pos2(x as f32,y as f32)));}
            }
        }
        if code==275{
            if self.raw.modifiers.alt||s.pick{cross(&painter,at);return}
            if let Some(a)=s.active(){
                let map=self.retouch.painting.active_map().unwrap_or_else(||a.transform(s.aligned,xy));
                if let Some([x,y])=map.at(xy){cross(&painter,self.view.screen(pos2(x as f32,y as f32)));}
                if s.show&&!(s.hide&&self.retouch_captured())&&s.opacity>0.{
                    let extent=if s.clip{Rect::from_center_size(p,egui::Vec2::splat(2.*radius))}else{visible_rect(self)};
                    let r=extent.intersect(Rect::from_min_size(Pos2::ZERO,self.view.size));
                    if r.is_positive(){
                        let factor=((if s.clip{128.}else{208.})/r.width().max(r.height())).min(self.view.zoom*self.ppp);
                        let size=[r.width(),r.height()].map(|n|(n*factor).round().clamp(1.,208.) as usize);
                        let lut=self.filters.display_lut(self.editor.doc());
                        let key=Key{project:self.projects.current.key,revision:self.editor.revision(),slot:s.index,map,rect:r,
                            clip:s.clip.then_some((p,radius)),size,mode:s.overlay,invert:s.invert,
                            opacity:(s.opacity*655.35).round()as u16,lut:lut.as_ref().map_or(0,|v|v.as_ptr() as usize)};
                        if let Some((k,texture))=&self.retouch.overlay.image&&*k==key{
                            let mut mesh=egui::Mesh::with_texture(texture.id());
                            for (pos,uv) in self.view.corners(r.min,r.max).into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]){
                                mesh.vertices.push(egui::epaint::Vertex{pos,uv,color:C::WHITE});
                            }
                            mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);painter.add(egui::Shape::mesh(mesh));
                        }else if self.retouch.overlay.job.is_none()&&let Ok(pool)=self.resources.queue(){
                            let source=queue::SourceSpec::anchor(s,a);
                            let doc=self.editor.doc().clone();
                            self.retouch.overlay.job=pool.submit(Priority::Background,6<<20,move|ctx|{
                                let source=source.read(&doc)?.ok_or("仿制源无效")?;
                                let image=generate(&key,&doc,source,lut.as_ref(),ctx)?;
                                Ok((key,image))
                            }).ok();
                        }
                    }
                }
            }
        }
        let rot=egui::emath::Rot2::from_angle(angle);
        let ring:Vec<_>=(0..48).map(|i|{
            let a=std::f32::consts::TAU*i as f32/48.;
            self.view.screen(p+rot*(vec2(a.cos(),a.sin()*ratio)*radius))
        }).collect();
        painter.add(egui::Shape::closed_line(ring.clone(),Stroke::new(2.5,C::from_black_alpha(153))));
        painter.add(egui::Shape::closed_line(ring,Stroke::new(1.,C::WHITE)));
    }
}
