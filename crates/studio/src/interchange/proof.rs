use super::*;
use egui::{Align2,FontId,Sense,TextureHandle,TextureOptions};
use std::io::{self,Cursor,Seek,SeekFrom};
#[cfg(test)]
mod checks;
#[cfg(all(test, target_os = "linux"))]
mod reserve;

#[derive(Clone,PartialEq)]
struct Key{recipe:Batch,index:usize,pair:bool,full:bool,edge:u32}
struct Shot{
    output:egui::ColorImage,
    original:Option<egui::ColorImage>,
    size:[u32;2],
    name:String,
    bytes:Option<usize>,
}
struct Ready{
    output:TextureHandle,original:Option<TextureHandle>,name:String,size:[u32;2],bytes:Option<usize>,
}
struct Limited{file:Cursor<Vec<u8>>,cap:usize}
impl Write for Limited{
    fn write(&mut self,buf:&[u8])->io::Result<usize>{
        let end=self.file.position().saturating_add(buf.len() as u64);
        if end>self.cap as u64{
            return Err(io::Error::other("校样文件超出预览预算，请直接导出"));
        }
        // Cursor's normal doubling can exceed the cap even for a legal
        // write. Reserve before it can fill a seek gap or change any bytes.
        let end=end as usize;
        let data=self.file.get_mut();
        if end>data.capacity(){
            let target=data.capacity().saturating_mul(2).max(8).max(end).min(self.cap);
            let len=data.len();
            if data.try_reserve_exact(target-len).is_err()
                &&(target==end||data.try_reserve_exact(end-len).is_err()){
                return Err(io::ErrorKind::OutOfMemory.into());
            }
        }
        self.file.write(buf)
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
impl Seek for Limited{
    fn seek(&mut self,pos:SeekFrom)->io::Result<u64>{self.file.seek(pos)}
}
fn image(doc:&Document,s:&Settings,edge:u32,budget:usize,ctx:&Work)->Result<egui::ColorImage>{
    let ([w,h],pixels)=output::Preview::mapped(doc,s,edge,budget,ctx,|[r,g,b,a]|{
        C::from_rgba_unmultiplied(r,g,b,a)
    })?;
    Ok(egui::ColorImage{size:[w as usize,h as usize],pixels})
}
fn work(doc:Document,key:Key,budget:usize,ctx:&Work)->Result<Shot>{
    let plan=Plan::new(&doc,key.recipe)?;
    let item=plan.item(&doc,key.index,ctx)?;
    let mut s=item.settings.clone();
    if s.format.layered(){s=Settings::default();}
    let original=if key.pair{
        let q=Settings{source:s.source,paper:s.paper,trim:s.trim,area:s.area,..Default::default()};
        Some(image(&item.doc,&q,key.edge,budget/2,ctx)?)
    }else{None};
    let mut length=None;
    let preview=if key.full&&!item.settings.format.layered(){
        let mut data=Limited{file:Cursor::new(vec![]),cap:budget/6};
        output::write(&mut data,&item.doc,&s,budget/2,ctx)?;
        length=Some(data.file.get_ref().len());
        ctx.checkpoint()?;
        let imported=mousedraw_interchange::from_bytes(data.file.get_ref(),budget/2,ctx)?;
        drop(data);
        image(&imported.doc,&Settings::default(),key.edge,budget/4,ctx)?
    }else{
        image(&item.doc,&s,key.edge,budget*3/4,ctx)?
    };
    Ok(Shot{output:preview,original,size:item.size,name:item.variant,bytes:length})
}
#[derive(Default)]
pub(super) struct Proof{
    key:Option<Key>,
    due:Option<Instant>,
    task:Option<Ticket<Shot>>,
    ready:Option<Ready>,
    error:String,
    zoom:f32,
    shift:Vec2,
    bounds:Option<Rect>,
    fingers:Vec<(u64,Pos2)>,
    pub pair:bool,
    full:bool,
    grid:Option<TextureHandle>,
}
impl Proof{
    #[cfg(test)]
    pub(super) fn ready(&self)->Result<bool>{
        if !self.error.is_empty(){return Err(self.error.clone());}
        Ok(self.task.is_none()&&self.due.is_none()&&self.ready.is_some())
    }
    pub fn pointer(&mut self,p:Pointer,ppp:f32){
        if p.source!=crate::Source::Finger{return;}
        let Some(area)=self.bounds else{return;};
        let ppp=ppp.max(0.1);
        let q=pos2(p.x/ppp,p.y/ppp);
        if p.phase==Phase::Down&&area.contains(q)&&self.fingers.len()<2{
            self.fingers.push((p.id,q));return;
        }
        if p.phase==Phase::Cancel||p.phase==Phase::Leave{self.fingers.clear();return;}
        if p.phase==Phase::Up{self.fingers.retain(|t|t.0!=p.id);return;}
        let Some(index)=self.fingers.iter().position(|t|t.0==p.id)else{return;};
        let previous=self.fingers[index].1;
        self.fingers[index].1=q;
        if self.fingers.len()==2{
            let other=self.fingers[1-index].1;
            let scale=q.distance(other)/previous.distance(other).max(3.);
            let pivot=previous.lerp(other,0.5);
            self.adjust(area,pivot,scale,(q-previous)*0.5);
        }
    }
    fn adjust(&mut self,area:Rect,pivot:Pos2,scale:f32,pan:Vec2){
        let old=self.zoom.max(1.);
        self.zoom=(old*scale).clamp(1.,24.);
        let rel=pivot-area.center();
        let delta=(self.shift-rel)*(self.zoom/old)+rel+pan;
        let limit=area.size()*(self.zoom-1.)*0.5;
        self.shift=delta.clamp(-limit,limit);
    }
    fn failed(&mut self,reason:String){
        // A previous proof may have different settings or dimensions.
        // Release its textures before offering a retry under pressure.
        self.ready=None;
        self.error=reason;
    }
    fn retry(&mut self,ctx:&Context){
        self.key=None;
        ctx.request_repaint();
    }
    fn submit(&mut self,d:&Desk,options:Key,snapshot:Option<(u64,Document)>){
        self.due=None;
        let Some((_,doc))=snapshot else{
            self.failed("校样预览内存不足，请直接导出".into());
            return;
        };
        let result=d.resources.queue().and_then(|pool|{
            let cap=pool.stats().memory_limit.min(if d.android{192*MIB}else{448*MIB});
            pool.submit(Priority::Background,cap,move|ctx|work(doc,options,cap,ctx))
        });
        match result{
            Ok(task)=>self.task=Some(task),
            Err(e)=>self.failed(e),
        }
    }
    fn refresh(&mut self,d:&Desk,ctx:&Context,key:Key){
        if self.key.as_ref()!=Some(&key){
            self.task=None;
            self.key=Some(key);
            self.due=Some(Instant::now()+Duration::from_millis(if self.ready.is_some(){130}else{20}));
            self.error.clear();
        }
        if let Some(result)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;
            match result{
                Err(e)=>self.failed(e),
                Ok(shot)=>{
                    let tex=|img|ctx.load_texture("export-preview",img,TextureOptions::LINEAR);
                    self.ready=Some(Ready{output:tex(shot.output),original:shot.original.map(tex),bytes:shot.bytes,name:shot.name,size:shot.size});
                    self.error.clear();
                }
            }
        }
        if let Some(due)=self.due{
            if let Some(delay)=due.checked_duration_since(Instant::now()){ctx.request_repaint_after(delay);return;}
            let Some(options)=self.key.clone()else{return;};
            self.submit(d,options,d.editor.try_snapshot());
        }
    }
    pub fn show(&mut self,ui:&mut Ui,d:&Desk,recipe:Batch,index:usize,batch:bool){
        self.zoom=self.zoom.max(1.);
        let c=widgets::color(ui);
        let rect=ui.max_rect();
        let top=if rect.width()>330.{40.}else{33.};
        let area=Rect::from_min_max(rect.min+vec2(8.,top),rect.max-vec2(8.,39.));
        self.bounds=Some(area);
        if !area.is_positive(){return;}
        let mut small=ui.new_child(egui::UiBuilder::new().id_salt("proof-options").max_rect(
            Rect::from_min_max(rect.min+vec2(7.,1.),pos2(rect.right()-5.,area.top()))));
        let compare=!batch&&rect.width()>330.;
        let layered=recipe.formats.first().is_some_and(|f|f.layered());
        let mut reset=false;
        small.horizontal_centered(|ui|{
            if compare{
                ui.selectable_value(&mut self.pair,false,"单幅");
                ui.selectable_value(&mut self.pair,true,"双联");
            }
            if !layered&&!batch{
                ui.toggle_value(&mut self.full,if rect.width()>460.{"查看原尺寸与文件大小"}else{"编码校样"});
            }
            if batch{ui.label("输出预览");}
            if self.task.is_some(){ui.spinner();}
            else if self.due.is_none()&&let Some(bytes)=self.ready.as_ref().and_then(|r|r.bytes){ui.small(amount(bytes as u64));}
        });
        let pair=compare&&self.pair;
        let px=if self.full{2048}else{(area.width().max(area.height())*d.ppp).clamp(384.,1120.) as u32};
        let edge=px.min(d.max_texture as u32);
        self.refresh(d,ui.ctx(),Key{recipe,index,pair,full:self.full&&!batch,edge});
        let r=ui.interact(area,ui.id().with("export-view"),Sense::click_and_drag());
        let pivot=r.hover_pos().unwrap_or(area.center());
        if r.hovered(){
            let delta=ui.input_mut(|i|{
                let n=i.raw_scroll_delta.y;i.raw_scroll_delta=Vec2::ZERO;i.smooth_scroll_delta=Vec2::ZERO;n
            });
            if delta!=0.{self.adjust(area,pivot,(delta.clamp(-200.,200.)*0.002).exp(),Vec2::ZERO);}
        }
        if r.dragged()&&self.fingers.len()<2{self.adjust(area,pivot,1.,r.drag_delta());}
        if crate::widgets::double(&r){if self.zoom>1.{reset=true;}else{self.adjust(area,pivot,2.,Vec2::ZERO);}}
        let checker=self.grid.get_or_insert_with(||{
            let pixels=(0..256).flat_map(|i|{
                let n=if (i/128+i%16/8)%2==0{232}else{204};
                [n,n,n,255]
            }).collect::<Vec<_>>();
            let texture=egui::ColorImage::from_rgba_unmultiplied([16,16],&pixels);
            let mut opts=TextureOptions::NEAREST;opts.wrap_mode=egui::TextureWrapMode::Repeat;
            ui.ctx().load_texture("export-checker",texture,opts)
        });
        let tile=|box_:Rect,texture:&TextureHandle,label:&str|{
            let p=ui.painter().with_clip_rect(ui.clip_rect().intersect(box_));
            p.image(checker.id(),box_,Rect::from_min_size(Pos2::ZERO,box_.size()/16.),C::WHITE);
            let tex=texture.size_vec2();
            let fit=(box_.width()/tex.x).min(box_.height()/tex.y);
            let size=tex*(fit*self.zoom);
            let border=(size-box_.size()).max(Vec2::ZERO)*0.5;
            let image=Rect::from_center_size(box_.center()+self.shift.clamp(-border,border),size);
            p.image(texture.id(),image,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
            if pair{
                let title=Rect::from_min_size(box_.min,vec2(56.,24.));
                p.rect_filled(title,0.,C::from_black_alpha(175));
                p.text(title.center(),Align2::CENTER_CENTER,label,FontId::proportional(12.),C::WHITE);
            }
        };
        if let Some(ready)=&self.ready{
            if pair&&let Some(orig)=&ready.original{
                let mut left=area;left.max.x=area.center().x-3.;
                let mut right=area;right.min.x=area.center().x+3.;
                tile(left,orig,"原图");tile(right,&ready.output,"输出");
            }else{tile(area,&ready.output,"");}
        }else{ui.painter().rect_filled(area,2.,c.field);}
        if !self.error.is_empty(){
            let mut notice=ui.new_child(egui::UiBuilder::new().id_salt("proof-error").max_rect(area.shrink(8.)));
            egui::Frame::new().fill(c.sheet).inner_margin(7.).show(&mut notice,|ui|{
                ui.label(&self.error);
                if ui.button("重试").clicked(){self.retry(ui.ctx());}
            });
        }
        let mut bottom=ui.new_child(egui::UiBuilder::new().id_salt("proof-footer")
            .max_rect(Rect::from_min_max(pos2(rect.left()+8.,area.bottom()+3.),rect.max)));
        bottom.horizontal_centered(|ui|{
            if ui.small_button("−").clicked(){self.adjust(area,area.center(),0.8,Vec2::ZERO);}
            if ui.button(format!("{:.0}%",self.zoom*100.)).clicked(){reset=true;}
            if ui.small_button("＋").clicked(){self.adjust(area,area.center(),1.25,Vec2::ZERO);}
            if let Some(ready)=&self.ready{
                let desc=if batch{ready.name.clone()}else{format!("{} × {} px",ready.size[0],ready.size[1])};
                ui.add(egui::Label::new(RichText::new(desc).color(c.sub).size(12.)).truncate());
            }
        });
        if reset{self.zoom=1.;self.shift=Vec2::ZERO;}
    }
}
