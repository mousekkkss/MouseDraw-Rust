use super::browser::primary;
use super::*;

fn kind_picker(ui: &mut Ui, kind: &mut Kind) {
    ui.horizontal_wrapped(|ui| {
        for k in Kind::ALL {
            if k != Kind::Brush && (k != Kind::Frame || *kind == Kind::Frame) {
                ui.selectable_value(kind, k, k.name());
            }
        }
    });
}
fn folder_picker(
    ui: &mut Ui,
    book: &Book,
    selection: &mut String,
    editable: Option<&str>,
    multiple: bool,
) {
    let name = if selection == "-" {
        "保留各自位置".into()
    } else if selection.is_empty() {
        "未分组".into()
    } else {
        book.chain(selection)
            .unwrap_or_default()
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    };
    egui::ComboBox::from_id_salt("material-folder-selector")
        .width(ui.available_width().min(310.))
        .selected_text(name)
        .show_ui(ui, |ui| {
            if multiple {
                ui.selectable_value(selection, "-".into(), "保留各自位置");
            }
            ui.selectable_value(
                selection,
                String::new(),
                if editable.is_some() {
                    "根目录"
                } else {
                    "未分组"
                },
            );
            for f in &book.folders {
                let path = book.chain(&f.id).unwrap_or_default();
                if path.iter().any(|f| Some(f.id.as_str()) == editable) {
                    continue;
                }
                let label = path
                    .iter()
                    .map(|f| f.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" / ");
                ui.selectable_value(selection, f.id.clone(), label);
            }
        });
}
impl Shelf {
    fn update_folders(&mut self) {
        for card in &mut self.cards {
            card.update(&self.book);
        }
        self.changed = true;
        self.dirty = true;
    }
    fn finish_form(&mut self, form: &Form) -> Result<()> {
        match form {
            Form::Card {
                ids,
                title,
                keywords,
                kind,
                folder,
                replace,
            } => {
                let single = ids.len() == 1;
                let name = clean(title);
                if single && name.is_empty() {
                    return Err("请填写素材名称".into());
                }
                let labels = tags(keywords);
                for id in ids {
                    let Some(&index) = self.results.by_id.get(id) else {
                        continue;
                    };
                    let item = &self.cards[index];
                    let mark = self.book.mark(id);
                    if single {
                        mark.name = (name != item.meta.name).then(|| name.clone());
                        if item.origin != Origin::Brush {
                            mark.kind = (*kind != item.meta.kind).then_some(*kind);
                        }
                    }
                    if folder != "-" {
                        mark.folder = (!folder.is_empty()).then(|| folder.clone());
                    }
                    if *replace {
                        mark.tags = Some(labels.clone());
                    } else if !labels.is_empty() {
                        mark.tags =
                            Some(tags(&format!("{} {}", item.keywords.join(" "), keywords)));
                    }
                }
                self.updated(ids);
                self.notice(format!("已更新 {} 项素材", ids.len()));
            }
            Form::Folder { id, name, parent } => {
                let key = self.book.folder(id.as_deref(), parent, name)?;
                self.update_folders();
                self.scope(Scope::Folder(key));
                self.notice("文件夹已保存");
            }
            Form::RemoveFolder(id) => {
                self.book.dissolve(id);
                self.update_folders();
                self.scope(Scope::All);
                self.notice("文件夹已解散，素材已移回上级");
            }
            Form::Hide(ids) => {
                self.mark(ids, |m| m.hidden = true);
                self.notice("可从「隐藏的素材」恢复显示");
            }
            Form::Delete(ids) => self.move_trash(ids, true)?,
            Form::Purge(id) => self.prepare_purge(id)?,
            Form::Reset(ids) => {
                for id in ids {
                    if !self.book.marks.get(id).is_some_and(|m| m.deleted) {
                        self.book.marks.remove(id);
                    }
                }
                self.updated(ids);
                self.notice("已恢复原属性，使用记录仍保留");
            }
            Form::ConfirmClearRefs => self.target(Action::ClearRefs),
            Form::Parts => {
                if !self.parts.iter().any(|v| v.marked) {
                    return Err("请至少选择一张贴图".into());
                }
                self.target(Action::RegisterParts);
            }
            Form::Capture => {}
        }
        Ok(())
    }
    pub(super) fn form_ui(&mut self, ctx: &Context) {
        let Some(mut form) = self.form.take() else {
            return;
        };
        let mut save = false;
        let mut dismiss = false;
        let width = (ctx.screen_rect().width() - 58.).clamp(210., 446.);
        let h = (ctx.screen_rect().height() - 78.).max(140.);
        egui::Modal::new("material-edit".into()).show(ctx,|ui|{
            ui.set_width(width);
            egui::ScrollArea::vertical().max_height(h).show(ui,|ui|{
                ui.spacing_mut().item_spacing.y=9.;
                match &mut form{
                    Form::Parts=>{
                        ui.heading("选择要登记的贴图");
                        ui.horizontal(|ui|{
                            if ui.button("全选").clicked(){for p in &mut self.parts {p.marked=true;}}
                            if ui.button("取消全选").clicked(){for p in &mut self.parts {p.marked=false;}}
                        });
                        for (i,part) in self.parts.iter_mut().enumerate(){ui.push_id(i,|ui|part.show(ui));}
                    }
                    Form::Card{ids,title,keywords,kind,folder,replace}=>{
                        if ids.len()==1 {
                            ui.heading("编辑素材");
                            ui.label("名称");
                            ui.add(egui::TextEdit::singleline(title).char_limit(120).desired_width(width-12.));
                            if *kind!=Kind::Brush {kind_picker(ui,kind);}
                        }else{
                            ui.heading(format!("批量整理 · {} 项",ids.len()));
                            ui.checkbox(replace,"替换已有标签");
                        }
                        ui.label("标签");
                        ui.add(egui::TextEdit::multiline(keywords).hint_text("用逗号或空格分隔标签").char_limit(1800).desired_rows(2).desired_width(width-12.));
                        ui.label("移至文件夹");
                        folder_picker(ui,&self.book,folder,None,ids.len()>1);
                    }
                    Form::Folder{id,name,parent}=>{
                        ui.heading(if id.is_some(){"编辑文件夹"}else{"新建文件夹"});
                        ui.add(egui::TextEdit::singleline(name).hint_text("文件夹名称").char_limit(120));
                        ui.label("上级文件夹");
                        folder_picker(ui,&self.book,parent,id.as_deref(),false);
                    }
                    Form::RemoveFolder(_)=>{
                        ui.heading("解散文件夹？");
                        ui.label("其中的素材和子文件夹将移至上一级。");
                    }
                    Form::Hide(ids)=>{
                        ui.heading(format!("隐藏 {} 项素材？",ids.len()));
                        ui.label("原始文件会保留，可从左侧的「隐藏的素材」恢复。");
                    }
                    Form::Delete(ids)=>{
                        ui.heading(format!("将 {} 项素材移到回收站？",ids.len()));
                        for id in ids.iter().take(3) {
                            if let Some(&i)=self.results.by_id.get(id) {
                                ui.add(egui::Label::new(&self.cards[i].title).truncate());
                            }
                        }
                        if ids.len()>3 {ui.small(format!("另有 {} 项",ids.len()-3));}
                        ui.label("可从素材库的回收站恢复。对应的悬浮参考图会收起，画稿、笔刷库和来源文件会保留。");
                    }
                    Form::Purge(id)=>{
                        ui.heading("永久删除这项素材？");
                        if let Some(&i)=self.results.by_id.get(id) {
                            ui.strong(&self.cards[i].title);
                        }
                        ui.label("将删除本机素材库里的原图副本、预览和分类记录，无法撤销。外部原文件和已置入画稿的内容会保留。");
                    }
                    Form::Reset(ids)=>{
                        ui.heading(format!("重置 {} 项素材的属性？",ids.len()));
                        ui.label("恢复原名称、分类和标签，取消文件夹分配、收藏与隐藏。原图及使用记录会保留。");
                    }
                    Form::ConfirmClearRefs=>{
                        ui.heading("收起所有参考图？");
                        ui.label("素材仍然保存在本机。");
                    }
                    Form::Capture=>{
                        ui.heading("登记素材");
                        ui.add(egui::TextEdit::singleline(&mut self.title).hint_text("素材名称").char_limit(120));
                        kind_picker(ui,&mut self.kind);
                        ui.checkbox(&mut self.trim,"裁除透明边缘");
                        ui.label("从当前工程创建");
                        ui.horizontal_wrapped(|ui|{
                            for (capture,label) in [(Capture::Layer,"当前图层"),(Capture::Visible,"可见画面"),(Capture::Selection,"当前选区")]{
                                if ui.add_enabled(!clean(&self.title).is_empty() && (capture!=Capture::Selection || self.has_selection),
                                    egui::Button::new(label)).clicked(){
                                    self.target(Action::Capture(capture));dismiss=true;
                                }
                            }
                        });
                        if self.has_embedded && ui.button("取回当前层的内嵌原图").clicked(){
                            self.target(Action::Embedded);dismiss=true;
                        }
                        ui.separator();
                        ui.label("从笔刷贴图创建");
                        ui.horizontal_wrapped(|ui|{
                            if ui.button("笔尖").clicked(){self.target(Action::Extract(false));dismiss=true;}
                            if ui.button("纸纹").clicked(){self.target(Action::Extract(true));dismiss=true;}
                        });
                        ui.separator();
                        if ui.button("从文件导入此类素材…").clicked(){self.target(Action::Browse(Next::Image));dismiss=true;}
                        ui.small("支持旧版素材包（MDASSETS 或 ZIP）、PNG、JPEG、WebP、BMP、GIF 首帧、素材文件、分类簿、素材备份和 TOOL、SUT、SUTG、LAYER 普通贴图。");
                    }
                }
                if self.error {ui.colored_label(color(ui).accent,&self.message);}
                ui.separator();
                ui.horizontal(|ui|{
                    if ui.button("取消").clicked(){dismiss=true;}
                    let label=match form{Form::Delete(_)=>"移到回收站",Form::Purge(_)=>"永久删除",_=>"确定"};
                    if !matches!(form,Form::Capture) && primary(ui,label,101.).clicked(){save=true;}
                });
            });
        });
        if save {
            match self.finish_form(&form) {
                Ok(()) => dismiss = true,
                Err(error) => self.fail(error),
            }
        }
        if !dismiss {
            self.form = Some(form);
        } else if !save {
            self.parts.clear();
        }
    }
}
