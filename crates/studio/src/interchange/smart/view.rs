use super::*;

pub(super) enum Dialog{
    Originals(Vec<(smart::Attachment,String)>),
    Confirm(smart::Payload),
    Library(Input,Vec<PathBuf>,String),
    File(Input,PathBuf,smart::Fit,bool),
    Update(Option<PathBuf>),
    Edit,
    Leave,
}
impl Dialog{
    pub(super) fn file(kind:Input,path:PathBuf)->Self{Self::File(kind,path,smart::Fit::Small,true)}
}
enum Action{
    Close,Stay,Local(Input),File(Input,PathBuf),Apply(Input,PathBuf,smart::Fit,bool,bool),
    Edit,Return,Discard,Separate,Recover(smart::Attachment),SaveCopy,
}
fn answer(ui:&mut Ui,accept:&str,enabled:bool,positive:Action)->Action{
    ui.separator();
    let mut result=Action::Stay;
    ui.horizontal_wrapped(|ui|{
        if ui.button("取消").clicked(){result=Action::Close;}
        if panel::primary(ui,accept,enabled){result=positive;}
    });
    result
}
impl Dialog{
    fn show(&mut self,ctx:&Context)->Action{
        let mut out=Action::Stay;
        let response=egui::Modal::new("smart-object-dialog".into()).show(ctx,|ui|{
            let w=if matches!(self,Self::Library(..)){520.}else{414.};
            ui.set_width((ctx.screen_rect().width()-60.).clamp(172.,w));
            let available=(ctx.screen_rect().height()-198.).clamp(96.,390.);
            match self{
                Dialog::Originals(choices)=>{
                    panel::heading(ui,"选择内嵌原件");
                    ui.label("请选择要另存的文件，当前画布不会改变。");
                    egui::ScrollArea::vertical().max_height(available).show_rows(ui,30.,choices.len(),|ui,range|{
                        for i in range{
                            let (slot,label)=&choices[i];
                            if ui.add_sized([ui.available_width(),28.],egui::Button::new(label.as_str()).truncate())
                                .on_hover_text(label.as_str()).clicked(){out=Action::Recover(*slot);}
                        }
                    });
                    if ui.button("取消").clicked(){out=Action::Close;}
                }
                Dialog::Confirm(content)=>{
                    use smart::PayloadKind;
                    let (heading,message)=match content.kind{
                        PayloadKind::Original=>("另存内嵌原件","取回导入时保存的完整文件。当前画布的修改、裁切和显影设置不会写入这份原件。"),
                        PayloadKind::Object=>("导出智能对象内容","取回此对象中嵌入的源文件。外层的位置、变换、蒙版及图层效果不会合入。"),
                        PayloadKind::Project=>("导出智能对象内容","导出当前内嵌的 MDS 工程快照，包含内部画布的修改。外层效果和外部文件的历史版本不会合入。"),
                        PayloadKind::Pixels=>("导出缓存像素","此旧版对象只保留缓存图像。将按画布范围导出 PNG 图层像素，无法还原原始文件、画布外像素或其元数据。"),
                        PayloadKind::NativeCrop=>("另存裁剪前快照","取回当前工程裁剪或变形前的 MDS 2 快照。此后画的内容不会合入，当前画布和撤销记录保持不变。"),
                        PayloadKind::LegacyCrop=>("另存裁剪前工程","取回旧工程内保存的 MDS 1 裁剪原稿。裁剪后的笔迹不会合入，当前工程保持不变。"),
                        PayloadKind::Reference=>("另存参考图","取回旧参考板内保存的完整图片。参考板上的缩放、旋转和裁切不会改变这份文件。"),
                    };
                    panel::heading(ui,heading);
                    egui::ScrollArea::vertical().max_height(available).show(ui,|ui|{
                        ui.label(RichText::new(&content.name).strong());
                        ui.small(amount(content.data.len() as u64));
                        ui.label(message);
                        if content.kind!=PayloadKind::Pixels{
                            ui.label("文件可能含隐藏图层、其他页、相机定位或作者信息。对外分享前请核查内容。");
                        }
                        ui.small("请选择新文件名。现有文件和工程内容会保留。");
                    });
                    out=answer(ui,"另存副本…",true,Action::SaveCopy);
                }
                Dialog::Library(kind,paths,filter)=>{
                    panel::heading(ui,kind.label());
                    ui.horizontal_wrapped(|ui|{
                        ui.label("当前工程目录");
                        if ui.button("本地文件…").clicked(){out=Action::Local(*kind);}
                    });
                    ui.add(egui::TextEdit::singleline(filter).hint_text("搜索文件").desired_width(f32::INFINITY));
                    let needle=filter.trim().to_lowercase();
                    let rows=paths.iter().filter(|p|needle.is_empty()||p.file_name().unwrap_or_default()
                        .to_string_lossy().to_lowercase().contains(&needle)).collect::<Vec<_>>();
                    if rows.is_empty(){ui.label("没有可用的图片或工程，请选择本地文件。");}
                    egui::ScrollArea::vertical().max_height(available).show_rows(ui,28.,rows.len(),|ui,range|{
                        for i in range{
                            let p=rows[i];
                            let title=p.file_name().unwrap_or_default().to_string_lossy();
                            if ui.add_sized([ui.available_width(),26.],egui::Button::new(title.as_ref()).truncate()
                                .frame(false)).clicked(){out=Action::File(*kind,p.clone());}
                        }
                    });
                    ui.separator();
                    if ui.button("取消").clicked(){out=Action::Close;}
                }
                Dialog::File(kind,path,fit,keep)=>{
                    panel::heading(ui,kind.label());
                    ui.strong(path.file_name().unwrap_or_default().to_string_lossy().as_ref());
                    egui::ScrollArea::vertical().max_height(available).show(ui,|ui|{
                        if kind.replacing(){ui.checkbox(keep,"保持原来的位置和尺寸");}
                        if !kind.replacing()||!*keep{
                            for option in smart::Fit::ALL{ui.radio_value(fit,option,option.label());}
                        }
                        if kind.linked(){
                            ui.small("保留可离线编辑的副本。本次会话可确认后重新读取所选文件。重新打开工程时需要重新定位。");
                        }else{
                            ui.small("原稿保存在工程内，修改只更新当前工程中的联动副本。");
                        }
                    });
                    out=answer(ui,if kind.replacing(){"更新内容"}else{"置入"},true,Action::Apply(*kind,path.clone(),*fit,*keep,false));
                }
                Dialog::Update(path)=>{
                    panel::heading(ui,"更新链接的内容");
                    if let Some(file)=path{
                        ui.label("将读取本次会话中选择的文件，更新所有联动副本。");
                        ui.label(file.to_string_lossy().as_ref());
                        out=answer(ui,"确认更新",true,Action::Apply(Input::Update,file.clone(),smart::Fit::Small,true,true));
                    }else{
                        ui.small("原稿仍保存在工程中。更新前请重新选择链接的文件。");
                        if ui.button("取消").clicked(){out=Action::Close;}
                    }
                    if ui.button("重新链接到文件…").clicked(){out=Action::Local(Input::Update);}
                }
                Dialog::Edit=>{
                    panel::heading(ui,"编辑链接对象");
                    ui.label("保存内部画布时会嵌入原稿并更新联动副本。源文件保持不变。");
                    out=answer(ui,"继续编辑",true,Action::Edit);
                }
                Dialog::Leave=>{
                    panel::heading(ui,"智能对象原稿");
                    ui.label("放弃本次编辑将恢复进入前的原稿，包括已自动应用的修改。");
                    if ui.button("放弃修改并返回").clicked(){out=Action::Discard;}
                    if ui.button("保留为独立工程").clicked(){out=Action::Separate;}
                    let result=answer(ui,"应用并返回",true,Action::Return);
                    if !matches!(result,Action::Stay){out=result;}
                }
            }
        });
        if response.should_close(){Action::Close}else{out}
    }
}
impl Hub{
    pub(in crate::interchange) fn ui(&mut self,d:&mut Desk,ctx:&Context)->Result<()>{
        if let Some(job)=&self.job{
            egui::Modal::new("smart-working".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    ui.spinner();ui.label(&job.label);
                    if ui.button("取消").clicked(){job.task.cancel();}
                });
            });
            return Ok(());
        }
        if self.sessions.modal(){
            egui::Modal::new("smart-saving".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{ui.spinner();ui.label("正在更新上一级工程…");});
            });
            return Ok(());
        }
        if let Some(mut prompt)=self.prompt.take(){
            if !prompt.target.matches(d){return Err(CHANGED.into());}
            match prompt.dialog.show(ctx){
                Action::Stay=>self.prompt=Some(prompt),
                Action::Local(kind)=>self.picker(d,kind),
                Action::File(kind,path)=>self.ask(d,Dialog::file(kind,path)),
                Action::Apply(kind,path,scale,keep,reuse)=>self.input(d,kind,path,scale,keep,reuse)?,
                Action::Edit=>self.edit(d)?,
                Action::Return=>self.sessions.request(d,Intent::Return)?,
                Action::Discard=>self.sessions.request(d,Intent::Discard)?,
                Action::Separate=>self.sessions.separate(d)?,
                Action::Recover(slot)=>self.original(d,slot)?,
                Action::SaveCopy=>{
                    let Dialog::Confirm(content)=prompt.dialog else{return Err(CHANGED.into());};
                    self.confirm(d,content);
                }
                Action::Close=>{}
            }
        }
        Ok(())
    }
    pub(in crate::interchange) fn toolbar(&mut self,d:&mut Desk,ctx:&Context)->Result<()>{
        if !self.child(d.projects.current.key)||d.gallery.open||d.edits.modal()||d.typography.modal()
            ||d.geometry.modal()||d.geometry.active()||d.shell.settings||d.close||d.projects.modal(){return Ok(());}
        let narrow=d.view.rect.width()<388.;
        let position=d.view.rect.center_top()+vec2(if narrow{-105.}else{-163.},7.);
        let mut action=None;
        egui::Area::new("smart-toolbar".into()).movable(false).fixed_pos(position).show(ctx,|ui|{
            egui::Frame::popup(ui.style()).inner_margin(4.).show(ui,|ui|{
                ui.spacing_mut().item_spacing.x=4.;
                ui.horizontal(|ui|{
                    if !narrow{ui.label(RichText::new("智能对象").strong());}
                    if ui.button("保存").on_hover_text("更新联动副本和主工程  Ctrl+S").clicked(){action=Some(Intent::Save);}
                    if ui.button("应用并返回").on_hover_text("返回上一级画布  Ctrl+W").clicked(){action=Some(Intent::Return);}
                    if ui.button("更多…").clicked(){self.ask(d,Dialog::Leave);}
                    if self.sessions.active(){ui.spinner();}
                });
            });
        });
        if let Some(action)=action{self.sessions.request(d,action)?;}
        Ok(())
    }
}
