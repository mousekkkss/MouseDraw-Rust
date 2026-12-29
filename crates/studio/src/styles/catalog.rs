//! Shelf browsing, immutable built-ins and explicit import staging.
use super::*;
type Icons=Vec<(String,egui::ColorImage)>;
#[derive(Clone,Copy,PartialEq,Eq)]
enum Prompt{Save,Rename,Move,Delete,Import}
#[derive(Clone,PartialEq,Eq,Default)]
enum Scope{#[default]All,Favorites,Stock,Folder(String)}
impl Scope{
    fn name(&self)->&str{match self{Self::All=>"全部样式",Self::Favorites=>"我的收藏",Self::Stock=>BUILTIN,Self::Folder(s)=>s}}
}
pub(super) struct Catalog{
    pub book:Book,pub signature:files::Signature,pub loaded:bool,pub read_only:bool,
    stock:Vec<Preset>,pack:Option<files::Import>,scope:Scope,
    selected:BTreeSet<String>,find:String,multi:bool,list:bool,stack:bool,
    name:String,folder:String,part:Part,prompt:Option<Prompt>,
    thumbs:BTreeMap<String,TextureHandle>,failed:BTreeSet<String>,pending:Vec<Preset>,ticket:Option<Ticket<Icons>>,
    saving:Option<Prompt>,
}
impl Default for Catalog{
    fn default()->Self{
        Self{book:Book::default(),signature:None,loaded:false,read_only:false,stock:stock::samples(),
            pack:None,scope:Scope::All,selected:BTreeSet::new(),find:String::new(),multi:false,list:false,
            stack:false,name:String::new(),folder:HOME.into(),part:Part::Full,prompt:None,thumbs:BTreeMap::new(),
            failed:BTreeSet::new(),pending:vec![],ticket:None,saving:None}
    }
}
impl Catalog{
    pub fn stop(&mut self){if let Some(t)=self.ticket.take(){t.cancel()}self.pending.clear();}
    pub fn reset_graphics(&mut self){self.stop();self.thumbs.clear();self.failed.clear();}
    pub fn busy(&self)->bool{self.ticket.is_some()||!self.pending.is_empty()}
    #[cfg(test)]pub fn ready(&self)->bool{!self.thumbs.is_empty()&&!self.busy()||!self.failed.is_empty()}
    pub fn tick(&mut self,d:&Desk){
        if let Some(result)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match result{
                Ok(items)=>{
                    for (key,pixels)in items{
                        if self.thumbs.len()>=224{
                            let victim=self.thumbs.keys().find(|key|!self.selected.contains(*key)).cloned();
                            if let Some(v)=victim{self.thumbs.remove(&v);}
                        }
                        self.thumbs.insert(key,d.context.load_texture("样式缩略图",pixels,egui::TextureOptions::LINEAR));
                    }
                }
                Err(_)=>{for item in &self.pending{self.failed.insert(item.id.clone());}}
            }
            self.pending.clear();d.context.request_repaint();
        }
        if self.ticket.is_some()||self.pending.is_empty(){return}
        let list=self.pending.clone();
        let ticket=d.resources.queue().and_then(|queue|queue.submit(Priority::Background,jobs::budget(d).min(56<<20),move|ctx|{
            let mut icons=vec![];
            for p in list{ctx.checkpoint()?;icons.push((p.id,preview::thumb(&p.draft,ctx)?));}
            Ok(icons)
        }));
        match ticket{
            Ok(t)=>self.ticket=Some(t),
            Err(_)=>{for p in self.pending.drain(..){self.failed.insert(p.id);}}
        }
    }
    pub fn open(&mut self,pack:files::Import){
        self.reset_graphics();self.selected.clear();self.find.clear();self.scope=Scope::All;
        self.folder=pack.folder.clone();self.prompt=None;self.multi=true;
        self.selected.extend(pack.rows.iter().map(|r|r.id.clone()));self.pack=Some(pack);
    }
    pub fn commit(&mut self,book:Book,key:files::Signature,wrote:bool){
        self.book=book;self.signature=key;self.loaded=true;self.read_only=false;
        if !wrote{return}
        let operation=self.saving.take();
        if operation==Some(Prompt::Import){self.finish_import();}
        if matches!(operation,Some(Prompt::Save|Prompt::Move|Prompt::Import)){
            self.scope=Scope::Folder(folder(&self.folder));self.find.clear();
        }
        if matches!(operation,Some(Prompt::Import|Prompt::Save|Prompt::Delete)){self.selected.clear();}
        self.prompt=None;
    }
    fn finish_import(&mut self){
        self.pack=None;self.selected.clear();self.reset_graphics();self.multi=false;self.find.clear();self.scope=Scope::All;
    }
    pub fn dismiss(&mut self)->bool{
        if self.prompt.take().is_some(){return true}
        if self.pack.is_some(){self.finish_import();return true}
        false
    }
    pub fn writable(&self)->bool{self.loaded&&!self.read_only}
    pub fn saving(&self)->bool{self.prompt.is_some()}
    pub fn new_draft(&mut self,active:&Layer){
        self.name=text(&active.name,56);if self.name.is_empty(){self.name="新建样式".into();}
        self.folder=if let Scope::Folder(v)=&self.scope{v.clone()}else{HOME.into()};
        self.part=Part::Full;self.prompt=Some(Prompt::Save);
    }
    fn items(&self)->Vec<Preset>{
        let needle=self.find.trim().to_lowercase();
        let accept=|p:&&Preset|{
            (needle.is_empty()||p.name.to_lowercase().contains(&needle)||p.summary().contains(&needle))
                &&(self.pack.is_some()||match &self.scope{
                    Scope::All=>true,Scope::Stock=>p.stock(),Scope::Folder(n)=>p.folder==*n&&!p.stock(),
                    Scope::Favorites=>self.book.favorites.contains(&p.id),
                })
        };
        if let Some(pack)=&self.pack{pack.rows.iter().filter(accept).cloned().collect()}
        else{self.book.rows.iter().chain(&self.stock).filter(accept).cloned().collect()}
    }
    fn folders(&self)->BTreeSet<String>{
        std::iter::once(HOME.to_string()).chain(self.book.rows.iter().map(|p|p.folder.clone())).collect()
    }
    fn picked(&self)->Vec<Preset>{
        self.items().into_iter().filter(|p|self.selected.contains(&p.id)).collect()
    }
    fn edit(&self,op:Prompt,draft:&Draft)->Result<(Book,String),String>{
        if !self.writable(){return Err("本机样式库当前不可写，可导出 MDSTYLE".into())}
        let mut book=self.book.clone();
        let list=self.picked();
        let selected=list.iter().map(|p|p.id.clone()).collect::<BTreeSet<_>>();
        if matches!(op,Prompt::Move|Prompt::Rename|Prompt::Delete)&&(list.is_empty()||list.iter().any(Preset::stock)||self.pack.is_some()){
            return Err("请选择本机样式，内置样式不可改写".into())
        }
        let note=match op{
            Prompt::Save=>{book.add(vec![Preset::new(&self.name,draft,self.part)?],&self.folder)?;"已保存样式".into()}
            Prompt::Import=>{let count=list.len();book.add(list,&self.folder)?;format!("已导入 {count} 个样式")}
            Prompt::Delete=>{
                book.rows.retain(|p|!selected.contains(p.id.as_str()));book.favorites.retain(|id|!selected.contains(id.as_str()));
                format!("已删除 {} 个样式",list.len())
            }
            Prompt::Move=>{
                for row in &mut book.rows{if selected.contains(row.id.as_str()){row.folder=folder(&self.folder)}}
                "已移动所选样式".into()
            }
            Prompt::Rename=>{
                let name=text(&self.name,64);if name.is_empty()||list.len()!=1{return Err("请选择单个样式并填写名称".into())}
                if let Some(p)=book.rows.iter_mut().find(|p|selected.contains(p.id.as_str())){p.name=name;}
                "已重命名".into()
            }
        };
        Ok((book,note))
    }
    fn card(&mut self,ui:&mut Ui,p:&Preset,size:Vec2,compact:bool)->bool{
        let selected=self.selected.contains(&p.id);
        let c=Chrome::from_visuals(ui.visuals());
        let (r,res)=ui.allocate_exact_size(size,Sense::click());
        if !ui.is_rect_visible(r){return false}
        let painter=ui.painter();
        let border=if selected{c.accent}else{c.edge};
        painter.rect(r,5.,if selected{c.pink}else if res.hovered(){c.hover}else{c.sheet},Stroke::new(if selected{1.6}else{0.8},border),egui::StrokeKind::Inside);
        let large=!self.list&&!compact;
        let side=if large{(size.x-12.).min(size.y-24.)}else{size.y-5.};
        let icon=Rect::from_center_size(if large{pos2(r.center().x,r.top()+side*0.5+2.)}else{pos2(r.left()+side*0.5+4.,r.center().y)},vec2(side,side));
        if let Some(t)=self.thumbs.get(&p.id){
            painter.image(t.id(),icon,Rect::from_min_max(pos2(0.,0.),pos2(1.,1.)),C::WHITE);
        }else{
            if self.ticket.is_none()&&!self.failed.contains(&p.id)&&self.pending.len()<8&&!self.pending.iter().any(|v|v.id==p.id){
                self.pending.push(p.clone());ui.ctx().request_repaint();
            }
            painter.text(icon.center(),Align2::CENTER_CENTER,"ƒx",FontId::proportional(19.),c.sub);
        }
        let pen=painter.with_clip_rect(r.shrink(4.));
        let at=if large{pos2(r.center().x,r.bottom()-13.)}else{pos2(icon.right()+7.,r.center().y-8.)};
        pen.text(at,if large{Align2::CENTER_CENTER}else{Align2::LEFT_CENTER},&p.name,FontId::proportional(13.),if selected{c.accent}else{c.text});
        if !large{pen.text(at+vec2(0.,18.),Align2::LEFT_CENTER,p.summary(),FontId::proportional(11.),c.sub);}
        if self.book.favorites.contains(&p.id){pen.text(r.right_top()+vec2(-7.,5.),Align2::RIGHT_TOP,"★",FontId::proportional(13.),c.accent);}
        if selected&&self.multi{pen.text(r.left_top()+vec2(6.,5.),Align2::LEFT_TOP,"✓",FontId::proportional(15.),c.accent);}
        let clicked=res.clicked();let apply=res.double_clicked()||compact&&clicked;
        res.on_hover_text(format!("{} · {}\n{}\n{}",p.folder,p.name,p.summary(),p.part.label()));
        if clicked||apply{
            if !compact&&!apply&&(self.multi||ui.input(|i|i.modifiers.command||i.modifiers.ctrl)){
                if !self.selected.insert(p.id.clone()){self.selected.remove(&p.id);}
            }else{self.selected.clear();self.selected.insert(p.id.clone());}
        }
        apply
    }
    fn grid(&mut self,ui:&mut Ui,compact:bool)->Option<Preset>{
        let items=self.items();
        if items.is_empty(){ui.add_space(20.);ui.weak("没有符合条件的样式");return None}
        let width=(ui.available_width()-14.).max(88.);
        let columns=if compact{1}else{(width/if self.list{222.}else{106.}).floor().max(1.)as usize};
        let gap=6.;let w=(width+gap)/columns as f32-gap;let h=if self.list||compact{58.}else{108.};
        let mut apply=None;
        ui.spacing_mut().item_spacing=vec2(gap,gap);
        egui::ScrollArea::vertical().id_salt("style-book-grid").auto_shrink([false,false]).show_rows(ui,h,items.len().div_ceil(columns),|ui,rows|{
            for n in rows{
                ui.horizontal(|ui|{
                    for item in &items[n*columns..((n+1)*columns).min(items.len())]{
                        if self.card(ui,item,vec2(w,h),compact){apply=Some(item.clone());}
                    }
                });
            }
        });
        apply
    }
    fn filters(&mut self,ui:&mut Ui,compact:bool){
        let before=(self.scope.clone(),self.find.clone());
        ui.horizontal_wrapped(|ui|{
            if self.pack.is_none(){
                egui::ComboBox::from_id_salt("style-folders").width(106.).selected_text(self.scope.name()).show_ui(ui,|ui|{
                    for item in [Scope::All,Scope::Favorites,Scope::Stock].into_iter().chain(self.folders().into_iter().map(Scope::Folder)){
                        let label=item.name().to_owned();ui.selectable_value(&mut self.scope,item,label);
                    }
                });
            }else{ui.strong("导入预览");}
            ui.add(egui::TextEdit::singleline(&mut self.find).hint_text("搜索名称或效果").desired_width(if compact{115.}else{153.}).char_limit(64));
            if !compact{
                ui.selectable_value(&mut self.list,false,"网格");ui.selectable_value(&mut self.list,true,"列表");
            }
        });
        if before!=(self.scope.clone(),self.find.clone()){self.selected.clear();}
    }
}
impl Panel{
    fn apply_preset(&mut self,d:&Desk,p:&Preset,edit:&mut Edit){
        if self.stamp.is_none(){self.warning="请先选择一个可编辑的图层".into();return}
        match edit.draft.combine(p,self.catalog.stack,edit.link){
            Ok(next)=>{
                edit.draft=next;edit.page=Page::Blend;
                self.controls.reset_focus();self.library=false;self.tab=Tab::Options;
                self.preview.schedule(d.now);
                if self.catalog.pack.is_some(){self.catalog.finish_import();}
            }
            Err(e)=>self.warning=e,
        }
    }
    pub(super) fn compact_library(&mut self,ui:&mut Ui,d:&mut Desk,edit:&mut Edit){
        ui.horizontal_wrapped(|ui|{
            if ui.button("打开样式库").clicked(){self.library=true;}
            if ui.button("载入文件").clicked(){self.choose(d,Intent::Open);}
            ui.checkbox(&mut self.catalog.stack,"叠加效果");
        });
        self.catalog.filters(ui,true);
        if let Some(p)=self.catalog.grid(ui,true){self.apply_preset(d,&p,edit);}
    }
    pub(super) fn prompt(&mut self,ui:&mut Ui,d:&mut Desk,edit:&Edit){
        let Some(op)=self.catalog.prompt else{return};
        let mut ok=false;let mut cancel=false;let mut export=false;
        ui.vertical_centered(|ui|{
            ui.add_space(10.);
            ui.strong(match op{Prompt::Save=>"新建样式",Prompt::Import=>"导入所选样式",Prompt::Delete=>"删除所选样式？",Prompt::Move=>"移动样式",Prompt::Rename=>"重命名样式"});
            ui.add_space(7.);
            if op==Prompt::Save||op==Prompt::Rename{
                ui.add(egui::TextEdit::singleline(&mut self.catalog.name).char_limit(64).hint_text("样式名称").desired_width(228.));
            }
            if matches!(op,Prompt::Save|Prompt::Move|Prompt::Import){
                ui.horizontal_wrapped(|ui|{
                    ui.label("文件夹");ui.add(egui::TextEdit::singleline(&mut self.catalog.folder).char_limit(48).desired_width(135.));
                    egui::ComboBox::from_id_salt("style-target").width(74.).selected_text("已有").show_ui(ui,|ui|{
                        for name in self.catalog.folders(){if ui.selectable_label(self.catalog.folder==name,&name).clicked(){self.catalog.folder=name;}}
                    });
                });
            }
            if op==Prompt::Save{
                ui.horizontal_wrapped(|ui|{for p in Part::ALL{ui.selectable_value(&mut self.catalog.part,p,p.label());}});
            }
            if op==Prompt::Delete{ui.label(format!("将删除本机库中的 {} 个样式。工程中已应用的样式仍保留。",self.catalog.picked().len()));}
            if self.catalog.read_only{ui.weak("本机库当前只读，仍可导出文件。");}
            ui.add_space(8.);
            ui.horizontal_wrapped(|ui|{
                if op==Prompt::Save{export=ui.button("导出 MDSTYLE").clicked();}
                cancel=ui.button("取消").clicked();
                ok=ui.add_enabled(self.catalog.writable(),egui::Button::new(if op==Prompt::Delete{"确认删除"}else{"确定"})).clicked();
            });
        });
        if cancel{self.catalog.prompt=None}
        if export{
            match Preset::new(&self.catalog.name,&edit.draft,self.catalog.part){
                Ok(p)=>self.choose(d,Intent::Export(Format::Native,vec![p])),Err(e)=>self.warning=e,
            }
        }
        if ok{
            match self.catalog.edit(op,&edit.draft){
                Ok((book,note))=>{self.catalog.saving=Some(op);self.run(d,Task::Save(book,note));}
                Err(e)=>self.warning=e,
            }
        }
    }
    pub(super) fn library_body(&mut self,ui:&mut Ui,d:&mut Desk,edit:&mut Edit){
        self.catalog.filters(ui,false);
        let import=self.catalog.pack.is_some();
        let picked=self.catalog.picked();
        let writable=self.catalog.writable();
        let local=!import&&writable&&!picked.is_empty()&&!picked.iter().any(Preset::stock);
        let one=picked.len()==1;
        let mut load=false;let mut favorite=None;
        ui.horizontal_wrapped(|ui|{
            load=ui.button("载入文件").on_hover_text("ASL、MDSTYLE 或 JSON，可多选").clicked();
            ui.checkbox(&mut self.catalog.multi,"多选");
            if ui.button("全选").clicked(){self.catalog.selected=self.catalog.items().into_iter().map(|r|r.id).collect();}
            if ui.button("取消选择").clicked(){self.catalog.selected.clear();}
            ui.weak(format!("已选 {}",picked.len()));
            if !import{
                let starred=picked.iter().all(|p|self.catalog.book.favorites.contains(&p.id));
                if ui.add_enabled(writable&&!picked.is_empty(),egui::Button::new(if starred&&!picked.is_empty(){"取消收藏"}else{"收藏"})).clicked(){favorite=Some(!starred)}
                if ui.add_enabled(local&&one,egui::Button::new("重命名")).clicked(){self.catalog.name=picked[0].name.clone();self.catalog.prompt=Some(Prompt::Rename);}
                if ui.add_enabled(local,egui::Button::new("移动")).clicked(){self.catalog.prompt=Some(Prompt::Move);}
                if ui.add_enabled(local,egui::Button::new("删除")).clicked(){self.catalog.prompt=Some(Prompt::Delete);}
            }
        });
        if load{self.choose(d,Intent::Open)}
        if let Some(star)=favorite{
            let mut book=self.catalog.book.clone();
            for p in &picked{if star{book.favorites.insert(p.id.clone());}else{book.favorites.remove(&p.id);}}
            self.catalog.saving=None;self.run(d,Task::Save(book,if star{"已收藏样式"}else{"已取消收藏"}.into()));
        }
        ui.separator();
        if let Some(p)=self.catalog.grid(ui,false)&&self.stamp.is_some(){self.apply_preset(d,&p,edit);}
    }
    pub(super) fn library_footer(&mut self,ui:&mut Ui,d:&mut Desk,edit:&mut Edit){
        let import=self.catalog.pack.is_some();let picked=self.catalog.picked();let one=picked.len()==1;
        let mut use_style=false;let mut format=None;
        ui.horizontal_wrapped(|ui|{
            if ui.button(if import{"返回样式库"}else{"完成"}).clicked(){
                if import{self.catalog.finish_import();self.notice.clear();self.warning.clear();}else{self.close();}
            }
            if ui.add_enabled(one,egui::Button::new("MDSTYLE")).clicked(){format=Some(Format::Native)}
            if ui.add_enabled(!picked.is_empty()&&picked.len()<=512,egui::Button::new("导出 ASL")).clicked(){format=Some(Format::Asl)}
            if self.stamp.is_some(){
                ui.checkbox(&mut self.catalog.stack,"叠加效果");
                use_style=ui.add_enabled(one,egui::Button::new("试用于图层")).clicked();
            }
            if import&&ui.add_enabled(!picked.is_empty()&&self.catalog.writable(),egui::Button::new("导入所选")).clicked(){
                self.catalog.prompt=Some(Prompt::Import);
            }
        });
        if use_style&&one{self.apply_preset(d,&picked[0],edit)}
        if let Some(format)=format{self.choose(d,Intent::Export(format,picked));}
    }
}
