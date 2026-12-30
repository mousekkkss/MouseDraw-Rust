use super::*;

pub(in crate::actions) struct Settings{
    set:bool,edit:bool,record:bool,name:String,color:String,number:u8,ctrl:bool,alt:bool,shift:bool,tools:bool,
}
impl Settings{
    pub(in crate::actions) fn new(a:&Actions,set:bool,record:bool)->Self{
        let name=if set{format!("动作集 {}",a.book.sets.len()+1)}else{format!("动作 {}",a.book.current().items.len()+1)};
        Self{set,edit:false,record,name,color:String::new(),number:0,ctrl:false,alt:false,shift:false,tools:a.book.tools}
    }
    pub(super) fn edit(a:&Actions,set:bool)->Self{
        let mut s=Self::new(a,set,false);s.edit=true;
        if set{s.name=a.book.current().name.clone();}
        else if let Some(item)=a.book.selected(){
            s.name=item.name.clone();s.color=item.color.clone();
            s.number=item.key.rsplit_once('F').and_then(|(_,n)|n.parse().ok()).unwrap_or(0);
            s.ctrl=item.key.contains("Ctrl+");s.alt=item.key.contains("Alt+");s.shift=item.key.contains("Shift+");
        }
        s
    }
    fn key(&self)->String{
        if self.number==0{return String::new();}
        format!("{}{}{}F{}",if self.ctrl{"Ctrl+"}else{""},if self.alt{"Alt+"}else{""},if self.shift{"Shift+"}else{""},self.number)
    }
    fn apply(&mut self,a:&mut Actions,d:&mut Desk)->Result<()>{
        let name=act::clean(&self.name,"",120);
        if name.is_empty(){return Err("请输入名称".into());}
        if self.set{
            if self.edit{a.book.current_mut().name=name;}
            else{
                if a.book.sets.len()>=act::MAX_SETS{return Err("动作集数量已满".into());}
                a.book.sets.push(Set::new(&name));
                a.book.select(a.book.sets.len()-1,0);a.step=None;
            }
        }else{
            let key=self.key();
            if !key.is_empty()&&a.book.sets.iter().flat_map(|s|&s.items).any(|r|(!self.edit||r.id!=a.book.selected)&&r.key==key){
                return Err("已有动作占用此快捷键".into());
            }
            if self.record&&(d.editor.drawing()||d.paint.busy()||!d.selection_finish()){return Err("请先完成当前编辑".into());}
            if !self.edit{
                a.book.append(Recipe::new(&name))?;
                a.step=None;a.book.buttons=false;a.collapsed=false;
            }
            let item=a.book.selected_mut().ok_or("请先选择动作")?;
            item.name=name;item.color=self.color.clone();item.key=key;
            a.book.tools=self.tools;
            if self.record{a.start_capture(d)?;}
        }
        a.dirty(d);Ok(())
    }
    pub(super) fn show(&mut self,a:&mut Actions,d:&mut Desk,ui:&mut Ui,ctx:&Context)->bool{
        sized(ui,ctx,384.);
        ui.heading(match (self.set,self.edit){
            (true,true)=>"重命名动作集",(true,false)=>"新建动作集",
            (false,true)=>"动作选项",(false,false)if self.record=>"新建并录制动作",_=>"新建动作",
        });
        ui.separator();
        egui::ScrollArea::vertical().max_height(height(ctx,172.)).show(ui,|ui|{
            ui.horizontal(|ui|{
                ui.label("名称");
                ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(ui.available_width()).char_limit(120));
            });
            if !self.set{
                ui.add_space(4.);
                ui.horizontal_wrapped(|ui|{
                    ui.label("颜色");
                    let c=widgets::color(ui);
                    for (index,value) in act::COLORS.iter().enumerate(){
                        let s=if ctx.screen_rect().width()<500.{32.}else{27.};
                        let (r,hit)=ui.allocate_exact_size(vec2(s,s),egui::Sense::click());
                        let color=tag(value,c.field);
                        ui.painter().circle_filled(r.center(),s*0.32,color);
                        if index==0{ui.painter().line_segment([r.left_bottom()+vec2(6.,-6.),r.right_top()-vec2(6.,-6.)],egui::Stroke::new(1.,c.sub));}
                        if *value==self.color{
                            ui.painter().circle_stroke(r.center(),s*0.44,egui::Stroke::new(1.5,c.text));
                        }
                        if hit.clicked(){self.color=(*value).to_owned();}
                    }
                });
                ui.horizontal_wrapped(|ui|{
                    ui.label("功能键");
                    egui::ComboBox::from_id_salt("action-hotkey").width(64.).selected_text(if self.number==0{"无".to_owned()}else{format!("F{}",self.number)}).show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.number,0,"无");
                        for key in 1..=12{ui.selectable_value(&mut self.number,key,format!("F{key}"));}
                    });
                    ui.add_enabled_ui(self.number!=0,|ui|{
                        ui.checkbox(&mut self.ctrl,"Ctrl");ui.checkbox(&mut self.alt,"Alt");ui.checkbox(&mut self.shift,"Shift");
                    });
                });
                if self.number!=0{ui.weak("动作快捷键可能覆盖当前工作台的同名快捷键");}
                ui.separator();
                if !self.edit{ui.checkbox(&mut self.record,"创建后开始录制");}
                ui.checkbox(&mut self.tools,"允许录制工具笔迹");
                if self.tools{
                    ui.checkbox(&mut a.relative,"回放时按画布比例缩放笔迹");
                    ui.weak("记录压力、倾角和笔刷参数。笔尖与纹理仅保存内容标识，回放时需要本机已载入原笔刷。");
                }
            }
            notice(ui,&a.error);
        });
        match footer(ui,if self.record{"开始录制"}else if self.edit{"确定"}else{"创建"}){
            Some(false)=>true,
            Some(true)=>match self.apply(a,d){
                Ok(())=>true,Err(e)=>{a.fail(d,e);false}
            },
            None=>false
        }
    }
}
