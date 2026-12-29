use super::*;
use super::panel::thumbnail;
const FAVORITES:&str="@favorites";
const STOCK:&str="@system";
enum Task{Open,Save(Vec<Preset>,Format),Choose(String,bool),Favorite(String),Duplicate,Delete,Rename,Move,Add,Reload}

fn tile(ui:&mut Ui,p:&Preset,size:f32,current:bool,favorite:bool)->Option<Task>{
    let (r,hit)=ui.allocate_exact_size(vec2(size,size+21.),Sense::click());
    if !ui.is_rect_visible(r){return None;}
    let c=widgets::color(ui);
    let ink=if current{c.accent}else{c.text};
    let bg=if current{c.pink}else if hit.hovered(){c.hover}else{c.field};
    ui.painter().rect_filled(r,5.,bg);
    let area=Rect::from_min_size(r.min+vec2(6.,6.),egui::Vec2::splat(size-12.));
    thumbnail(ui,area,&p.vector,ink,false,1.,egui::Vec2::ZERO);
    ui.painter_at(r.shrink(4.)).text(pos2(r.center().x,r.bottom()-13.),Align2::CENTER_CENTER,&p.name,FontId::proportional(12.),ink);
    if current{ui.painter().rect_stroke(r,5.,Stroke::new(1.4,c.accent),egui::StrokeKind::Inside);}
    if favorite{
        let mark=Rect::from_min_size(r.min+vec2(2.,2.),vec2(17.,17.));
        crate::dock::chrome::glyph(ui,mark,Icon::Check,13.,c.accent);
    }
    let response=hit.on_hover_text(format!("{} · {}   {:.0} × {:.0}",p.folder,p.name,p.width,p.height));
    if response.secondary_clicked(){Some(Task::Favorite(p.id.clone()))}
    else if crate::widgets::double(&response)||response.clicked(){Some(Task::Choose(p.id.clone(),crate::widgets::double(&response)))}
    else{None}
}
impl Desk{
    pub(super) fn library_ui(&mut self,ui:&mut Ui)->bool{
        let id=&self.paths.prefs.current_preset;
        let s=&mut self.paths.shelf;
        let touch=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let side=if touch{38.}else{31.};
        let mut task=None;
        let waiting=s.waiting();
        let screen=ui.ctx().screen_rect();
        let width=ui.available_width();
        if touch{ui.spacing_mut().interact_size.y=34.;}
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut s.query).hint_text("搜索形状或分组").desired_width((width*0.34).clamp(118.,310.)).char_limit(128));
            let mut groups:BTreeSet<_>=s.all().map(|r|r.folder.clone()).collect();
            groups.extend(s.library.folders.iter().cloned());
            let active=match s.group.as_str(){""=>"全部形状",STOCK=>"内置形状",FAVORITES=>"收藏",other=>other};
            egui::ComboBox::from_id_salt("shape-class").selected_text(active).width(106.).show_ui(ui,|ui|{
                for (key,label) in [("","全部形状"),(STOCK,"内置形状"),(FAVORITES,"收藏")]{
                    ui.selectable_value(&mut s.group,key.into(),label);
                }
                ui.separator();for group in groups{ui.selectable_value(&mut s.group,group.clone(),group);}
            });
            if waiting{ui.spinner();}
            ui.add_enabled_ui(!waiting&&s.ready,|ui|{
                if widgets::icon(ui,Icon::Upload,"导入 SVG、CSH 或本地形状库",false,side).clicked(){task=Some(Task::Open);}
                if widgets::icon(ui,Icon::Plus,"从路径或选区定义自定形状",false,side).clicked(){task=Some(Task::Add);}
            });
            ui.add(egui::Slider::new(&mut s.size,65.0..=132.).show_value(false)).on_hover_text("缩略图大小");
        });
        if !s.error.is_empty(){
            ui.horizontal_wrapped(|ui|{
                ui.colored_label(widgets::color(ui).accent,&s.error);
                if ui.button("重试").clicked(){task=Some(Task::Reload);}
            });
        }
        let active=s.current(id);
        let q=s.query.trim().to_lowercase();
        let favorites:BTreeSet<_>=s.library.favorites.iter().map(String::as_str).collect();
        let list:Vec<_>=s.all().filter(|row|{
            let inside=match s.group.as_str(){
                ""=>true,STOCK=>row.id.starts_with("builtin-"),FAVORITES=>favorites.contains(row.id.as_str()),
                group=>row.folder==group,
            };
            inside&&(q.is_empty()||row.name.to_lowercase().contains(&q)||row.folder.to_lowercase().contains(&q))
        }).collect();
        let count=list.len();
        ui.separator();
        let height=(screen.height()*0.41).clamp(110.,458.);
        if list.is_empty(){ui.add_space(18.);ui.label("没有匹配的形状");}
        else{
            let cols=((width-15.)/(s.size+6.)).floor().max(1.)as usize;
            let size=((width-15.)/cols as f32-6.).min(145.);
            egui::ScrollArea::vertical().id_salt("shape-cards").max_height(height)
                .show_rows(ui,size+21.,list.len().div_ceil(cols),|ui,range|{
                    for row in range{
                        ui.horizontal(|ui|{
                            ui.spacing_mut().item_spacing.x=6.;
                            for item in list.iter().skip(row*cols).take(cols){
                                if let Some(t)=tile(ui,item,size,active.is_some_and(|v|v.id==item.id),favorites.contains(item.id.as_str())){task=Some(t);}
                            }
                        });
                    }
                });
        }
        let row=active.cloned();
        let stock=row.as_ref().is_some_and(|r|r.id.starts_with("builtin-"));
        ui.separator();
        if let Some(row)=row.as_ref(){
            ui.horizontal_wrapped(|ui|{
                ui.strong(&row.name);ui.small(format!("{} 项",count));
                if s.ready&&ui.selectable_label(favorites.contains(row.id.as_str()),"收藏").clicked(){task=Some(Task::Favorite(row.id.clone()));}
                if ui.add_enabled(s.ready,egui::Button::new("复制")).clicked(){task=Some(Task::Duplicate);}
                if !stock{ui.menu_button("删除",|ui|{
                    if ui.button("确认删除选中的自定形状").clicked(){task=Some(Task::Delete);ui.close_menu();}
                });}
                ui.menu_button("导出",|ui|{
                    for (format,label) in [(Format::Svg,"当前形状 · SVG"),(Format::Csh,"当前形状 · CSH"),(Format::Json,"当前形状 · 原生") ]{
                        if ui.button(label).clicked(){task=Some(Task::Save(vec![row.clone()],format));ui.close_menu();}
                    }
                    if !list.is_empty(){
                        for (format,label) in [(Format::Csh,"当前列表 · CSH"),(Format::Json,"当前列表 · 原生")]{
                            if ui.button(label).clicked(){
                                task=Some(Task::Save(list.iter().map(|r|(*r).clone()).collect(),format));ui.close_menu();
                            }
                        }
                    }
                });
            });
        }
        drop(list);drop(favorites);
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.paths.prefs.keep_colors,"保留原颜色");
            if !stock&&row.is_some(){
                ui.add(egui::TextEdit::singleline(&mut s.title).desired_width(128.).hint_text("新名称").char_limit(78));
                if ui.button("重命名").clicked(){task=Some(Task::Rename);}
                ui.add(egui::TextEdit::singleline(&mut s.folder).desired_width(114.).hint_text("分组名称").char_limit(78));
                if ui.button("移入分组").clicked(){task=Some(Task::Move);}
            }
        });
        match task{
            Some(Task::Choose(id,apply))=>{
                if let Some(item)=s.library.rows.iter().find(|r|r.id==id){s.title.clone_from(&item.name);s.folder.clone_from(&item.folder);}
                self.paths.prefs.current_preset=id;return apply;
            }
            Some(Task::Favorite(id)) if s.ready=>{
                if let Some(i)=s.library.favorites.iter().position(|item|*item==id){s.library.favorites.remove(i);}
                else{s.library.favorites.push(id);}
                s.changed();
            }
            Some(Task::Duplicate)=>if let Some(mut p)=row{
                p.name=format!("{} 副本",p.name.chars().take(74).collect::<String>());
                p.folder=presets::MINE.into();
                match s.library.extend(vec![p]){
                    Ok(())=>{
                        if let Some(item)=s.library.rows.last(){self.paths.prefs.current_preset=item.id.clone();s.title.clone_from(&item.name);}
                        s.group.clear();s.query.clear();s.changed();
                    }
                    Err(e)=>s.error=e,
                }
            }
            Some(Task::Delete)=>{
                s.library.rows.retain(|p|&p.id!=id);s.library.favorites.retain(|p|p!=id);
                self.paths.prefs.current_preset.clear();s.changed();
            }
            Some(Task::Rename)=>if let Some(row)=s.library.rows.iter_mut().find(|p|&p.id==id)&&!s.title.trim().is_empty(){
                row.name=s.title.trim().into();s.changed();
            }
            Some(Task::Move)=>if let Some(row)=s.library.rows.iter_mut().find(|p|&p.id==id)&&!s.folder.trim().is_empty(){
                row.folder=s.folder.trim().into();
                if !s.library.folders.contains(&row.folder){s.library.folders.push(row.folder.clone());}
                s.group.clear();s.changed();
            }
            Some(Task::Add)=>self.paths.show_dialog(Dialog::define()),
            Some(Task::Reload)=>if s.ready{s.changed();}else{self.ensure_presets();},
            Some(Task::Open)=>self.import_presets(),
            Some(Task::Save(rows,format))=>self.export_presets(rows,format),
            _=>{}
        }
        false
    }
}
