use super::*;
mod panel;
mod settings;
mod parameters;
mod batch;
pub(super) use settings::Settings;

pub(super) enum Dialog{
    Properties(Settings),
    Edit(Box<parameters::Form>),
    Delete(bool),
    Batch,
    Report,
}

fn action(ui:&mut Ui,title:&str)->bool{
    let c=widgets::color(ui);
    ui.add_sized([92.,32.],egui::Button::new(RichText::new(title).color(c.accent).strong()).fill(c.pink)).clicked()
}
fn footer(ui:&mut Ui,title:&str)->Option<bool>{
    ui.separator();
    let mut answer=None;
    ui.horizontal(|ui|{
        ui.add_space((ui.available_width()-186.).max(0.));
        if ui.add_sized([78.,32.],egui::Button::new("取消")).clicked(){answer=Some(false);}
        if action(ui,title){answer=Some(true);}
    });
    answer
}
fn sized(ui:&mut Ui,ctx:&Context,width:f32){
    ui.set_width((ctx.screen_rect().width()-52.).clamp(190.,width));
    if ctx.screen_rect().width()<600.{ui.spacing_mut().interact_size.y=32.;}
}
fn height(ctx:&Context,margin:f32)->f32{(ctx.screen_rect().height()-margin).clamp(75.,600.)}
fn notice(ui:&mut Ui,error:&str){
    if !error.is_empty(){ui.colored_label(widgets::color(ui).accent,error);}
}
fn short(value:&str,n:usize)->String{
    if value.chars().count()<=n{return value.to_owned();}
    let mut text:String=value.chars().take(n.saturating_sub(1)).collect();text.push('…');text
}
fn tag(text:&str,default:C)->C{
    if let Some(s)=text.strip_prefix('#').filter(|s|s.len()==6)&&let Ok(c)=u32::from_str_radix(s,16){
        return C::from_rgb((c>>16) as u8,(c>>8) as u8,c as u8);
    }
    default
}
fn select_recipe(ui:&mut Ui,book:&mut Book){
    let width=ui.available_width().max(100.);
    let mut next=None;
    egui::ComboBox::from_id_salt("current-action").width(width).selected_text(
        book.selected().map_or_else(||"选择动作".into(),|a|short(&format!("{}  /  {}",book.current().name,a.name),32))
    ).show_ui(ui,|ui|{
        for (s,set) in book.sets.iter().enumerate(){
            if set.items.is_empty(){continue;}
            ui.weak(&set.name);
            for (i,item) in set.items.iter().enumerate(){
                if ui.selectable_label(item.id==book.selected,&item.name).clicked(){next=Some((s,i));}
            }
        }
    });
    if let Some((s,i))=next{book.select(s,i);}
}
impl Actions{
    pub(super) fn show(&mut self,d:&mut Desk,ctx:&Context){
        if self.open&&!d.gallery.open&&!d.side_docked(){self.panel(d,ctx);}
        if self.recording()&&!self.open&&!self.busy(){
            let mut stop=false;
            egui::Area::new("actions-recording".into()).order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_TOP,vec2(0.,58.)).show(ctx,|ui|{
                    egui::Frame::popup(ui.style()).show(ui,|ui|{
                        ui.horizontal(|ui|{
                            let name=self.book.selected().map_or("录制中",|a|a.name.as_str());
                            if ui.button(RichText::new(format!("录制中  {}",short(name,14))).color(widgets::color(ui).accent)).clicked(){self.open=true;}
                            stop=ui.add_sized([58.,32.],egui::Button::new("停止")).clicked();
                        });
                    });
                });
            if stop{self.end_capture(d);}
        }
        if self.waiting.is_some(){return;}
        if self.task.is_some()||self.finishing_recording(){
            let cancel=egui::Modal::new("actions-processing".into()).show(ctx,|ui|{
                sized(ui,ctx,350.);
                ui.horizontal(|ui|{
                    ui.spinner();
                    ui.strong(self.task.as_ref().map_or("正在整理录制步骤",|t|t.label));
                });
                if let Some(state)=self.batch.progress.as_ref()&&let Ok(p)=state.try_lock()&&let Some(p)=p.as_ref(){
                    ui.add(egui::ProgressBar::new(p.done as f32/p.total.max(1) as f32).show_percentage());
                    ui.label(format!("已完成 {} / {}    成功 {}",p.done,p.total,p.succeeded));
                    ui.add(egui::Label::new(&p.current).truncate());
                }
                self.task.is_some()&&ui.add_sized([78.,31.],egui::Button::new("取消")).clicked()
            });
            if self.task.is_some()&&(cancel.inner||cancel.should_close()){self.cancel_task(d);}
            return;
        }
        if self.player.is_some(){self.prompt(d,ctx);return;}
        let Some(mut dialog)=self.dialog.take()else{return;};
        let result=egui::Modal::new("actions-form".into()).show(ctx,|ui|{
            match &mut dialog{
                Dialog::Properties(settings)=>settings.show(self,d,ui,ctx),
                Dialog::Edit(form)=>form.show(self,d,ui,ctx),
                Dialog::Delete(set)=>{
                    sized(ui,ctx,320.);
                    let name=if *set{self.book.current().name.as_str()}else{self.book.selected().map_or("",|a|a.name.as_str())};
                    ui.heading(if *set{"删除动作集"}else{"删除动作"});
                    ui.label(format!("确定删除「{}」及其全部步骤？",short(name,36)));
                    match footer(ui,"删除"){
                        Some(true)=>{
                            let index=self.book.index();
                            if *set{
                                self.book.sets.remove(index);
                                if self.book.sets.is_empty(){self.book.sets.push(Set::new("动作集"));}
                                self.book.select(index.min(self.book.sets.len()-1),0);
                            }else{
                                let key=self.book.selected.clone();
                                self.book.current_mut().items.retain(|a|a.id!=key);
                                self.book.select(index,0);
                            }
                            self.step=None;self.dirty(d);true
                        }
                        Some(false)=>true,None=>false
                    }
                }
                Dialog::Batch=>self.batch_form(d,ui,ctx),
                Dialog::Report=>self.batch_report(ui,ctx),
            }
        });
        if !result.inner&&!result.should_close(){self.dialog=Some(dialog);}
    }
    fn prompt(&mut self,d:&mut Desk,ctx:&Context){
        let Some(player)=self.player.as_mut()else{return;};
        let Some(work)=player.paused.as_mut()else{return;};
        let (i,n)=work.position();
        let paced=player.resume.is_some();
        let result=egui::Modal::new("actions-playback".into()).show(ctx,|ui|{
            sized(ui,ctx,470.);
            ui.horizontal_wrapped(|ui|{
                ui.strong(short(&player.name,24));
                ui.weak(format!("第 {} / {} 步",i+1,n));
            });
            ui.add(egui::ProgressBar::new(i as f32/n.max(1) as f32));
            egui::ScrollArea::vertical().max_height(height(ctx,160.)).show(ui,|ui|{
                let rect=ui.allocate_exact_size(vec2(ui.available_width(),(ctx.screen_rect().height()*0.27).clamp(96.,218.)),egui::Sense::hover()).0;
                let mut view=crate::View::new(work.preview().dimensions());
                view.rect=rect;view.fit();
                let mut local=ui.new_child(egui::UiBuilder::new().max_rect(rect));
                local.set_clip_rect(ui.clip_rect().intersect(rect));
                player.preview.draw(&mut local,work.preview(),&view,0,None,None);
                if let Some(step)=work.step_mut(){
                    ui.strong(&step.name);
                    if !paced{
                        if step.op["kind"]=="stop"{
                            let text=act::clean(step.op["text"].as_str().unwrap_or(""),"请检查当前结果",640);
                            ui.label(text);
                        }else{parameters::controls(ui,Arc::make_mut(&mut step.op));}
                    }
                }
            });
            let stop=work.step().is_some_and(|step|step.op["kind"]=="stop"&&step.op["resume"]==false);
            footer(ui,if paced{"立即执行"}else if stop{"到此完成"}else{"继续"})
        });
        if result.should_close()||result.inner==Some(false){self.cancel_task(d);}
        else if result.inner==Some(true)&&let Err(e)=self.resume(d,!paced){self.fail(d,e);}
    }
}
