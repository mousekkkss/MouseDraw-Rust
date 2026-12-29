use super::*;
impl Desk{
    pub fn measure_options(&mut self,ui:&mut Ui){
        let Some(code)=self.current_measure()else{return;};
        let mobile=self.shell.active_layout!=crate::shell::Mode::Desktop||self.android;
        let side=if mobile{42.}else{28.};
        ui.spacing_mut().interact_size.y=side-3.;
        let mut next=code;
        let mut command=None;
        let mut remove=false;
        let mut replacement=None;
        choose(ui,"measure-tool",&mut next,&COMMANDS);
        let m=&mut self.measures;
        if m.loading.is_some(){ui.spinner();return;}
        let (book,focus)=m.display();
        match code{
            261|243=>{
                controls::side(ui,&mut self.shell.options.sample_side);
                if code==261{
                    ui.checkbox(&mut self.shell.options.sample_all,"所有可见图层");
                    ui.checkbox(&mut self.input.pick_background,"背景色");
                }else{
                    ui.label(format!("{} / 10",book.samples.len()+book.hidden_samples.len()));
                    if let Some(i)=focus.spot&&let Some(c)=m.sampling.as_ref().and_then(|s|s.result.get(i)){
                        let [r,g,b,_]=rgba8(*c);ui.colored_label(C::from_rgb(r,g,b),hex([r,g,b]));
                    }
                }
            }
            244=>{
                let available=book.line.is_some();
                controls::report_line(ui,book,false);
                if ui.button("比例").clicked(){command=Some(249);}
                ui.add_enabled_ui(available,|ui|{
                    ui.toggle_value(&mut m.add_leg,"量角");
                    if ui.button("清除").clicked(){remove=true;}
                });
            }
            246=>{
                ui.label(format!("本组 {}    总计 {}",book.group().points.len(),book.count()));
                let mut group=book.active.clone();
                ComboBox::from_id_salt("measure-quick-group").selected_text(&book.group().name).show_ui(ui,|ui|{
                    for g in &book.groups{ui.selectable_value(&mut group,g.id.clone(),&g.name);}
                });
                if group!=book.active{let mut b=book.clone();b.active=group;replacement=Some(b);}
                if widgets::icon(ui,Icon::Plus,"新建计数组",false,side).clicked(){
                    let mut b=book.clone();match b.add_group(vec![]){Ok(())=>replacement=Some(b),Err(e)=>self.message=e}
                }
            }
            245=>{
                ui.label(format!("{} 条注释",book.notes.len()));
                ui.color_edit_button_srgb(&mut m.prefs.note_color);
            }
            _=>{}
        }
        if matches!(code,243|245|246){
            ui.toggle_value(&mut m.remove,"移除");
            if widgets::icon(ui,Icon::Minus,"删除当前标记",false,side).clicked(){remove=true;}
        }
        if matches!(code,244|246)&&ui.button("记录").clicked(){command=Some(248);}
        let edit=match code{244=>250,246=>252,245=>253,_=>254};
        if widgets::icon(ui,Icon::SlidersHorizontal,"测量选项",false,side).clicked(){command=Some(edit);}
        if ui.button("记录表").clicked(){command=Some(251);}
        if next!=code{self.run_command(next);}
        else if remove{self.edit_mark(code,None);}
        else if let Some(code)=command{self.measure_command(code);}
        else if let Some(b)=replacement{
            let focus=Focus{count:None,..self.measures.focus};
            self.save_measure(b,"切换计数组",focus);
        }
    }
    pub(super) fn measure_touch_bar(&mut self,ctx:&Context){
        let view=self.view.rect;
        if !view.is_positive(){return;}
        let width=(view.width()-22.).clamp(128.,846.);
        let floating=matches!(self.shell.active_layout,crate::shell::Mode::Sketch|crate::shell::Mode::Float);
        let offset=if floating{if self.projects.tabs_ui.visible_key().is_some()||!self.projects.tabs.is_empty(){102.}else{59.}}else{5.};
        let pos=pos2(view.center().x-width*0.5,view.top()+offset);
        egui::Area::new("measure-touch-bar".into()).order(egui::Order::Middle).fixed_pos(pos).movable(false).show(ctx,|ui|{
            egui::Frame::popup(ui.style()).inner_margin(4).show(ui,|ui|{
                ui.set_width(width-8.);
                ScrollArea::horizontal().id_salt("measure-touch").max_width(width-8.).show(ui,|ui|ui.horizontal(|ui|self.measure_options(ui)));
            });
        });
    }
}
