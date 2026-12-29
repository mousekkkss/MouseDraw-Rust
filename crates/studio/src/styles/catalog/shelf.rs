//! The library window and the compact preset page share one selection,
//! icon cache, import proposal and on-disk transaction.
use super::*;
use crate::workbench;
impl Catalog{
    fn search(&mut self,ui:&mut Ui,r:Rect)->bool{
        let mut load=false;let mut pane=section(ui,"style-shelf-search",r.shrink2(vec2(12.,4.)));
        chrome::skin(&mut pane,false);
        let small=r.width()<552.;
        let old=(self.scope.clone(),self.find.clone());
        let total=self.book.rows.len()+self.stock.len();
        let pending=self.pack.is_some();
        pane.horizontal_centered(|ui|{
            let w=ui.available_width();
            let h=r.height()-10.;
            ui.spacing_mut().item_spacing.x=6.;
            ui.spacing_mut().interact_size.y=h;
            let name=if self.scope==Scope::All{format!("全部样式 · {total}")}else{text(self.scope.name(),10)};
            let width=if small{(w*0.36).clamp(85.,140.)}else{(w*0.22).clamp(130.,205.)};
            if pending{chrome::prefix(ui,"导入预览",width,h);}
            else{
                egui::ComboBox::from_id_salt("style-group").width(width).selected_text(name).show_ui(ui,|ui|{
                    for scope in [Scope::All,Scope::Favorites,Scope::Stock].into_iter().chain(self.folders().into_iter().map(Scope::Folder)){
                        let label=scope.name().to_string();ui.selectable_value(&mut self.scope,scope,label);
                    }
                });
            }
            let search_width=(ui.available_width()-if small{83.}else{233.}).max(67.);
            ui.add_sized([search_width,h],egui::TextEdit::singleline(&mut self.find).char_limit(64).hint_text("搜索名称或效果"));
            if small{
                if chrome::tool(ui,if self.list{Icon::Grid2X2}else{Icon::List},"切换缩略图和列表",34.,false,true){self.list=!self.list;}
                load=chrome::tool(ui,Icon::Upload,"载入样式文件",34.,false,!pending);
            }else{
                egui::ComboBox::from_id_salt("style-shelf-type").width(106.).selected_text(if self.list{"列表"}else{"缩略图"}).show_ui(ui,|ui|{
                    ui.selectable_value(&mut self.list,false,"缩略图");ui.selectable_value(&mut self.list,true,"列表");
                });
                load=ui.add_enabled_ui(!pending,|ui|chrome::action(ui,Some(Icon::Upload),"载入文件",105.,h,false))
                    .inner.on_hover_text("载入 ASL、MDSTYLE 或 JSON，可多选").clicked();
            }
        });
        if old!=(self.scope.clone(),self.find.clone()){self.selected.clear();self.anchor=None;}
        load
    }
    fn info(&mut self,ui:&mut Ui,r:Rect,picked:&[Preset],editing:bool,c:Chrome){
        ui.painter().rect_filled(r,0.,c.mist);
        ui.painter().vline(r.left(),r.y_range(),Stroke::new(1.,c.edge));
        let mut panel=section(ui,"style-shelf-detail",r.shrink2(vec2(15.,14.)));
        chrome::skin(&mut panel,false);
        panel.spacing_mut().interact_size.y=34.;
        egui::ScrollArea::vertical().id_salt("style-preset-detail").show(&mut panel,|ui|{
            if let [p]=picked{
                let side=ui.available_width().min(148.);
                let (place,_)=ui.allocate_exact_size(vec2(ui.available_width(),side),Sense::hover());
                self.thumbnail(ui,p,place);
                ui.strong(&p.name);
                ui.weak(format!("{} · {}",p.folder,p.part.label()));
                ui.label(p.summary());ui.separator();
                if p.part!=Part::Effects{
                    ui.label(format!("{}   不透明度 {:.1}%",p.draft.blend.name(),f32::from(p.draft.opacity)/655.35));
                    ui.weak(format!("填充 {:.1}%",f32::from(p.draft.fill)/655.35));
                }
            }else if !picked.is_empty(){
                ui.strong(format!("已选 {} 个样式",picked.len()));
                ui.weak("可以将所选样式一并导出为 ASL。");
                for p in picked.iter().take(12){ui.label(&p.name);}
                if picked.len()>12{ui.weak("…");}
            }else{
                ui.add_space(13.);ui.strong("预览样式");
                ui.label("点按缩略图预览。勾选左上角可多选，按住 Shift 可连续选择。");
                ui.add_space(4.);
                ui.label("可载入 ASL 和 MDSTYLE 文件。保存到本机后，打开画面即可在图层样式中使用。");
            }
            if self.pack.is_some(){
                ui.label("先核对效果，再导入所选样式。重名样式会分别保留。");
            }
            if self.read_only{ui.weak("本机样式库只读，仍可预览和导出。");}
            if editing&&picked.len()==1{chrome::check(ui,&mut self.stack,"叠加到现有效果");}
        });
    }
}
impl Panel{
    pub(in crate::styles) fn library_body(&mut self,ui:&mut Ui,d:&mut Desk,edit:&mut Edit){
        let c=Chrome::from_visuals(ui.visuals());
        let r=ui.max_rect();
        let short=r.height()<315.;
        let h=if short{43.}else{59.};
        let toolbar=cell(r.left(),r.top(),r.width(),h);
        ui.painter().rect_filled(toolbar,0.,c.sheet);
        if self.catalog.search(ui,toolbar){self.choose(d,Intent::Open);}
        let import=self.catalog.pack.is_some();
        let picked=self.catalog.picked();let count=picked.len();
        let total=self.catalog.items().len();
        let writable=self.catalog.writable();
        let local=!import&&writable&&count>0&&!picked.iter().any(Preset::stock);
        let show_info=r.width()>623.;
        let split=if show_info{r.right()-(r.width()*0.247).clamp(184.,234.)}else{r.right()};
        if show_info{self.catalog.info(ui,Rect::from_min_max(pos2(split,toolbar.bottom()),r.right_bottom()),&picked,self.stamp.is_some(),c);}
        let controls=cell(r.left(),toolbar.bottom(),split-r.left(),h);
        ui.painter().hline(r.x_range(),controls.top(),Stroke::new(1.,c.edge));
        ui.painter().hline(controls.x_range(),controls.bottom(),Stroke::new(1.,c.edge));
        let mut bar=section(ui,"style-shelf-controls",controls.shrink2(vec2(if r.width()<431.{5.}else{12.},3.)));
        let mut favorite=None;
        bar.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=5.;
            let all=count>0&&count==total;
            let tight=controls.width()<370.;
            if chrome::action(ui,None,if all{"取消全选"}else{"全选"},if all{73.}else{52.},h-11.,false).clicked(){
                self.catalog.selected=if all{BTreeSet::new()}else{self.catalog.items().into_iter().map(|p|p.id).collect()};
                self.catalog.anchor=None;
            }
            ui.weak(if tight{format!("{count}/{total}")}else{format!("已选 {count} / {total}")});
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let side=if tight{28.}else{(h-10.).min(47.)};
                if import{
                    if controls.width()>436.{ui.weak("导入前可调整选择");}
                }else{
                    let starred=count>0&&picked.iter().all(|p|self.catalog.book.favorites.contains(&p.id));
                    if chrome::tool(ui,Icon::Trash2,"删除",side,false,local){self.catalog.prompt=Some(Prompt::Delete);}
                    if chrome::tool(ui,Icon::FolderInput,"移动到文件夹",side,false,local){self.catalog.prompt=Some(Prompt::Move);}
                    if chrome::tool(ui,Icon::Pencil,"重命名",side,false,local&&count==1){
                        self.catalog.name=picked[0].name.clone();self.catalog.prompt=Some(Prompt::Rename);
                    }
                    if chrome::tool(ui,Icon::Star,if starred{"取消收藏"}else{"收藏"},side,starred,writable&&count>0){favorite=Some(!starred)}
                    if !show_info&&!tight&&count==1&&self.stamp.is_some(){chrome::check(ui,&mut self.catalog.stack,"叠加效果");}
                }
            });
        });
        if let Some(star)=favorite{
            let mut book=self.catalog.book.clone();
            for p in &picked{if star{book.favorites.insert(p.id.clone());}else{book.favorites.remove(&p.id);}}
            self.catalog.saving=None;self.run(d,Task::Save(book,if star{"已收藏样式"}else{"已取消收藏"}.into()));
        }
        let grid=Rect::from_min_max(controls.left_bottom()+vec2(14.,15.),pos2(split-9.,r.bottom()-4.));
        if grid.is_positive(){
            let mut shelf=section(ui,"style-shelf-grid",grid);
            if let Some(p)=self.catalog.grid(&mut shelf,false)&&self.stamp.is_some(){self.apply_preset(d,&p,edit);}
        }
    }
    pub(in crate::styles) fn library_footer(&mut self,ui:&mut Ui,d:&mut Desk,edit:&mut Edit){
        let import=self.catalog.pack.is_some();let picked=self.catalog.picked();let one=picked.len()==1;
        let compact=ui.available_width()<556.;
        let mut use_style=false;let mut format=None;
        let height=if compact{32.}else{43.};
        ui.spacing_mut().item_spacing=vec2(6.,4.);
        ui.spacing_mut().interact_size.y=height;
        ui.horizontal_wrapped(|ui|{
            let total_width=if self.stamp.is_some(){421.}else{311.}+if import{140.}else{0.};
            if ui.available_width()>total_width+130.{
                let label=if self.stamp.is_some(){format!("目标图层   {}",d.editor.doc().active_layer().name)}else{"本机样式库".into()};
                chrome::prefix(ui,&label,ui.available_width()-total_width,height);
            }
            if chrome::action(ui,None,if import{"返回"}else{"完成"},55.,height,false).clicked(){
                if import{self.catalog.finish_import();self.notice.clear();self.warning.clear();}else{self.close();}
            }
            if ui.add_enabled_ui(one,|ui|chrome::action(ui,Some(Icon::Download),"MDSTYLE",if compact{94.}else{111.},height,false)).inner.clicked(){
                format=Some(Format::Native)
            }
            if ui.add_enabled_ui(!picked.is_empty()&&picked.len()<=512,|ui|chrome::action(ui,Some(Icon::Download),"导出 ASL",if compact{93.}else{104.},height,false)).inner.clicked(){format=Some(Format::Asl)}
            if self.stamp.is_some(){
                use_style=ui.add_enabled_ui(one,|ui|workbench::accept(ui,"试用样式",105.,height)).inner.clicked();
                if ui.max_rect().width()<365.{chrome::check(ui,&mut self.catalog.stack,"叠加效果");}
            }
            if import&&ui.add_enabled_ui(!picked.is_empty()&&self.catalog.writable(),|ui|workbench::accept(ui,"导入所选",105.,height)).inner.clicked(){
                self.catalog.prompt=Some(Prompt::Import);
            }
        });
        if use_style&&one{self.apply_preset(d,&picked[0],edit)}
        if let Some(format)=format{self.choose(d,Intent::Export(format,picked));}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn checkbox_and_shift_range_are_scoped_to_the_current_shelf(){
        let mut shelf=Catalog::default();let rows=shelf.items();
        shelf.select(&rows[1],false,false);shelf.select(&rows[4],false,true);
        assert_eq!(shelf.picked().len(),4);
        shelf.select(&rows[2],true,false);assert_eq!(shelf.picked().len(),3);
        shelf.find=rows[3].name.clone();
        assert_eq!(shelf.picked().len(),1);
        shelf.scope=Scope::Favorites;
        assert!(shelf.picked().is_empty());
    }
}
