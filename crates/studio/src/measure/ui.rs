use super::*;
use crate::display::Projection;
use egui::{ComboBox,DragValue,ScrollArea,Slider};
mod controls;
mod log;
mod preview;
mod options;

#[derive(Clone,Copy)]
enum Action{Apply,Cancel,Tool(u16),Record,Auto,Export,Marker,Straighten,Pick([u8;3],bool)}
#[derive(Clone,Copy)]
enum Move{Pan(Vec2),Line(Line,Handle),Spot(usize,Point),Count(usize,Point),Note(usize,Point)}
pub(super) struct Panel{
    pub tab:Tab,pub book:Book,pub focus:Focus,pub prefs:Preferences,pub error:String,
    source:Source,format:Format,selection:BTreeSet<usize>,hist:Option<usize>,filter:String,
    marker:Marker,preset:String,field_name:String,zoom:f32,pan:Vec2,projection:Projection,
    pan_mode:bool,moving:Option<(Move,Point)>,leg:bool,pub(super) sample_side:u32,
    action:Option<Action>,
}
fn choose<T:Copy+PartialEq>(ui:&mut Ui,id:&str,value:&mut T,items:&[(T,&str)])->bool{
    let before=*value;
    let label=items.iter().find(|(v,_)|v==value).map_or("",|v|v.1);
    ComboBox::from_id_salt(id).selected_text(label).show_ui(ui,|ui|{
        for &(v,title) in items{ui.selectable_value(value,v,title);}
    });
    *value!=before
}
fn edit_color(ui:&mut Ui,s:&mut String){
    let mut c=rgb(s).unwrap_or([255,211,48]);
    if ui.color_edit_button_srgb(&mut c).changed(){*s=hex(c);}
}
fn position(ui:&mut Ui,label:&str,p:&mut Point){
    ui.horizontal_wrapped(|ui|{
        if !label.is_empty(){ui.strong(label);}
        ui.add(DragValue::new(&mut p.x).prefix("X  ").speed(0.5).range(-1e7..=1e7));
        ui.add(DragValue::new(&mut p.y).prefix("Y  ").speed(0.5).range(-1e7..=1e7));
    });
}
impl Panel{
    pub(super) fn new(tab:Tab,book:Book,mut focus:Focus,d:&Desk,source:Source)->Self{
        focus.sync(&book);
        if !book.notes.is_empty(){focus.note.get_or_insert(0);}
        if !book.samples.is_empty(){focus.spot.get_or_insert(0);}
        let marker=Marker::new(d.editor.doc().dimensions(),&book.scale);
        Self{tab,book,focus,prefs:d.measures.prefs.clone(),error:String::new(),source,format:Format::Csv,
            selection:BTreeSet::new(),hist:None,filter:String::new(),marker,preset:String::new(),field_name:String::new(),
            zoom:1.,pan:Vec2::ZERO,projection:Default::default(),pan_mode:false,moving:None,leg:false,
            sample_side:d.shell.options.sample_side,action:None}
    }
    fn select_page(&mut self,page:Tab){
        self.tab=page;self.moving=None;self.error.clear();
        self.pan_mode=false;self.leg=false;
    }
    fn body(&mut self,ui:&mut Ui,d:&Desk,height:f32){
        ui.spacing_mut().interact_size.y=if d.android{35.}else{28.};
        ui.spacing_mut().slider_width=(ui.available_width()-135.).clamp(77.,168.);
        let width=ui.available_width();
        if self.tab==Tab::Log{self.log(ui,height);return;}
        if width>=674.{
            ui.horizontal_top(|ui|{
                let sidebar=(width*0.42).clamp(300.,430.);
                ui.vertical(|ui|{
                    ui.set_width(width-sidebar-14.);
                    self.preview(ui,d,height);
                });
                ui.vertical(|ui|{
                    ui.set_width(sidebar);
                    ScrollArea::vertical().id_salt(("measure-fields",self.tab as u8)).auto_shrink([false,false])
                        .max_height(height).show(ui,|ui|self.controls(ui,d));
                });
            });
        }else{
            ScrollArea::vertical().id_salt(("measure-small",self.tab as u8)).max_height(height).auto_shrink([false,true]).show(ui,|ui|{
                self.preview(ui,d,(height*0.44).clamp(146.,287.));
                ui.add_space(6.);
                self.controls(ui,d);
            });
        }
    }
    fn show(&mut self,ctx:&Context,d:&Desk)->Option<Action>{
        let area=ctx.screen_rect().size()-vec2(42.,42.);
        let width=area.x.clamp(190.,if self.tab==Tab::Log{1152.}else{1030.});
        let small=width<620.;
        let busy=d.measures.busy();
        let result=egui::Modal::new("measure-review".into()).show(ctx,|ui|{
            ui.set_width(width);
            ui.spacing_mut().item_spacing=vec2(6.,6.);
            let c=widgets::color(ui);
            ui.horizontal(|ui|{
                ui.heading("测量与注释");
                if width>480.{ui.weak(self.book.scale.label());}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if widgets::icon(ui,Icon::X,"取消",false,30.).clicked(){self.action=Some(Action::Cancel);}
                    if !busy&&self.tab!=Tab::Log{
                        let code=match self.tab{Tab::Samples=>243,Tab::Notes=>245,Tab::Count=>246,_=>244};
                        if ui.button(if small{"用工具"}else{"应用并切换工具"}).clicked(){self.action=Some(Action::Tool(code));}
                    }
                });
            });
            ui.add_enabled_ui(!busy,|ui|{
                let compact=["标尺","比例","计数","注释","取样","记录"];
                ui.horizontal_wrapped(|ui|{
                    ui.spacing_mut().item_spacing.x=if small{2.}else{6.};
                    ui.spacing_mut().button_padding=vec2(if small{5.}else{10.},6.);
                    for (i,page) in Tab::ALL.into_iter().enumerate(){
                        if ui.selectable_label(self.tab==page,if small{compact[i]}else{page.title()}).clicked(){self.select_page(page);}
                    }
                });
                ui.separator();
                let height=(area.y-if self.error.is_empty(){151.}else{190.}).clamp(96.,660.);
                self.body(ui,d,height);
            });
            ui.separator();
            if !self.error.is_empty(){ui.colored_label(c.accent,&self.error);}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if busy{
                    if ui.button("取消处理").clicked(){self.action=Some(Action::Cancel);}
                    ui.label(d.measures.job.as_ref().map_or("正在导出",|j|j.label));ui.spinner();
                }else{
                    let ok=egui::Button::new(egui::RichText::new("确定").color(C::WHITE)).fill(c.accent).min_size(vec2(76.,35.));
                    if ui.add(ok).clicked(){self.action=Some(Action::Apply);}
                    if ui.add_sized([66.,35.],egui::Button::new("取消")).clicked(){self.action=Some(Action::Cancel);}
                    if width>=318.&&self.tab!=Tab::Log&&ui.button("记录测量").clicked(){
                        self.source=match self.tab{Tab::Ruler|Tab::Scale=>Source::Ruler,Tab::Count=>Source::Count,_=>self.source};
                        self.action=Some(Action::Record);
                    }
                    if width>560.{ui.weak(format!("{} 条记录",self.book.log.len()));}
                }
            });
        });
        if result.should_close(){Some(Action::Cancel)}else{self.action.take()}
    }
}
impl Measures{
    pub fn release_textures(&mut self){if let Some(panel)=&mut self.dialog{panel.projection=Default::default();}}
}
impl Desk{
    pub fn measure_ui(&mut self,ctx:&Context){
        if let Some(mut panel)=self.measures.dialog.take(){
            let action=panel.show(ctx,self);
            self.measures.dialog=Some(panel);
            if let Some(a)=action{self.act_measure(a);}
        }else if let Some(job)=&self.measures.job{
            let mut cancel=false;
            egui::Area::new("measure-progress".into()).movable(false).order(egui::Order::Foreground)
                .anchor(Align2::CENTER_TOP,vec2(0.,72.)).show(ctx,|ui|{
                    egui::Frame::popup(ui.style()).show(ui,|ui|ui.horizontal(|ui|{
                        ui.spinner();ui.label(job.label);
                        cancel=widgets::icon(ui,Icon::X,"取消测量",false,32.).clicked();
                    }));
                });
            if cancel{self.measure_cancel();}
        }else if self.input.extra.is_some_and(|n|(243..=246).contains(&n))&&self.shell.active_layout!=crate::shell::Mode::Desktop&&!self.focus{
            self.measure_touch_bar(ctx);
        }
    }
    fn act_measure(&mut self,action:Action){
        if matches!(action,Action::Cancel){self.measure_cancel();return;}
        if self.measures.busy(){return;}
        let Some(panel)=self.measures.dialog.as_mut()else{return;};
        panel.error.clear();
        let focus=panel.focus;
        let source=panel.source;
        let book=panel.book.clone();
        let prefs=panel.prefs.analysis;
        match action{
            Action::Apply=>self.save_measure(book,"更新测量与注释",focus),
            Action::Cancel=>{}
            Action::Tool(code)=>self.commit_measure(book,"更新测量与注释",focus,jobs::After::Tool(code)),
            Action::Record|Action::Auto=>self.measure_record(book,source,prefs,matches!(action,Action::Auto)),
            Action::Marker=>{let marker=panel.marker.clone();self.measure_marker(book,marker,focus);}
            Action::Straighten=>{
                let Some(line)=book.line else{return;};
                let degrees=line.read(&book.scale).straighten;
                if degrees.abs()<0.0001{self.measure_error("此测量线已水平或竖直".into());return;}
                self.commit_measure(book,"设置测量线",focus,jobs::After::Straighten(degrees));
            }
            Action::Export=>{
                let rows=panel.export_rows();let format=panel.format;
                self.measure_export(rows,book.columns,format);
            }
            Action::Pick(color,background)=>{
                self.commit_measure(book,"更新颜色取样点",focus,jobs::After::Pick(color,background));
            }
        }
    }
}
