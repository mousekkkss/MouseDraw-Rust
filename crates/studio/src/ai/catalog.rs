//! A picker holds only opaque identifiers from the connected service.
//! Searching large catalogs and fetching preview images are separate tasks.
use super::*;
use super::controls::{choices,slider};
use previews::Media;
#[derive(Default)]
pub(super) struct Picker{
    kind:&'static str,
    active:bool,
    query:String,
    compatible:bool,
    newest:bool,
    stamp:Option<(u64,String,String,bool,bool)>,
    flow:String,
    results:Vec<usize>,
    pending:Option<Ticket<Vec<usize>>>,
    error:String,
    detail:Option<usize>,
}
fn title(kind:&str)->&'static str{match kind{"model"=>"模型","vae"=>"VAE","clip"=>"文本编码器",_=>"LoRA"}}
fn label(e:&rat::Entry)->&str{
    if !e.alias.is_empty(){&e.alias}else if !e.name.is_empty(){&e.name}else{&e.id}
}
impl Picker{
    pub fn open(&self)->bool{self.active}
    pub fn close(&mut self){*self=Self::default();}
    fn show(&mut self,kind:&'static str,flow:&str){
        *self=Self{kind,flow:flow.into(),active:true,compatible:true,..Self::default()};
    }
    pub fn tick(&mut self,d:&Desk,s:&service::Services){
        if !self.open(){return;}
        let Some(c)=s.catalog.clone()else{self.close();return;};
        let key=(s.version,self.flow.clone(),self.query.trim().to_lowercase(),self.compatible,self.newest);
        if self.stamp.as_ref()!=Some(&key){
            self.pending=None;self.detail=None;
            self.stamp=Some(key.clone());self.results.clear();
            let (_,flow,query,compat,recent)=key;
            let kind=self.kind;
            self.error.clear();
            let start=d.resources.queue().and_then(|queue|queue.submit(Priority::Background,4*MIB,move|ctx|{
                let mut list=Vec::new();
                for (i,e)in c.items.iter().enumerate(){
                    if i%100==0{ctx.checkpoint()?;}
                    if e.kind!=kind||compat&&!rat::compatible(&flow,e){continue;}
                    if !query.is_empty()&&![&e.name,&e.alias,&e.id,&e.author,&e.family,&e.base,&e.model_name].into_iter()
                        .chain(e.words.iter()).any(|s|s.to_lowercase().contains(&query)){continue;}
                    list.push(i);
                }
                if recent{list.sort_by_key(|&i|std::cmp::Reverse(c.items[i].added));}
                else{list.sort_by(|&a,&b|label(&c.items[a]).cmp(label(&c.items[b])));}
                Ok(list)
            }));
            match start{Ok(t)=>self.pending=Some(t),Err(e)=>self.error=e}
        }
        if let Some(out)=self.pending.as_mut().and_then(Ticket::try_take){
            self.pending=None;
            match out{Ok(list)=>self.results=list,Err(e)=>self.error=e}
        }
    }
}
pub(super) fn advanced(ui:&mut Ui,p:&mut rat::Settings){
    slider(ui,"步数",&mut p.steps,1..=100);
    slider(ui,"引导强度",&mut p.cfg,0.0..=30.);
    choices(ui,"采样器",&mut p.sampler,&rat::SAMPLERS.iter().map(|&s|(s,s)).collect::<Vec<_>>());
    choices(ui,"调度器",&mut p.scheduler,&rat::SCHEDULERS.iter().map(|&s|(s,s)).collect::<Vec<_>>());
    let cost=p.estimate();
    small(ui,format!("{} 次采样 · 合计 {} 步 · 最多 {} 张",cost.samples,cost.steps,cost.max_images));
    if !cost.warning.is_empty(){small(ui,cost.warning);}
}

