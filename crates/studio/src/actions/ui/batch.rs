use super::*;
use mousedraw_output::Format;
impl Actions{
    pub(super) fn batch_form(&mut self,d:&mut Desk,ui:&mut Ui,ctx:&Context)->bool{
        sized(ui,ctx,525.);
        ui.heading("批处理");
        ui.separator();
        let mut add=false;
        let mut clear=false;
        let mut remove=None;
        let mut selected=false;
        egui::ScrollArea::vertical().id_salt("batch-main").max_height(height(ctx,167.)).show(ui,|ui|{
            ui.strong("执行动作");
            let previous=self.book.selected.clone();
            select_recipe(ui,&mut self.book);
            selected=self.book.selected!=previous;
            if let Some(a)=self.book.selected(){
                let count=a.steps.iter().filter(|s|s.enabled&&s.available()).count();
                ui.weak(format!("执行 {count} 步，使用已保存的参数，跳过交互式确认"));
                if a.steps.iter().any(|s|s.enabled&&s.op["kind"]=="stop"&&s.op["resume"]==false){
                    ui.colored_label(widgets::color(ui).accent,"请先关闭不可继续的暂停步骤");
                }
            }
            ui.add_space(5.);
            ui.horizontal_wrapped(|ui|{
                ui.strong("源文件");
                if ui.button("添加文件…").clicked(){add=true;}
                if ui.add_enabled(!self.batch.paths.is_empty(),egui::Button::new("清空列表")).clicked(){clear=true;}
                ui.checkbox(&mut self.batch.include_current,"包括当前工程");
            });
            let total=self.batch.paths.len()+usize::from(self.batch.include_current);
            if total==0{ui.weak("请选择本机图像或工程文件，最多 500 个");}
            else{
                ui.weak(format!("已选择 {total} 个文件"));
                egui::ScrollArea::vertical().id_salt("batch-files").max_height(136.).show_rows(ui,30.,total,|ui,rows|{
                    for index in rows{
                        let local=self.batch.include_current&&index==0;
                        let file=if local{format!("{}  ·  当前工程",d.projects.current.title)}
                            else{let i=index-usize::from(self.batch.include_current);act::Item::File(self.batch.paths[i].clone()).name()};
                        ui.horizontal(|ui|{
                            let label=format!("{}   {}",index+1,file);
                            ui.add_sized([(ui.available_width()-42.).max(65.),30.],egui::Label::new(&label).truncate()).on_hover_text(label);
                            if widgets::icon(ui,Icon::X,"从列表移除",false,28.).clicked(){remove=Some(index);}
                        });
                    }
                });
            }
            ui.separator();
            ui.strong("输出到 ZIP");
            let opts=&mut self.batch.options;
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_id_salt("batch-format").selected_text(opts.target.label()).width(148.).show_ui(ui,|ui|{
                    for target in Format::ALL.into_iter().map(act::Target::Image).chain(std::iter::once(act::Target::Mds)){
                        ui.selectable_value(&mut opts.target,target,target.label());
                    }
                });
                if let act::Target::Image(f)=opts.target{
                    if f==Format::Jpeg{ui.add(egui::Slider::new(&mut opts.quality,1..=100).text("质量").suffix("%"));}
                    if !f.layered(){ui.checkbox(&mut opts.paper,"合成用纸");}
                }
            });
            ui.horizontal_wrapped(|ui|{
                let width=((ui.available_width()-103.)*0.5).max(80.);
                ui.label("前缀");ui.add(egui::TextEdit::singleline(&mut opts.prefix).desired_width(width).char_limit(32));
                ui.label("后缀");ui.add(egui::TextEdit::singleline(&mut opts.suffix).desired_width(width).char_limit(32));
            });
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut opts.counter,"添加编号");
                if opts.counter{ui.add(egui::DragValue::new(&mut opts.start).prefix("起始 ").range(0..=999999));}
                ui.checkbox(&mut opts.skip_errors,"跳过失败文件");
            });
            let source=if self.batch.include_current{d.projects.current.title.as_str()}else{
                self.batch.paths.first().and_then(|p|p.file_name()).and_then(|s|s.to_str()).unwrap_or("图像.png")
            };
            ui.add(egui::Label::new(format!("文件名示例   {}",opts.name(source,0))).truncate());
            ui.weak("每次只处理一个文件。结果自动避开同名文件，原工程保持不变。");
            notice(ui,&self.error);
        });
        if add{self.pick(d,Picker::Inputs);}
        if clear{self.batch.paths.clear();}
        if let Some(i)=remove{
            if self.batch.include_current&&i==0{self.batch.include_current=false;}
            else{self.batch.paths.remove(i-usize::from(self.batch.include_current));}
        }
        if selected{self.step=None;self.dirty(d);}
        match footer(ui,"选择位置…"){
            Some(false)=>true,
            Some(true)=>{
                let count=self.batch.paths.len()+usize::from(self.batch.include_current);
                if !(1..=act::MAX_INPUTS).contains(&count){self.fail(d,"请先添加 1 至 500 个输入文件");}
                else if !self.book.selected().is_some_and(|a|a.steps.iter().any(|s|s.enabled&&s.available())){
                    self.fail(d,"请选择含有效步骤的动作");
                }else{self.pick(d,Picker::Zip);}
                false
            }
            None=>false
        }
    }
    pub(super) fn batch_report(&mut self,ui:&mut Ui,ctx:&Context)->bool{
        let Some(report)=&self.batch.report else{return true;};
        sized(ui,ctx,493.);
        ui.heading("批处理结果");
        ui.label(format!("成功 {}    失败 {}",report.succeeded,report.records.len()-report.succeeded));
        ui.separator();
        egui::ScrollArea::vertical().max_height(height(ctx,198.)).show(ui,|ui|{
            for (i,record) in report.records.iter().enumerate(){
                ui.horizontal_wrapped(|ui|{
                    ui.weak(format!("{}",i+1));
                    ui.label(&record.input);
                    if let Some(name)=&record.output{ui.strong(format!("→  {name}"));}
                    if record.warnings>0{ui.weak(format!("{} 条兼容性提示",record.warnings));}
                });
                if let Some(error)=&record.error{notice(ui,error);}
            }
        });
        ui.separator();
        ui.weak("ZIP 内含批处理记录.json");
        action(ui,"完成")
    }
}
