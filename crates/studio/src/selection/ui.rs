use super::*;
use lucide_icons::Icon;
mod dialogs;
pub(super) enum Dialog{
    Modify(Modify),Transform,Load,Save,Launcher,Channel(Channel),Remove(Channel),Math(u16),Options,Quick,
}
#[derive(Clone,PartialEq)]
enum Destination{New,Layer(u64),Extra(usize)}
pub(super) struct Settings{
    amount:f32,corner:Corner,keep:bool,transform:Transform,link:bool,
    input:Input,previous:bool,save:Destination,name:String,mode:Mode,calculator:channels::Calculator,
    pub quick_color:[u8;3],pub quick_opacity:f32,pub quick_selected:bool,
    launch:Vec<u16>,enabled:bool,below:bool,compact:bool,
}
const ACTIONS:&[(u16,&str)]=&[(177,"取消选择"),(179,"反向"),(198,"扩展"),(199,"收缩"),(200,"羽化"),(203,"变换"),
    (204,"快速蒙版"),(207,"存储选区"),(172,"转选区图层"),(190,"不透明像素"),(196,"边界"),(197,"平滑"),
    (201,"扩大选取"),(202,"选取相似"),(206,"载入"),(354,"通道"),(335,"选择笔"),(336,"擦除选区"),(338,"移动")];