fn assign(config:&mut rat::Settings,e:&rat::Entry)->Result<()>{
    if !rat::compatible(&config.flow,e){return Err("所选资源与工作流不兼容".into());}
    let mut next=config.clone();
    match e.kind.as_str(){
        "model"=>next.model=e.id.clone(),"vae"=>next.vae=e.id.clone(),"clip"=>next.clip=e.id.clone(),
        "lora"=>{
            if let Some(l)=next.loras.iter_mut().find(|l|l.id.eq_ignore_ascii_case(&e.id)){l.enabled=true;}
            else{next.loras.push(rat::Lora{id:e.id.clone(),..Default::default()});}
        }
        _=>return Err("不支持此资源类型".into())
    }
    next.check()?;
    *config=next;Ok(())
}
impl Room{
    pub(super) fn rat_controls(&mut self,_d:&Desk,ui:&mut Ui,p:&mut rat::Settings){
        let catalog=self.services.catalog.as_deref();
        let flow=rat::flow(&p.flow);
        egui::ComboBox::from_id_salt("rat-flow").width(ui.available_width()).selected_text(flow.map_or("选择工作流",|f|f.name)).show_ui(ui,|ui|{
            for f in rat::FLOWS{
                let on=catalog.is_none_or(|c|c.template(f.id).is_some());
                if ui.add_enabled_ui(on,|ui|ui.selectable_label(p.flow==f.id,f.name).on_hover_text(f.hint).clicked()).inner&&p.flow!=f.id{
                    self.rat_previous=Some(p.clone());*p=rat::Settings::for_flow(f.id);
                }
            }
        });
        if let Some(f)=rat::flow(&p.flow){
            small(ui,f.hint);
            if f.ip||f.sheet||f.requires{
                ui.checkbox(&mut p.use_refs,"使用参考图");
                if p.use_refs{slider(ui,"参考权重",&mut p.ref_weight,0.0..=2.0);}
            }
        }
        if let Some(old)=&self.rat_previous&&old.flow!=p.flow&&ui.small_button("还原上一工作流").clicked(){
            self.rat_previous=Some(std::mem::replace(p,old.clone()));
        }
        let Some(c)=catalog else{
            if ui.button("连接并读取本机目录").clicked(){self.services.dialog=true;}
            return;
        };
        let Some(t)=c.template(&p.flow)else{ui.colored_label(ERROR,"服务端没有这套工作流");return;};
        for (kind,value,default)in [("model",&mut p.model,&t.model),("clip",&mut p.clip,&t.clip),("vae",&mut p.vae,&t.vae)]{
            if kind!="model"&&default.is_empty()&&value.is_empty(){continue;}
            let name=if value.is_empty(){default.as_str()}else{value.as_str()};
            ui.horizontal(|ui|{
                let text=format!("{}   {}",title(kind),name);
                if ui.add_sized([(ui.available_width()-46.).max(40.),30.],egui::Button::new(&text).truncate()).on_hover_text(&text).clicked(){
                    self.catalog.show(kind,&p.flow);
                }
                if ui.small_button("默认").clicked(){value.clear();}
            });
        }
        let mut remove=None;
        let wide=rat::flow(&p.flow).is_some_and(|f|f.group=="qwen");
        for (i,m)in p.loras.iter_mut().enumerate(){
            ui.push_id(i,|ui|{
                ui.horizontal(|ui|{ui.checkbox(&mut m.enabled,format!("LoRA {}",i+1));if ui.small_button("移除").clicked(){remove=Some(i);}});
                ui.add(egui::Label::new(&m.id).truncate()).on_hover_text(&m.id);
                slider(ui,"权重",&mut m.weight,if wide{-4.0..=4.}else{0.0..=2.});
            });
        }
        if let Some(i)=remove{p.loras.remove(i);}
        if ui.add_enabled(p.loras.len()<8,egui::Button::new("添加 LoRA")).clicked(){self.catalog.show("lora",&p.flow);}
        if let Err(e)=c.check(p){small(ui,e);}
    }
    pub(super) fn picker(&mut self,d:&Desk,b:&mut Book,ctx:&Context){
        if !self.catalog.open(){return;}
        let (Some(c),Some(client))=(self.services.catalog.clone(),self.services.rat.clone())else{self.catalog.close();return;};
        let mut close=false;
        let mut choice=None;
        let mut trigger=None;
        let picker=&mut self.catalog;
        let size=(ctx.screen_rect().size()-Vec2::splat(54.)).min(vec2(860.,714.)).max(vec2(220.,170.));
        egui::Modal::new("image-catalog".into()).show(ctx,|ui|{
            ui.set_width(size.x);theme(ui);
            ui.horizontal(|ui|{
                ui.heading(format!("选择{}  {}",title(picker.kind),picker.results.len()));
                if picker.pending.is_some(){ui.spinner();}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{close=ui.button("关闭").clicked();});
            });
            if let Some(e)=picker.detail.and_then(|i|c.items.get(i)){
                egui::ScrollArea::vertical().max_height((size.y-62.).max(100.)).show(ui,|ui|{
                    if ui.button("返回目录").clicked(){picker.detail=None;}
                    ui.strong(label(e));
                    small(ui,format!("{} · {} · {} MiB",e.family,e.author,e.bytes/MIB as u64));
                    if e.preview||e.on_demand{
                        let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),(size.y*0.45).max(84.)),egui::Sense::hover());
                        self.images.draw(d,ui,r,Media::Asset(client.clone(),c.clone(),e.kind.clone(),e.id.clone()));
                    }
                    if !e.words.is_empty(){ui.horizontal_wrapped(|ui|{
                        for word in &e.words{
                            if ui.small_button(word).clicked(){trigger=Some(word.clone());}
                        }
                    });}
                    small(ui,&e.id);
                    if !e.reason.is_empty(){ui.colored_label(ERROR,&e.reason);}
                    if primary(ui,"使用此项",rat::compatible(&picker.flow,e)).clicked(){choice=picker.detail;}
                });
            }else{
                controls::line(ui,"搜索名称、作者、模型或触发词",&mut picker.query,120);
                ui.horizontal_wrapped(|ui|{ui.checkbox(&mut picker.compatible,"仅兼容");ui.checkbox(&mut picker.newest,"最近添加优先");});
                let cols=(size.x/160.).floor().max(1.)as usize;
                let width=((ui.available_width()-16.)/cols as f32-6.).max(60.);
                let height=width.min(180.)+54.;
                let rows=picker.results.len().div_ceil(cols);
                egui::ScrollArea::vertical().id_salt(("catalog-grid",picker.kind)).max_height((size.y-124.).max(88.)).show_rows(ui,height,rows,|ui,range|{
                    for row in range{
                        ui.horizontal(|ui|{
                            for &i in picker.results.iter().skip(row*cols).take(cols){
                                let Some(e)=c.items.get(i)else{continue;};
                                let (r,res)=ui.allocate_exact_size(vec2(width,height),egui::Sense::click());
                                ui.painter().rect_filled(r,6,CARD);
                                let pic=Rect::from_min_max(r.min+vec2(4.,4.),r.max-vec2(4.,48.));
                                if e.preview||e.on_demand{
                                    self.images.draw(d,ui,pic,Media::Asset(client.clone(),c.clone(),e.kind.clone(),e.id.clone()));
                                }else{ui.painter().text(pic.center(),egui::Align2::CENTER_CENTER,title(&e.kind),egui::FontId::proportional(17.),MUTED);}
                                let painter=ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                                let good=rat::compatible(&picker.flow,e);
                                for (y,msg,col)in [(14.,label(e),Color32::WHITE),(34.,if good{&e.family}else{"不匹配"},if good{MUTED}else{ERROR})]{
                                    painter.text(pic.left_bottom()+vec2(4.,y),egui::Align2::LEFT_CENTER,msg,egui::FontId::proportional(12.),col);
                                }
                                if res.clicked(){picker.detail=Some(i);}
                                res.on_hover_text(&e.id);
                            }
                        });
                    }
                });
                if picker.pending.is_none()&&rows==0{small(ui,"没有匹配的可用资源");}
            }
            if !picker.error.is_empty(){ui.colored_label(ERROR,&picker.error);}
        });
        if let Some(i)=choice&&let Some(e)=c.items.get(i){
            if let Some(mut p)=b.local(self.full).rat.clone(){
                match assign(&mut p,e){
                    Ok(())=>{
                        if self.full{b.remember();b.touch(d.now);}
                        b.mutable(self.full).rat=Some(p);close=true;
                    }
                    Err(e)=>picker.error=e,
                }
            }
        }else if let Some(word)=trigger{
            if self.full{b.remember_batch(90,d.now);b.touch(d.now);}
            let p=&mut b.mutable(self.full).prompt;
            if !p.is_empty(){p.push_str(", ");}
            p.push_str(&word);
            close=true;
        }
        if close{picker.close();}
    }
}
