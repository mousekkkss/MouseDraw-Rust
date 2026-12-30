//! Edits live in the candidate's own coordinate space. Only a new candidate
//! or a matched protection mask and image are committed back to the board.
use super::*;
use crate::{gesture::Gesture,widgets::icon};
use fusion::{Mixer,Pen};
use mousedraw_refine::Mask;

enum Write{Candidate(Candidate),Guard(Option<(Mask,Mask)>)}
struct Active{
    key:u64,serial:u64,frame:Frame,
    source:usize,
    mix:Mixer,guard:bool,
    view:View,
    capture:Option<(Source,u64,Pos2,bool)>,
    fingers:Gesture,
    cursor:Option<Pos2>,
    pan:bool,peek:bool,
    display:Surface,
}
#[derive(Default)]
pub(super) struct Mix{
    opening:Option<Ticket<Active>>,
    switch:Option<(usize,Ticket<Plane>)>,
    active:Option<Active>,
    saving:Option<Ticket<Write>>,
    pen:Pen,discard:bool,
    error:String,
}
// A single dirty rectangle is batched per frame. Large initial uploads,
// undo and zoomed-out repaints are generated away from the UI thread.
#[derive(Default)]
struct Surface{
    texture:Option<egui::TextureHandle>,
    dirty:Option<Area>,
    pending:Option<Ticket<Upload>>,
}
struct Upload{at:[usize;2],data:egui::ColorImage}
fn union(a:Option<Area>,b:Area)->Area{
    let Some([x,y,w,h])=a else{return b;};
    let l=x.min(b[0]);let t=y.min(b[1]);
    [l,t,(x+w).max(b[0]+b[2])-l,(y+h).max(b[1]+b[3])-t]
}
fn patch(m:&Mixer,guard:bool,peek:bool,a:Area,size:[usize;2],work:Option<&Work>)->Result<Upload>{
    let [x,y,w,h]=m.plane().area;
    let [tw,th]=size;
    let left=((a[0]-x).max(0)as usize*tw/w as usize).min(tw);
    let top=((a[1]-y).max(0)as usize*th/h as usize).min(th);
    let right=(((a[0]+a[2]-x).max(0)as usize*tw).div_ceil(w as usize)).min(tw);
    let bottom=(((a[1]+a[3]-y).max(0)as usize*th).div_ceil(h as usize)).min(th);
    if right<=left||bottom<=top{return Err("混合笔迹范围无效".into());}
    let mut data=egui::ColorImage::filled([right-left,bottom-top],Color32::TRANSPARENT);
    for j in top..bottom{
        if j%16==0&&let Some(ctx)=work{ctx.checkpoint()?;}
        let py=y+(((2*j+1)*h as usize)/(2*th))as i32;
        for i in left..right{
            let px=x+(((2*i+1)*w as usize)/(2*tw))as i32;
            let mut c=if peek{m.source().sample(px,py)}else{m.plane().sample(px,py)};
            if guard&&!peek{
                let base=m.base().sample(px,py);
                let alpha=c[3]as u32*3/5;
                for k in 0..3{c[k]=((c[k]as u32*alpha+base[k]as u32*(65535-alpha)+32767)/65535)as u16;}
                c[3]=base[3].max(alpha as u16);
            }
            let [r,g,b,a]=mousedraw_canvas::rgba8(c);
            data[(i-left,j-top)]=Color32::from_rgba_unmultiplied(r,g,b,a);
        }
    }
    Ok(Upload{at:[left,top],data})
}
impl Surface{
    fn put(&mut self,ctx:&Context,u:Upload){
        if let Some(t)=&mut self.texture{t.set_partial(u.at,u.data,egui::TextureOptions::LINEAR);}
        else{self.texture=Some(ctx.load_texture("candidate-edit",u.data,egui::TextureOptions::LINEAR));}
    }
    fn sync(&mut self,d:&Desk,m:&Mixer,guard:bool,peek:bool)->Result<()>{
        if let Some(job)=&mut self.pending&&let Some(out)=job.try_take(){
            self.pending=None;
            self.put(&d.context,out?);
        }
        if self.pending.is_some(){return Ok(());}
        let [w,h]=m.size().map(|x|x as usize);
        let limit=d.max_texture.min(if d.android||d.low_memory(){1536}else{3072}).max(1);
        let size=[(w*limit/w.max(h)).min(w).max(1),(h*limit/w.max(h)).min(h).max(1)];
        if self.texture.as_ref().is_some_and(|t|t.size()!=size){self.texture=None;}
        let region=if self.texture.is_none(){self.dirty=None;m.plane().area}
            else if let Some(a)=self.dirty.take(){a}else{return Ok(());};
        if region[2]*region[3]<=72_000&&self.texture.is_some(){
            self.put(&d.context,patch(m,guard,peek,region,size,None)?);
        }else{
            let src=m.clone();
            self.pending=Some(d.resources.queue()?.submit(Priority::Interactive,size[0]*size[1]*4,move|ctx|
                patch(&src,guard,peek,region,size,Some(ctx)))?);
        }
        Ok(())
    }
}