impl Default for Settings{
    fn default()->Self{Self{
        amount:2.,corner:Corner::Sharp,keep:false,transform:Default::default(),link:true,
        input:Input::default(),previous:false,save:Destination::New,name:String::new(),mode:Mode::Replace,calculator:Default::default(),
        quick_color:[255,0,0],quick_opacity:0.5,quick_selected:false,
        launch:vec![177,179,198,199,200,203,204,207],enabled:true,below:true,compact:true,
    }}
}
pub(super) fn tool_name(id:u16)->&'static str{
    match id{
        271=>"矩形选框",272=>"套索",273=>"魔棒",328=>"椭圆选框",329=>"单行选框",330=>"单列选框",
        331=>"多边形套索",332=>"磁性套索",333=>"快速选择",334=>"对象选择",335=>"选择笔",336=>"擦除选区",
        337=>"收缩选择",338=>"移动选区",_=>"选区",
    }
}
pub(super) fn modes(ui:&mut Ui,value:&mut Mode,side:f32){
    let c=widgets::color(ui);
    for (mode,tip) in [(Mode::Replace,"新建选区"),(Mode::Add,"添加 · Shift"),(Mode::Subtract,"减去 · Alt"),(Mode::Intersect,"交叉 · Shift + Alt")]{
        let (rect,hit)=ui.allocate_exact_size(Vec2::splat(side),Sense::click());
        let selected=*value==mode;
        let ink=if selected{c.accent}else{c.sub};
        let painter=ui.painter();
        let field=if selected{c.pink}else if hit.hovered(){c.hover}else{c.field};
        painter.rect_filled(rect,5.,field);
        let p=rect.center();
        let a=Rect::from_center_size(p-vec2(2.4,2.4),Vec2::splat(11.));
        let b=a.translate(vec2(5.,5.));
        if mode==Mode::Replace{
            painter.rect_stroke(Rect::from_center_size(p,Vec2::splat(14.)),2.,Stroke::new(1.5,ink),egui::StrokeKind::Inside);
        }else{
            if mode!=Mode::Intersect{painter.rect_filled(a,1.,ink);}
            else{painter.rect_stroke(a,1.,Stroke::new(1.,ink),egui::StrokeKind::Inside);}
            match mode {
                Mode::Subtract=>{painter.rect_filled(b,1.,field);painter.rect_stroke(b,1.,Stroke::new(1.,ink),egui::StrokeKind::Inside);}
                Mode::Intersect=>{painter.rect_stroke(b,1.,Stroke::new(1.,ink),egui::StrokeKind::Inside);painter.rect_filled(a.intersect(b),0.,ink);}
                _=>{painter.rect_filled(b,1.,ink);}
            }
        }
        if hit.on_hover_text(tip).clicked(){*value=mode;}
    }
}
fn number(ui:&mut Ui,name:&str,x:&mut f32,max:f32,unit:&str){
    ui.label(name);
    ui.add(egui::DragValue::new(x).range(0.0..=max).speed(if max>255.{0.5}else{0.2}).suffix(unit));
}
impl Desk{
    pub fn selection_options(&mut self,ui:&mut Ui){
        let Some(code)=self.selections.tool else{return;};
        let side=if self.android{31.}else{25.};
        let mut next=None;
        ui.menu_button(format!("{} ▾",tool_name(code)),|ui|{
            for id in [271,328,329,330,272,331,332,273,333,334,335,336,337,338]{
                if Self::selection_supports(id)&&ui.selectable_label(code==id,tool_name(id)).clicked(){
                    next=Some(id);ui.close_menu();
                }
            }
        });
        let o=&mut self.selections.options;
        if code!=338{
            modes(ui,&mut o.mode,side);widgets::sep(ui,side-5.);
            if matches!(code,333|335|336){number(ui,"大小",&mut o.diameter,1200.," px");o.diameter=o.diameter.max(1.);}
            if matches!(code,273|333|334|337){number(ui,"容差",&mut o.tolerance,255.,"");}
            if code==273{ui.checkbox(&mut o.contiguous,"连续");}
            if matches!(code,273|332..=334|337){ui.checkbox(&mut o.all_layers,"所有图层");}
            number(ui,"羽化",&mut o.feather,512.," px");
            ui.checkbox(&mut o.aa,"消除锯齿");
            if widgets::icon(ui,Icon::SlidersHorizontal,"选区工具选项",false,side).clicked(){self.selections.dialog=Some(Dialog::Options);}
        }
        if self.selections.path.is_some(){
            if widgets::icon(ui,Icon::Check,"闭合套索",false,side).clicked(){self.close_selection_path();}
            if widgets::icon(ui,Icon::X,"取消套索",false,side).clicked(){self.selection_cancel();}
        }
        if ui.small_button("变换选区").clicked(){next=Some(203);}
        if let Some(id)=next{self.selection_command(id);}
    }
    pub fn selection_ui(&mut self,ctx:&Context){
        if self.gallery.open||self.materials.modal()||self.projects.modal()||self.close||self.shell.settings||self.lan.open{return;}
        if self.selections.lab.is_some(){self.lab_window(ctx);return;}
        if !self.focus{self.channels_window(ctx);}
        if let Some(dialog)=self.selections.dialog.take(){
            self.selection_dialog_ui(ctx,dialog);
            return;
        }
        if let Some(job)=&self.selections.job{
            let title=job.title;
            let mut cancel=false;
            egui::Area::new("selection-progress".into()).movable(false).order(egui::Order::Foreground)
                .fixed_pos(self.view.rect.left_top()+vec2(8.,8.)).show(ctx,|ui|{
                egui::Frame::popup(ui.style()).inner_margin(5).show(ui,|ui|ui.horizontal(|ui|{
                    ui.spinner();ui.label(title);cancel=widgets::icon(ui,Icon::X,"取消处理",false,24.).clicked();
                }));
            });
            if cancel{self.selection_cancel();}
            return;
        }
        if self.selections.painting(){
            self.paint_banner(ctx);
        }else{
            if self.shell.active_layout!=crate::shell::Mode::Desktop&&!self.focus&&(self.selections.tool.is_some()||self.selections.last_area.is_some()&&self.editor.doc().selection.is_some()){
                self.mobile_selection_bar(ctx);
            }
            if !self.selections.hidden&&self.selections.settings.enabled&&!self.focus&&self.editor.doc().selection.is_some()
                &&self.input.contact.is_none()&&!self.selection_captured()&&self.selections.path.is_none(){
                self.launch_selection_actions(ctx);
            }
        }
    }
    fn mobile_selection_bar(&mut self,ctx:&Context){
        let view=self.view.rect;
        if !view.is_positive(){return;}
        let active=self.selections.tool.is_some();
        let width=if active{(view.width()-26.).clamp(133.,750.)}else{88.};
        let floating=matches!(self.shell.active_layout,crate::shell::Mode::Sketch|crate::shell::Mode::Float);
        let top=if floating{if self.projects.tabs_ui.visible_key().is_some()||!self.projects.tabs.is_empty(){104.}else{59.}}else{7.};
        let at=pos2(view.center().x-width*0.5,view.top()+top);
        let mut toggle=false;
        egui::Area::new("selection-touch-toolbar".into()).order(egui::Order::Middle)
            .fixed_pos(at).movable(false).show(ctx,|ui|{
                egui::Frame::popup(ui.style()).inner_margin(4).show(ui,|ui|{
                    ui.set_width(width-8.);ui.spacing_mut().item_spacing.x=4.;
                    ui.horizontal(|ui|{
                        if active{
                            toggle=widgets::icon(ui,Icon::ArrowLeft,"返回之前的工具",false,34.).clicked();
                            egui::ScrollArea::horizontal().id_salt("selection-touch-options").max_width(width-54.).show(ui,|ui|ui.horizontal(|ui|self.selection_options(ui)));
                        }else{toggle=ui.add_sized([75.,33.],egui::Button::new("选区工具").frame(false)).clicked();}
                    });
                });
            });
        if toggle{
            if active{
                self.selection_tool_reset();
                if let Some(previous)=self.selections.return_to.take(){previous.restore_tools(self);}
            }else if let Some(id)=self.selections.last_area{self.selection_command(id);}
        }
    }
    fn paint_banner(&mut self,ctx:&Context){
        let quick=self.selections.quick.is_some();
        let target=&self.selections.channels;
        let title=if quick{"快速蒙版".to_string()}
            else if let Some(c)=&target.edit{c.name.chars().take(16).collect()}
            else{["红","绿","蓝"].into_iter().enumerate().filter_map(|(i,n)|(target.bits&(1<<i)!=0).then_some(n)).collect::<Vec<_>>().join(" + ")};
        let mut done=false;let mut cancel=false;let mut setup=false;
        egui::Area::new("selection-paint-banner".into()).order(egui::Order::Middle).movable(false)
            .fixed_pos(self.view.rect.left_top()+vec2(10.,10.)).show(ctx,|ui|{
            egui::Frame::popup(ui.style()).inner_margin(5).show(ui,|ui|ui.horizontal(|ui|{
                let c=widgets::color(ui);
                ui.colored_label(c.accent,title);
                let side=if self.android{34.}else{26.};
                if quick{
                    setup=widgets::icon(ui,Icon::Settings2,"快速蒙版选项",false,side).clicked();
                    let q=self.selections.quick.as_ref().unwrap();
                    if ui.add_enabled(!q.past.is_empty(),egui::Button::new("撤销")).clicked(){self.selection_history(false);}
                    if ui.add_enabled(!self.selections.quick.as_ref().unwrap().future.is_empty(),egui::Button::new("重做")).clicked(){self.selection_history(true);}
                    cancel=widgets::icon(ui,Icon::X,"放弃快速蒙版",false,side).clicked();
                }
                done=widgets::icon(ui,Icon::Check,"结束编辑",true,side).clicked();
            }));
        });
        if setup{self.selections.dialog=Some(Dialog::Quick);}
        if cancel{self.selection_cancel();}
        if done{if quick{self.selection_finish();}else{self.end_channel_edit();}}
    }
    fn launch_selection_actions(&mut self,ctx:&Context){
        let s=&self.selections.settings;
        let view=self.view.rect;
        if !view.is_positive(){return;}
        let height=if self.android{44.}else{35.};
        let width=(s.launch.len() as f32*if s.compact{38.}else{62.}+49.).min((view.width()-16.).max(68.));
        let anchor=self.selections.overlay.bounds().map(|[a,b,c,d]|{
            let corners=self.view.corners(pos2(a as f32,b as f32),pos2(c as f32,d as f32));
            Rect::from_points(&corners).intersect(view)
        }).filter(|r|r.is_positive()).unwrap_or(view);
        let mut y=if s.below{anchor.bottom()+9.}else{anchor.top()-height-9.};
        if y+height>view.bottom(){y=anchor.top()-height-9.;}
        if y<view.top(){y=(view.bottom()-height-9.).max(view.top());}
        let x=(anchor.center().x-width*0.5).clamp(view.left(),(view.right()-width).max(view.left()));
        let mut command=None;
        egui::Area::new("selection-launcher".into()).order(egui::Order::Middle)
            .fixed_pos(pos2(x,y)).movable(false).show(ctx,|ui|{
                egui::Frame::popup(ui.style()).inner_margin(4).show(ui,|ui|{
                    ui.set_width(width-8.);
                    egui::ScrollArea::horizontal().id_salt("selection-strip").max_width(width-8.).show(ui,|ui|ui.horizontal(|ui|{
                        ui.spacing_mut().item_spacing.x=2.;
                        for id in &s.launch{
                            let Some(&(_,title))=ACTIONS.iter().find(|(code,_)|code==id)else{continue;};
                            if !self.supports_command(*id){continue;}
                            let label=if s.compact{match id{177=>"取消",204=>"蒙版",207=>"存储",172=>"图层",203=>"变换",_=>title}}else{title};
                            if ui.add_sized([32.,height-9.],egui::Button::new(label).frame(false)).on_hover_text(title).clicked(){command=Some(*id);}
                        }
                        if widgets::icon(ui,Icon::Ellipsis,"自定义选区启动器",false,height-8.).clicked(){command=Some(208);}
                    }));
                });
            });
        if let Some(code)=command{self.run_command(code);}
    }
}
