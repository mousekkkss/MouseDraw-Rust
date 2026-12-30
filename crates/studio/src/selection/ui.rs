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
    pub(super) launch:Vec<u16>,pub(super) enabled:bool,pub(super) below:bool,pub(super) compact:bool,
    pub(super) follow:bool,pub(super) looks:std::collections::BTreeMap<u16,preferences::Look>,
}
pub(super) const ACTIONS:&[(u16,&str)]=&[(177,"取消选择"),(179,"反向"),(198,"扩展"),(199,"收缩"),(200,"羽化"),(203,"变换选区"),
    (204,"快速蒙版"),(207,"存储选区"),(172,"转选区图层"),(190,"不透明像素"),(196,"边界"),(197,"平滑"),
    (201,"扩大选取"),(202,"选取相似"),(206,"载入"),(354,"通道"),(335,"选择笔"),(336,"擦除选区"),(338,"移动"),
    (29,"剪切"),(30,"复制"),(31,"合并复制"),(34,"贴入选区"),(35,"贴在选区外"),(36,"清除像素"),(37,"删除选区外"),
    (38,"填前景色"),(39,"填背景色"),(42,"填充"),(43,"描边"),(110,"新建图层"),(113,"拷贝为图层"),(114,"剪切为图层"),
    (129,"图层蒙版"),(184,"色彩范围"),(185,"焦点区域"),(186,"主体"),(187,"天空"),(188,"对象"),(189,"选择并遮住"),
    (192,"载入亮度"),(193,"载入红色"),(194,"载入绿色"),(195,"载入蓝色"),(273,"魔棒"),(333,"快速选择"),(334,"对象选择")];