fn decode(c:&Candidate,max:usize,ctx:&Work)->Result<Plane>{Plane::decode(&c.data,c.area,max,ctx)}
impl Mix{
    #[cfg(test)]
    pub fn present(&self)->bool{self.active.as_ref().is_some_and(|a|a.display.texture.is_some())}
    pub fn open(&self)->bool{self.opening.is_some()||self.active.is_some()}
    pub fn busy(&self)->bool{self.opening.is_some()||self.saving.is_some()||self.switch.is_some()}
    pub fn reset_graphics(&mut self){if let Some(a)=&mut self.active{a.display=Surface::default();}}
    pub fn begin(&mut self,d:&Desk,b:&Book,guard:bool,base:Option<Plane>)->Result<()>{
        if self.open(){return Err("请先完成当前混合".into());}
        let board=b.board()?.clone();
        let frame=b.frame(true).ok_or("请先选择精修框")?.clone();
        let current=frame.current().cloned();
        let id=current.as_ref().map(|v|v.id.as_str());
        let source=frame.candidates.iter().rposition(|c|Some(c.id.as_str())!=id).map_or(0,|i|i+1);
        let area=if let Some(c)=&current{c.area}else{mousedraw_refine::fit::crop_bounds(&frame,board.size)?};
        if !guard&&frame.candidates.is_empty(){return Err("请先生成或导入候选".into());}
        let serial=b.serial;let key=b.key;let depth=d.editor.doc().depth;
        let max=work_limit(d);
        self.error.clear();self.discard=false;
        self.opening=Some(d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|{
            let original=|ctx:&Work|->Result<Plane>{
                let sheet=match &base{Some(p)if p.size()==board.size=>p.clone(),_=>fusion::base_plane(&board,max,ctx)?};
                sheet.crop(area,max.saturating_sub(sheet.bytes()),ctx)
            };
            let dest=if let Some(c)=&current{decode(c,max,ctx)?}else{original(ctx)?};
            let available=max.saturating_sub(dest.bytes());
            let mix=if guard{
                Mixer::protect(dest,frame.lock_area.as_ref(),depth,available,ctx)?
            }else{
                let src=if source==0{original(ctx)?}else{decode(&frame.candidates[source-1],available,ctx)?};
                let room=available.saturating_sub(src.bytes());
                Mixer::new(dest,src,depth,room)?
            };
            Ok(Active{key,serial,frame,source,guard,view:View::new(mix.size()),mix,capture:None,
                fingers:Gesture::default(),cursor:None,pan:false,peek:false,display:Surface::default()})
        })?);
        Ok(())
    }
    pub fn interrupt(&mut self){
        if let Some(a)=&mut self.active{
            a.capture=None;a.cursor=None;a.fingers=Gesture::default();
            if a.mix.active(){a.mix.cancel();a.refresh();}
            if a.peek{a.peek=false;a.refresh();}
        }
    }
    pub fn back(&mut self){
        if self.saving.is_some(){return;}
        if self.discard{self.discard=false;return;}
        if self.active.as_ref().is_some_and(|a|a.mix.active()){self.interrupt();return;}
        if self.active.as_ref().is_some_and(|a|a.mix.changed()){self.discard=true;return;}
        self.close();
    }
    fn close(&mut self){let pen=self.pen;*self=Self{pen,..Self::default()};}
    pub fn step(&mut self,redo:bool){
        if self.busy()||self.discard{return;}
        if let Some(a)=&mut self.active{
            let changed=if redo{a.mix.redo()}else{a.mix.undo()};
            if changed{a.refresh();}
        }
    }
    pub fn scroll(&mut self,at:Pos2,factor:f32)->bool{
        if self.discard{return false;}
        if let Some(a)=&mut self.active&&a.view.rect.contains(at)&&a.capture.is_none(){
            a.view.gesture(at,at,factor,0.);return true;
        }
        false
    }
    pub fn pointer(&mut self,d:&Desk,p:Pointer,pt:Pos2)->bool{
        if self.discard||self.busy(){return false;}
        let Some(a)=&mut self.active else{return false;};
        if !pt.is_finite(){self.interrupt();return true;}
        let inside=a.view.rect.contains(pt);
        if p.source==Source::Finger{
            if a.capture.is_some(){return true;}
            if !inside&&!a.fingers.contains(p.id){return false;}
            if p.phase==Phase::Down||a.fingers.contains(p.id){
                let _=a.fingers.process(p,pt,&mut a.view,false);
                return true;
            }
            return false;
        }
        a.cursor=(inside&&!matches!(p.phase,Phase::Leave|Phase::Cancel)).then_some(pt);
        if a.fingers.active(){return true;}
        if a.capture.is_none(){
            if !inside||p.phase!=Phase::Down{return false;}
            if d.context.memory(|m|m.any_popup_open()){return false;}
            let pan=a.pan||p.buttons&6!=0;
            if !pan{
                let mut pen=self.pen;
                if p.source==Source::Eraser{pen.erase=true;}
                if let Err(e)=a.mix.begin(pen){self.error=e;return true;}
            }
            a.capture=Some((p.source,p.id,pt,pan));
        }
        let Some((source,id,prev,pan))=a.capture else{return false;};
        if (source,id)!=(p.source,p.id){return true;}
        if p.phase==Phase::Cancel{self.interrupt();return true;}
        if pan{a.view.gesture(prev,pt,1.,0.);}
        else if matches!(p.phase,Phase::Down|Phase::Move)||p.phase==Phase::Up&&prev!=pt&&(p.pressure>0.||p.source==Source::Mouse){
            let local=a.view.document(pt);
            let [x,y,_,_]=a.mix.plane().area;
            let pressure=if matches!(p.source,Source::Pen|Source::Eraser){p.pressure}else{0.};
            match a.mix.point(local.x+x as f32,local.y+y as f32,pressure){
                Ok(Some(area))=>a.display.dirty=Some(union(a.display.dirty,area)),
                Ok(None)=>{},
                Err(e)=>{a.capture=None;a.refresh();self.error=e;return true;}
            }
        }
        if p.phase==Phase::Up{
            if a.mix.active(){a.mix.end();}
            a.capture=None;
        }else{a.capture=Some((source,id,pt,pan));}
        true
    }
    fn save(&mut self,d:&Desk)->Result<()>{
        let Some(a)=&self.active else{return Ok(());};
        let mix=a.mix.clone();let guard=a.guard;
        let template=a.frame.current().cloned();
        let room=work_limit(d);
        self.saving=Some(d.resources.queue()?.submit(Priority::Interactive,room,move|ctx|{
            if guard{Ok(Write::Guard(mix.protection(true,room,ctx)?))}
            else{Ok(Write::Candidate(mix.candidate(template.as_ref(),room,ctx)?))}
        })?);
        Ok(())
    }
    fn change_source(&mut self,d:&Desk,b:&Book,n:usize)->Result<()>{
        let Some(a)=&self.active else{return Ok(());};
        let sheet=b.board()?.clone();
        let c=n.checked_sub(1).and_then(|i|a.frame.candidates.get(i).cloned());
        let area=a.mix.plane().area;
        let budget=work_limit(d);
        self.switch=Some((n,d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            if let Some(c)=c{decode(&c,budget,ctx)}
            else{let plane=fusion::base_plane(&sheet,budget,ctx)?;plane.crop(area,budget.saturating_sub(plane.bytes()),ctx)}
        })?));
        Ok(())
    }
    pub fn tick(&mut self,d:&Desk,b:&mut Book)->Result<()>{
        if let Some(t)=&mut self.opening&&let Some(out)=t.try_take(){self.opening=None;self.active=Some(out?);}
        let Some(a)=&mut self.active else{return Ok(());};
        if let Some((_,t))=&mut self.switch&&let Some(out)=t.try_take(){
            let (n,_)=self.switch.take().unwrap();
            match out.and_then(|src|a.mix.set_source(src)){Ok(())=>{a.source=n;a.refresh();},Err(e)=>self.error=e}
        }
        if let Some(task)=&mut self.saving&&let Some(out)=task.try_take(){
            self.saving=None;
            if a.key!=b.key||a.serial!=b.serial||b.frame(true).is_none_or(|f|f.id!=a.frame.id){
                self.error="精修框已变化，保留画笔草稿".into();return Ok(());
            }
            let mut next=a.frame.clone();
            let r=out.and_then(|op|match op{
                Write::Guard(pair)=>{(next.lock_area,next.lock_image)=pair.map_or((None,None),|(mask,image)|(Some(mask),Some(image)));Ok(())}
                Write::Candidate(c)=>next.push(c),
            });
            if let Err(e)=r{self.error=e;return Ok(());}
            b.remember();
            *b.frame_mut(true).unwrap()=next;
            b.touch(d.now);b.invalidate();self.close();
        }
        Ok(())
    }
}
impl Active{
    fn refresh(&mut self){self.display.dirty=Some(self.mix.plane().area);}
}

