use super::*;
use crate::dock::chrome::glyph;

fn button(ui:&mut Ui,c:Chrome,icon:Icon,label:&str,w:f32,h:f32,enabled:bool)->bool{
    let (r,hit)=ui.allocate_exact_size(vec2(w,h),if enabled{Sense::click()}else{Sense::hover()});
    let ink=if !enabled{c.sub.gamma_multiply(0.52)}else if hit.hovered(){c.accent}else{c.text};
    let bg=if hit.hovered()&&enabled{c.hover}else{c.sheet};
    ui.painter().rect(r,4.,bg,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
    let left=r.center().x-label.chars().count()as f32*6.4-10.;
    glyph(ui,cell(left,r.top(),15.,h),icon,15.,ink);
    ui.painter().text(pos2(left+21.,r.center().y),Align2::LEFT_CENTER,label,FontId::proportional(13.),ink);
    enabled&&hit.clicked()
}
impl Browser{
    fn scope_picker(&mut self,ui:&mut Ui,store:&Store,width:f32){
        let label=store::clean(self.scope.label(),((width-32.)/13.).max(3.) as usize);
        egui::ComboBox::from_id_salt("pattern-scope").width(width).selected_text(label).show_ui(ui,|ui|{
            for scope in [Scope::All,Scope::Stock,Scope::Stars,Scope::Mine]{
                let name=scope.label().to_owned();ui.selectable_value(&mut self.scope,scope,name);
            }
            ui.separator();
            for folder in [stock::DECOR,stock::FABRIC,stock::PAPER,stock::DOTS]{
                ui.selectable_value(&mut self.scope,Scope::Category(folder),folder);
            }
            ui.separator();
            for name in &store.index.folders{
                ui.selectable_value(&mut self.scope,Scope::Group(name.clone()),name);
            }
        });
    }
    fn mode(&mut self,ui:&mut Ui,count:usize){
        if !self.pending()&&ui.checkbox(&mut self.multiple,"多选").changed()&&!self.multiple{self.single(self.current);}
        let all=count>0&&self.chosen.len()==count;
        let label=if all{"取消全选"}else{"全选"};
        if ui.add_enabled(count>0,egui::Button::new(egui::RichText::new(label).color(Chrome::from_visuals(ui.visuals()).accent)).frame(false)).clicked(){
            self.multiple=true;self.chosen.clear();self.all_requested=!all;
        }
        if icon(ui,if self.list{Icon::Grid2X2}else{Icon::List},if self.list{"缩略图"}else{"列表"},false,29.).clicked(){self.list=!self.list;}
    }
    fn tools(&mut self,ui:&mut Ui,r:Rect,c:Chrome,store:&Store,allow:bool,n:usize)->Act{
        let mut action=Act::None;let pending=self.pending();
        let compact=r.width()<636.||r.width()<703.&&n==self.chosen.len();
        let mut upper=section(ui,"pattern-toolbar",cell(r.left(),r.top(),r.width(),39.));
        dialog::spacing(&mut upper,false);
        upper.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=5.;
            ui.spacing_mut().interact_size.y=35.;
            if pending{
                ui.label("载入分组");
                ui.add_sized([(r.width()-198.).clamp(84.,208.),34.],dialog::input(&mut self.folder,48));
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|self.mode(ui,n));
            }else{
                let group_width=if compact{(r.width()*0.41).min(165.)}else{(r.width()*0.222).min(185.)};
                self.scope_picker(ui,store,group_width);
                let rest=if compact{0.}else if n==self.chosen.len(){384.}else{351.};
                let w=(ui.available_width()-rest).max(62.);
                let search=ui.add_sized([w,35.],egui::TextEdit::singleline(&mut self.query).hint_text("搜索图案").char_limit(100)
                    .margin(egui::Margin{left:29,right:6,top:8,bottom:8}));
                glyph(ui,cell(search.rect.left()+7.,search.rect.top(),16.,search.rect.height()),Icon::Search,13.,c.sub);
            }
        });
        if !pending{
            let min_x=if compact{r.left()}else{r.right()-if n==self.chosen.len(){378.}else{345.}};
            let mut lower=section(ui,"pattern-management",cell(min_x,r.top()+if compact{41.}else{0.},r.right()-min_x,39.));
            dialog::spacing(&mut lower,false);
            lower.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=if r.width()>658.{8.}else{4.};
                ui.spacing_mut().interact_size.y=34.;
                egui::ComboBox::from_id_salt("pattern-order").width(if r.width()<355.{74.}else{107.}).selected_text(self.order.label()).show_ui(ui,|ui|{
                    for sort in [Order::Manual,Order::Name,Order::Size]{ui.selectable_value(&mut self.order,sort,sort.label());}
                });
                self.mode(ui,n);
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    if r.width()<352.{
                        if icon(ui,Icon::FolderOpen,"载入图案",false,30.).clicked()&&allow{action=Act::Open}
                    }else if button(ui,c,Icon::FolderOpen,"载入…",89.,37.,allow){action=Act::Open;}
                });
            });
        }
        action
    }
    fn side(&mut self,ui:&mut Ui,r:Rect,c:Chrome,store:&Store,rows:&[Entry],allow:bool)->Act{
        let mut action=Act::None;
        let entry=rows.iter().find(|e|e.key==self.current);
        let count=self.chosen.len();
        let local=allow&&count>0&&rows.iter().filter(|e|self.chosen.contains(&e.key)).all(|e|e.own);
        let reorder=local&&count==1&&self.order==Order::Manual;
        let can_star=allow&&count!=0&&!self.chosen.contains(&0);
        let stars=can_star&&self.chosen.is_subset(&store.index.favorites);
        let chosen_folder=matches!(&self.scope,Scope::Group(n)if n!=HOME);
        let mut lower=None;let mut upper=None;
        if reorder&&let Some(i)=rows.iter().position(|e|e.key==self.current){
            lower=rows[i+1..].iter().find(|e|e.own).map(|e|e.key);
            upper=rows[..i].iter().rev().find(|e|e.own).map(|e|e.key);
        }
        let mut panel=section(ui,"pattern-description",r.shrink2(vec2(8.,8.)));
        dialog::spacing(&mut panel,false);
        panel.spacing_mut().item_spacing=vec2(3.,4.);
        panel.spacing_mut().interact_size.y=31.;
        egui::ScrollArea::vertical().id_salt("pattern-sidebar").auto_shrink([false,false]).show(&mut panel,|ui|{
            let top=ui.cursor().top();
            if let Some(e)=entry{
                let side=if r.height()<250.{44.}else if r.height()>421.{ui.available_width().min(192.)}else{72.};
                let (box_,_)=ui.allocate_exact_size(vec2(ui.available_width(),side),Sense::hover());
                self.cache.draw(ui,Rect::from_center_size(box_.center(),Vec2::splat(side)),c,e);
                ui.add(egui::Label::new(egui::RichText::new(&e.p.name).strong().size(13.).color(c.text)).truncate()).on_hover_text(&e.p.name);
                let meta=format!("{} × {} px    {}",e.p.width,e.p.height,e.folder);
                ui.add(egui::Label::new(egui::RichText::new(&meta).color(c.sub).size(12.)).truncate()).on_hover_text(meta);
            }else{ui.weak("暂无图案");}
            if let Some(pack)=&self.stage{
                ui.label("核对预览后载入。重名图案会单独保留。");
                for warning in &pack.warnings{ui.weak(warning);}
                return
            }
            let side=((ui.available_width()-9.)/4.).clamp(20.,if r.height()>405.{40.}else{34.});
            for (j,row)in [
                [(Icon::Heart,if stars{"取消收藏"}else{"收藏"},can_star),(Icon::Copy,"复制",allow&&count>0),(Icon::Pencil,"重命名",local&&count==1),(Icon::FolderInput,"移动到分组",local)],
                [(Icon::Trash2,"删除",local),(Icon::ArrowUp,"上移",upper.is_some()),(Icon::ArrowDown,"下移",lower.is_some()),(Icon::FolderPlus,"新建分组",allow)],
            ].into_iter().enumerate(){
                ui.horizontal(|ui|{
                    for (i,(symbol,label,on))in row.into_iter().enumerate(){
                        let active=i==0&&j==0&&stars;
                        let hit=ui.add_enabled_ui(on,|ui|icon(ui,symbol,label,active,side)).inner;
                        if !hit.clicked()||!on{continue}
                        match (j,i){
                            (0,0)=>{
                                let mut next=store.clone();
                                if stars{next.index.favorites.retain(|k|!self.chosen.contains(k));}
                                else{next.index.favorites.extend(&self.chosen);}
                                action=self.persist(next,After::Update,false);
                            }
                            (0,1)=>self.prompt(Edit::Copy,store,entry),
                            (0,2)=>self.prompt(Edit::Rename,store,entry),
                            (0,3)=>self.prompt(Edit::Move,store,entry),
                            (1,0)=>self.prompt(Edit::Delete,store,entry),
                            (1,3)=>self.prompt(Edit::NewGroup,store,entry),
                            _=>{
                                let down=i==2;
                                if let Some(key)=if down{lower}else{upper}{
                                    let mut next=store.clone();
                                    match next.order(self.current,key,down){
                                        Ok(())=>action=self.persist(next,After::Update,false),
                                        Err(e)=>self.warning=e,
                                    }
                                }
                            }
                        }
                    }
                });
            }
            if chosen_folder&&allow{
                ui.horizontal_wrapped(|ui|{
                    if ui.button("改组名").clicked(){self.prompt(Edit::GroupName,store,entry);}
                    if ui.button("解散").clicked(){self.prompt(Edit::Ungroup,store,entry);}
                });
            }
            let gap=(r.height()-(ui.cursor().top()-top)-100.).max(0.);
            ui.add_space(gap);
            ui.separator();
            egui::ComboBox::from_id_salt("pattern-export-type").width(ui.available_width()).selected_text(self.format.name()).show_ui(ui,|ui|{
                for fmt in Format::ALL{ui.selectable_value(&mut self.format,fmt,fmt.name());}
            });
            let export=count==1||self.format==Format::Photoshop&&(1..=512).contains(&count);
            if button(ui,c,Icon::Download,"导出…",ui.available_width(),32.,export){action=Act::Export(self.format,self.rows_selected(rows));}
            if count>1&&!export{ui.weak("多选仅支持 Photoshop PAT，每次最多 512 个图案。");}
        });
        action
    }
    fn footer(&mut self,ui:&mut Ui,rows:&[Entry],store:&Store,c:Chrome,mode:Use,allow:bool)->Act{
        let mut action=Act::None;
        let pending=self.pending();
        let count=self.chosen.len();
        ui.horizontal_centered(|ui|{
            let width=ui.available_width();let narrow=width<381.;
            if width>450.||mode==Use::Select&&width>299.||pending&&width>304.{
                ui.weak(format!("已选 {count} / {}",rows.len()));
            }
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                ui.spacing_mut().item_spacing.x=5.;
                ui.spacing_mut().interact_size.y=38.;
                let label=if pending{"载入所选图案"}else if mode==Use::Select{"应用图案"}else if narrow{"图案图章"}else{"用于图案图章"};
                let valid=if pending{allow&&!self.folder.trim().is_empty()&&count>0}else{count==1};
                if dialog::primary(ui,label,valid,c){
                    let result=self.confirm(rows,store,mode);action=self.check(result)
                }
                if !pending&&mode==Use::Stamp{
                    let label=if narrow{"填充层"}else{"新建图案填充"};
                    if button(ui,c,Icon::Grid2X2,label,if narrow{76.}else{125.},39.,valid){
                        let result=self.confirm(rows,store,Use::Layer);action=self.check(result);
                    }
                }
                if ui.add_sized([if narrow{43.}else{51.},39.],egui::Button::new(if pending{"取消"}else{"关闭"})).clicked(){action=Act::Close;}
            });
        });
        action
    }
    pub(crate) fn layout(&mut self,ui:&mut Ui,footer:&mut Ui,area:Rect,c:Chrome,d:&Desk,store:&Store,allow:bool)->Act{
        let mut rows=self.entries(store);
        self.reconcile(&rows);
        if let Some(edit)=self.form{return self.form(ui,area,edit,store,&rows,c)}
        let pending=self.pending();let mode=if d.gradient.modal()||d.gallery.open{Use::Select}else{Use::Stamp};
        let width=area.width();
        let old=(self.scope.clone(),self.query.clone(),self.order);
        let double=!pending&&(width<636.||width<703.&&rows.len()==self.chosen.len());
        let dock=cell(area.left(),area.top(),width,if double{80.}else{39.});
        let mut action=self.tools(ui,dock,c,store,allow,rows.len());
        if old!=(self.scope.clone(),self.query.clone(),self.order){
            self.view+=1;rows=self.entries(store);self.reconcile(&rows);
        }
        if std::mem::take(&mut self.all_requested){
            self.chosen=rows.iter().map(|r|r.key).collect();
            if let Some(e)=rows.first(){self.current=e.key;self.anchor=e.key;}
        }
        let main=Rect::from_min_max(dock.left_bottom()+vec2(0.,8.),area.right_bottom());
        if main.is_positive(){
            let side_width=if width<515.{132f32.min(width*0.47)}else if width<650.{164.}else if main.height()<406.{174.}else{(width*0.24).clamp(184.,215.)};
            let sidebar=cell(main.right()-side_width,main.top(),side_width,main.height());
            let grid=Rect::from_min_max(main.left_top(),sidebar.left_bottom());
            ui.painter().rect(main,6.,c.mist,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
            ui.painter().rect(sidebar,egui::CornerRadius{nw:0,sw:0,ne:6,se:6},c.sheet,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
            let hit=self.grid(ui,grid,&rows,store,c,mode,allow&&!d.android);
            if !matches!(hit,Act::None){action=hit;}
            let hit=self.side(ui,sidebar,c,store,&rows,allow);
            if !matches!(hit,Act::None){action=hit;}
        }
        let hit=self.footer(footer,&rows,store,c,mode,allow);
        if !matches!(hit,Act::None){action=hit;}
        action
    }
}