impl Default for Settings{
    fn default()->Self{Self{
        amount:2.,corner:Corner::Sharp,keep:false,transform:Default::default(),link:true,
        input:Input::default(),previous:false,save:Destination::New,name:String::new(),mode:Mode::Replace,calculator:Default::default(),
        quick_color:[255,0,0],quick_opacity:0.5,quick_selected:false,
        launch:vec![30,113,203,42,198,199,179,177],enabled:true,below:true,compact:false,follow:true,looks:Default::default(),
    }}
}
pub(super) fn tool_name(id:u16)->&'static str{
    match id{
        271=>"矩形选框",272=>"套索",273=>"魔棒",328=>"椭圆选框",329=>"单行选框",330=>"单列选框",
        331=>"多边形套索",332=>"磁性套索",333=>"快速选择",334=>"对象选择",335=>"选择笔",336=>"擦除选区",
        337=>"收缩选择",338=>"移动选区",_=>"选区",
    }
}
fn action_icon(id:u16,style:u8)->Icon{
    match style{
        1=>Icon::CircleDashed,2=>Icon::Copy,3=>Icon::Brush,4=>Icon::Eraser,5=>Icon::Layers,
        6=>Icon::Plus,7=>Icon::Minus,8=>Icon::Crosshair,9=>Icon::Pipette,10=>Icon::Sun,11=>Icon::Moon,12=>Icon::Scan,
        _=>match id{
            30|31=>Icon::Copy,34|35|113|114=>Icon::CopyPlus,109|110|129|172=>Icon::Layers,
            36|37|336=>Icon::Eraser,38..=43|335=>Icon::Brush,177=>Icon::X,179=>Icon::ArrowLeftRight,
            198=>Icon::Plus,199=>Icon::Minus,203=>Icon::Maximize,207=>Icon::Save,
            184=>Icon::Pipette,185..=189|204|334=>Icon::Scan,354=>Icon::SlidersHorizontal,
            190|338=>Icon::Crosshair,_=>Icon::CircleDashed
        },
    }
}
fn action_label(s:&Settings,id:u16)->&str{
    if let Some(look)=s.looks.get(&id)&&!look.label.trim().is_empty(){return look.label.trim();}
    ACTIONS.iter().find(|(code,_)|*code==id).map_or("",|(_,title)|*title)
}
fn action_cell(ui:&mut Ui,s:&Settings,id:u16,height:f32)->egui::Response{
    let label=action_label(s,id);
    let c=widgets::color(ui);
    let look=s.looks.get(&id);
    let side=height-8.;
    let width=if s.compact{side+2.}else{side+13.*label.chars().count().min(6) as f32+3.};
    let (rect,response)=ui.allocate_exact_size(vec2(width,side),Sense::click());
    let mut ink=c.text;
    if let Some([r,g,b])=look.and_then(|l|l.fill){
        ui.painter().rect_filled(rect,4.,C::from_rgb(r,g,b));
        ink=if 3*r as u32+6*g as u32+b as u32>=1510{C::BLACK}else{C::WHITE};
    }
    if response.hovered(){ui.painter().rect_filled(rect,4.,c.accent.gamma_multiply(0.2));}
    let icon=Rect::from_min_size(rect.min,Vec2::splat(side));
    crate::dock::chrome::glyph(ui,icon,action_icon(id,look.map_or(0,|l|l.symbol)),16.,ink);
    if !s.compact{
        let text: String=label.chars().take(6).collect();
        ui.painter_at(rect).text(pos2(icon.right(),rect.center().y),egui::Align2::LEFT_CENTER,text,FontId::proportional(12.),ink);
    }
    response.on_hover_text(label)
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
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let side=if mobile{40.}else{25.};
        if mobile{ui.spacing_mut().interact_size.y=side;}
        let mut next=None;
        egui::ComboBox::from_id_salt("selection-tool-list")
            .selected_text(if mobile{tool_name(code)}else{"切换工具"}).width(85.).show_ui(ui,|ui|{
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
        if ui.button("变换选区").clicked(){next=Some(203);}
        if let Some(id)=next{self.run_command(id);}
    }
    pub fn selection_ui(&mut self,ctx:&Context){
        if self.gallery.open||self.materials.modal()||self.projects.modal()||self.close||self.shell.settings||self.lan.open{return;}
        if self.selections.lab.is_some(){self.lab_window(ctx);return;}
        if !self.focus{self.channels_window(ctx);}
        if let Some(dialog)=self.selections.dialog.take(){
            if matches!(dialog,Dialog::Options|Dialog::Launcher|Dialog::Quick){self.selections.backup_options();}
            self.selection_dialog_ui(ctx,dialog);
            return;
        }
        if self.creative_selecting()&&!self.focus{
            self.creative_selection_bar(ctx);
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
            if !self.creative_active()&&self.shell.active_layout!=crate::shell::Mode::Desktop&&!self.focus&&(self.selections.tool.is_some()||self.selections.last_area.is_some()&&self.editor.doc().selection.is_some()){
                self.mobile_selection_bar(ctx);
            }
            if !self.creative_active()&&!self.selections.hidden&&self.selections.settings.enabled&&!self.focus&&self.editor.doc().selection.is_some()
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
                            toggle=widgets::icon(ui,Icon::ArrowLeft,"返回之前的工具",false,44.).clicked();
                            egui::ScrollArea::horizontal().id_salt("selection-touch-options").max_width(width-60.).show(ui,|ui|ui.horizontal(|ui|self.selection_options(ui)));
                        }else{toggle=ui.add_sized([75.,44.],egui::Button::new("选区工具").frame(false)).clicked();}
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
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let height=if mobile{52.}else{35.};
        let width=s.launch.iter().enumerate().map(|(i,&id)|{
            if i!=0&&s.looks.get(&id).is_some_and(|l|l.group){22.}
            else if s.compact{height-4.}else{height-3.+13.*action_label(s,id).chars().count().min(6) as f32}
        }).sum::<f32>().mul_add(1.,height+15.).min((view.width()-16.).max(68.));
        let anchor=self.selections.overlay.bounds().filter(|_|s.follow).map(|[a,b,c,d]|{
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
                        let mut i=0;
                        while i<s.launch.len(){
                            let id=s.launch[i];i+=1;
                            if !self.supports_command(id){continue;}
                            if action_cell(ui,s,id,height).clicked(){command=Some(id);}
                            let start=i;
                            while i<s.launch.len()&&s.looks.get(&s.launch[i]).is_some_and(|v|v.group)
                                && !s.looks.get(&s.launch[i-1]).is_some_and(|v|v.divider){i+=1;}
                            if i!=start{
                                if mobile{ui.spacing_mut().interact_size.y=44.;}
                                ui.push_id(id,|ui|ui.menu_button("…",|ui|{
                                    for &entry in &s.launch[start..i]{
                                        if self.supports_command(entry)&&ui.button(action_label(s,entry)).clicked(){
                                            command=Some(entry);ui.close_menu();
                                        }
                                    }
                                }));
                            }
                            if s.looks.get(&s.launch[i-1]).is_some_and(|l|l.divider){widgets::sep(ui,height-12.);}
                        }
                        if widgets::icon(ui,Icon::Ellipsis,"自定义选区启动器",false,height-8.).clicked(){command=Some(208);}
                    }));
                });
            });
        if let Some(code)=command{self.run_command(code);}
    }
}