impl Mix{
    pub fn ui(&mut self,d:&Desk,b:&Book,ctx:&Context){
        if !self.open(){return;}
        let busy=self.busy();
        let mut cancel=false;
        let mut save=false;
        let mut selected=None;
        let mut step=None;
        let area=ctx.screen_rect().size();
        let width=(area.x-24.).clamp(224.,1120.);
        let height=(area.y-34.).clamp(198.,846.);
        let narrow=width<700.;
        let style=egui::Frame::new().inner_margin(0).fill(PANEL).stroke(Stroke::new(1.,EDGE)).corner_radius(7);
        egui::Modal::new("candidate-mixer".into()).frame(style).show(ctx,|ui|{
            ui.set_width(width);
            let Some(a)=self.active.as_mut()else{
                ui.horizontal(|ui|{ui.spinner();ui.label("正在准备混合底稿");cancel=ui.button("取消").clicked();});return;
            };
            let guard=a.guard;
            let name=if guard{"绘制保护区域"}else{"候选混合画笔"};
            let [w,h]=a.mix.size();
            let top=height.min(710.)*0.065;
            let top=top.clamp(32.,51.);
            ui.spacing_mut().item_spacing.y=0.;
            inset(ui,top,|ui|{
                ui.label(RichText::new(name).strong().size(16.));
                ui.colored_label(MUTED,format!("{w} × {h}"));
                if busy{ui.spinner();}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{cancel=icon(ui,Icon::X,"关闭",false,28.).clicked();});
            });
            let edit=!busy&&a.capture.is_none()&&!self.discard;
            let mut peek=false;
            egui::Frame::new().fill(HIGHLIGHT).show(ui,|ui|{
                ui.set_width(width);
                egui::ScrollArea::horizontal().id_salt("candidate-pens").show(ui,|ui|{
                    inset(ui,top,|ui|{
                        ui.add_enabled_ui(edit,|ui|{
                            if !guard{
                                let label=|n:usize|if n==0{"原图".to_owned()}else{format!("V{n}")};
                                let base=a.frame.current().and_then(|c|a.frame.candidates.iter().position(|k|k.id==c.id)).map_or(0,|i|i+1);
                                ui.strong(format!("底稿 {}",label(base)));
                                egui::ComboBox::from_id_salt("mix-input").width(100.).selected_text(format!("来源 · {}",label(a.source))).show_ui(ui,|ui|{
                                    for i in 0..=a.frame.candidates.len(){
                                        if i!=base&&ui.selectable_label(i==a.source,label(i)).clicked(){selected=Some(i);}
                                    }
                                });
                            }
                            peek=ui.button("按住预览").is_pointer_button_down_on();
                            if icon(ui,Icon::Brush,"画笔",!self.pen.erase&&!a.pan,31.).clicked(){a.pan=false;self.pen.erase=false;}
                            if icon(ui,Icon::Eraser,"橡皮擦",self.pen.erase&&!a.pan,31.).clicked(){a.pan=false;self.pen.erase=true;}
                            if icon(ui,Icon::Move,"平移",a.pan,31.).clicked(){a.pan=!a.pan;}
                            if ui.add_enabled_ui(a.mix.can_undo(),|ui|icon(ui,Icon::Undo2,"撤销",false,30.).clicked()).inner{step=Some(false);}
                            if ui.add_enabled_ui(a.mix.can_redo(),|ui|icon(ui,Icon::Redo2,"重做",false,30.).clicked()).inner{step=Some(true);}
                            if icon(ui,Icon::Maximize,"适合窗口",false,30.).clicked(){a.view.fit();}
                            ui.checkbox(&mut self.pen.pressure,"笔压");
                        });
                    });
                });
            });
            if a.peek!=peek{a.peek=peek;a.refresh();}
            let knobs=if narrow{83.}else{46.};
            let action=top.max(43.);
            let body=(height-top*2.-knobs-action-12.).max(54.);
            let (r,_)=ui.allocate_exact_size(vec2(width,body),egui::Sense::hover());
            ui.painter().rect_filled(r,0,BACK);
            a.view.layout(r.shrink(4.));
            if let Err(e)=a.display.sync(d,&a.mix,a.guard,a.peek){self.error=e;}
            if let Some(t)=&a.display.texture{
                previews::paint(ui,t.id(),&a.view,[0,0,w as i32,h as i32]);
            }else{
                ui.painter().text(r.center(),egui::Align2::CENTER_CENTER,"正在准备画面",egui::FontId::proportional(14.),MUTED);
            }
            if let Some(point)=a.cursor&&r.contains(point)&&!a.pan{
                let radius=a.view.zoom*self.pen.size*0.5;
                for (line,c) in [(2.5,Color32::from_black_alpha(120)),(1.,Color32::WHITE)]{
                    ui.painter().with_clip_rect(a.view.rect).circle_stroke(point,radius,Stroke::new(line,c));
                }
            }
            egui::Frame::new().fill(HIGHLIGHT).show(ui,|ui|{
                ui.set_width(width);
                let slider=|ui:&mut Ui,title:&str,v:&mut f32,span:std::ops::RangeInclusive<f32>,unit:&str|{
                    ui.label(title);
                    if unit=="%"{
                        let mut pct=*v*100.;
                        if ui.add(egui::Slider::new(&mut pct,span).suffix(unit).fixed_decimals(0)).changed(){*v=pct/100.;}
                    }else{ui.add(egui::Slider::new(v,span).suffix(unit).fixed_decimals(0));}
                };
                if narrow{
                    for i in 0..3{inset(ui,knobs/3.,|ui|{
                        ui.spacing_mut().slider_width=(width-156.).max(68.);
                        match i{
                            0=>slider(ui,"大小　　",&mut self.pen.size,1.0..=384.," px"),
                            1=>slider(ui,"硬度　　",&mut self.pen.hardness,0.0..=100.,"%"),
                            _=>slider(ui,"不透明度",&mut self.pen.opacity,0.0..=100.,"%"),
                        }
                    });}
                }else{inset(ui,knobs,|ui|{
                    ui.spacing_mut().slider_width=(width/3.-157.).max(52.);
                    slider(ui,"大小",&mut self.pen.size,1.0..=384.," px");
                    slider(ui,"硬度",&mut self.pen.hardness,0.0..=100.,"%");
                    slider(ui,"不透明度",&mut self.pen.opacity,0.0..=100.,"%");
                });}
            });
            inset(ui,action,|ui|{
                if !self.error.is_empty(){ui.colored_label(ERROR,&self.error);}
                else if !narrow{
                    ui.colored_label(MUTED,if guard{"红色区域将保留当前底稿。擦除可解除保护。"}else{"从所选版本刷入，橡皮擦恢复底稿。原版本保留。"});
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    save=primary(ui,if guard{"保存保护区域"}else{"保存为新候选"},edit&&a.mix.changed()).clicked();
                    if ui.button("取消").clicked(){cancel=true;}
                    if edit&&ui.button("清空").clicked(){
                        match a.mix.clear(){Ok(true)=>a.refresh(),Err(e)=>self.error=e,_=>{}}
                    }
                });
            });
        });
        if cancel{self.back();}
        else if save{if let Err(e)=self.save(d){self.error=e;}}
        else if let Some(n)=selected{if let Err(e)=self.change_source(d,b,n){self.error=e;}}
        else if let Some(redo)=step{self.step(redo);}
        if self.discard{
            egui::Modal::new("discard-candidate".into()).show(ctx,|ui|{
                ui.heading("放弃本次编辑吗？");
                ui.label("原始候选会保留，未保存的笔迹会丢失。");
                ui.horizontal(|ui|{
                    if ui.button("继续编辑").clicked(){self.discard=false;}
                    if ui.button("放弃编辑").clicked(){self.close();}
                });
            });
        }
    }
}
