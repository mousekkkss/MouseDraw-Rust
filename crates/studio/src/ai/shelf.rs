//! The history lists cheap headers. Full pixels and original selection
//! coverage are read on demand and checked before an explicit paste.
use super::*;
use generation::history::{Library,Entry,Record};
use previews::Media;
use jobs::{Target,Product,Jobs};

const PAGE:usize=48;
enum Read{List(Vec<Entry>,bool),Item(Box<Record>),Deleted(String)}
#[derive(Default)]
pub(super) struct Shelf{
    entries:Vec<Entry>,loaded:bool,more:bool,
    current:Option<Box<Record>>,
    job:Option<Ticket<Read>>,
    filter:String,
}
impl Shelf{
    fn start(&mut self,d:&Desk,append:bool)->Result<()>{
        if self.job.is_some(){return Ok(());}
        let store=Library::new(&d.data);
        let before=if append{self.entries.last().map(|e|e.id.clone())}else{None};
        self.job=Some(d.resources.queue()?.submit(Priority::Background,4*MIB,move|ctx|{
            Ok(Read::List(store.page(before.as_deref(),PAGE,ctx)?,append))
        })?);
        self.loaded=true;Ok(())
    }
    fn read(&mut self,d:&Desk,id:String)->Result<()>{
        let max=work_limit(d);
        let store=Library::new(&d.data);
        self.job=Some(d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|{
            Ok(Read::Item(Box::new(store.get(&id,max,ctx)?)))
        })?);
        Ok(())
    }
    pub fn remove(&mut self,d:&Desk,id:String)->Result<()>{
        if self.job.is_some(){return Err("请等待历史读取完成".into());}
        let store=Library::new(&d.data);
        self.job=Some(d.resources.queue()?.submit(Priority::Interactive,MIB,move|ctx|{
            ctx.checkpoint()?;store.delete(&id)?;Ok(Read::Deleted(id))
        })?);Ok(())
    }
    fn extend(&mut self,batch:Vec<Entry>){
        self.entries.extend(batch);
        self.entries.sort_by(|a,b|b.id.cmp(&a.id));
        self.entries.dedup_by(|a,b|a.id==b.id);
    }
    pub fn tick(&mut self,_d:&Desk,jobs:&mut Jobs,info:&mut String,error:&mut String)->Result<()>{
        if let Some(out)=self.job.as_mut().and_then(Ticket::try_take){
            self.job=None;
            match out{
                Ok(Read::List(batch,append))=>{
                    self.more=batch.len()==PAGE;
                    if !append{self.entries.clear();}
                    self.extend(batch);
                }
                Ok(Read::Item(item))=>self.current=Some(item),
                Ok(Read::Deleted(id))=>{
                    self.entries.retain(|e|e.id!=id);
                    if self.current.as_ref().is_some_and(|r|r.entry.id==id){self.current=None;}
                    *info="已删除这条本机生成记录".into();
                }
                Err(e)=>*error=e,
            }
        }
        if !jobs.records.is_empty(){self.extend(std::mem::take(&mut jobs.records));}
        Ok(())
    }
}
impl Room{
    pub(super) fn inherit(&mut self,b:&mut Book,mut p:Params,now:f64){
        p.text_box_id.clear();
        if self.full{
            b.remember();
            if p.mode!=Mode::Text{p.mode=Mode::Refine;}
            b.board_params=p;
            b.touch(now);
        }else{b.params=p;}
        self.page=Page::Generate;self.subpage=0;
        self.info="已继承生成参数，请重新核对来源和参考图".into();
    }
    pub(super) fn history(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        if !self.gallery.loaded{
            let res=self.gallery.start(d,false);
            if res.is_err(){self.gallery.loaded=true;self.tell(res);}
        }
        let busy=self.gallery.job.is_some();
        ui.horizontal(|ui|{
            ui.strong("本机生成历史");
            if busy{ui.spinner();}
            if ui.add_enabled(!busy,egui::Button::new("刷新")).clicked(){let res=self.gallery.start(d,false);self.tell(res);}
            if self.gallery.current.is_some()&&ui.button("返回列表").clicked(){self.gallery.current=None;}
        });
        if let Some(item)=&self.gallery.current{
            let mut param=None;
            let mut paste=None;
            let mut save=false;
            let mut add=false;
            let picture=item.picture.clone();
            let w=ui.available_width();
            let (rect,r)=ui.allocate_exact_size(vec2(w,w.min(290.)),egui::Sense::click());
            self.images.draw(d,ui,rect,Media::Data(picture.clone()));
            if r.clicked(){self.preview=Some((item.entry.label.clone(),picture.clone()));}
            let p=&item.plan;
            ui.strong(format!("{} · {}×{}",item.entry.model,item.entry.dimensions[0],item.entry.dimensions[1]));
            small(ui,format!("{} · 种子 {} · {:.1} 秒",item.entry.mode.name(),p.seed,item.entry.elapsed_ms as f32*0.001));
            ui.label(&p.params.prompt);
            if !p.params.negative.is_empty(){small(ui,&p.params.negative);}
            ui.horizontal_wrapped(|ui|{
                if ui.button("继承参数").clicked(){let mut v=p.params.clone();v.seed=p.seed.to_string();param=Some(v);}
                if ui.button("另存图片").clicked(){save=true;}
                if ui.button("删除").clicked(){self.confirm_remove=Some(item.entry.id.clone());}
            });
            ui.add_enabled_ui(!self.jobs.busy()&&self.jobs.product.is_none(),|ui|{
                ui.horizontal_wrapped(|ui|{
                    if self.full&&b.frame(true).is_some()&&ui.button("加入当前框").clicked(){add=true;}
                    if p.canvas==d.editor.doc().dimensions()&&p.area.is_some()&&ui.button("按原位置置入").clicked(){paste=Some(false);}
                    if ui.button("作为整图置入").clicked(){paste=Some(true);}
                });
            });
            if let Some(detach)=paste{
                let product=Product{target:Target::new(d,b,false),plan:p.clone(),images:vec![picture.clone()],coverage:item.coverage.clone(),
                    elapsed:item.entry.elapsed_ms,entries:vec![item.entry.clone()],issue:String::new()};
                self.jobs.product=Some(product);
                let res=self.jobs.begin_layer(d,true,detach);
                if res.is_err(){self.jobs.product=None;}
                self.tell(res);
            }else if add{
                let result=(||{
                    let f=b.frame(true).ok_or("请选择精修框")?;
                    let area=mousedraw_refine::fit::crop_bounds(f,b.board()?.size)?;
                    let mut next=f.clone();
                    let mut c=Candidate::new(picture,area);
                    c.source="history".into();
                    c.params=p.params.value()?;
                    c.params["seed"]=p.seed.into();
                    next.push(c)?;
                    b.remember();*b.frame_mut(true).unwrap()=next;
                    b.touch(d.now);b.invalidate();
                    Ok(())
                })();
                if result.is_ok(){self.page=Page::Boxes;}
                self.tell(result);
            }else if save{
                let r=self.files.save(d,b,self.full,files::Out::Picture(picture));self.tell(r);
            }else if let Some(param)=param{self.inherit(b,param,d.now);}
            return;
        }
        ui.add(egui::TextEdit::singleline(&mut self.gallery.filter).hint_text("搜索已读记录、模型或种子").desired_width(f32::INFINITY).char_limit(120));
        let query=self.gallery.filter.trim().to_lowercase();
        let mut click=None;
        let mut count=0;
        for e in &self.gallery.entries{
            if !query.is_empty()&&!e.label.to_lowercase().contains(&query)&&!e.model.to_lowercase().contains(&query)&&!e.seed.to_string().contains(&query){continue;}
            count+=1;
            let (rect,r)=ui.allocate_exact_size(vec2(ui.available_width(),72.),egui::Sense::click());
            if !ui.is_rect_visible(rect){continue;}
            ui.painter().rect_filled(rect,6,if r.hovered(){HIGHLIGHT}else{CARD});
            let pic=Rect::from_min_size(rect.min+vec2(5.,5.),Vec2::splat(62.));
            self.images.draw(d,ui,pic,Media::History(e.id.clone()));
            let painter=ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            for (i,label)in [e.label.clone(),format!("{} · {} × {}",e.mode.name(),e.dimensions[0],e.dimensions[1]),format!("种子 {} · {:.1} 秒",e.seed,e.elapsed_ms as f32*0.001)].into_iter().enumerate(){
                painter.text(rect.min+vec2(76.,16.+i as f32*20.),egui::Align2::LEFT_CENTER,label,egui::FontId::proportional(if i==0{13.}else{12.}),if i==0{Color32::WHITE}else{MUTED});
            }
            if r.clicked(){click=Some(e.id.clone());}
        }
        if let Some(id)=click{let res=self.gallery.read(d,id);self.tell(res);}
        if count==0&&!busy{small(ui,"没有匹配的本机生成记录");}
        if self.gallery.more&&!busy&&ui.button("读取更早的记录").clicked(){
            let res=self.gallery.start(d,true);self.tell(res);
        }
    }
}
