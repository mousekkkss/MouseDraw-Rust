use super::*;
use super::operations::Paint;
mod panel;
mod dialogs;
mod library;
mod options;

pub(super) enum Dialog{
    Settings,Panel,Library,Define{title:String,folder:String,selection:bool,keep:bool},
    Merge(Op,f64,bool),AddMask(u8),Mask{id:u64,draft:Option<Mask>},Raster(u64),Trace(f64,u16),Select(Mode,f32,bool),
    Paint(Paint),Save(String),Rename(String),Remove,Clip(f64),Transform{move_by:[f64;2],scale:[f64;2],angle:f64,copy:bool},
    Geometry(usize,Box<Primitive>),
}
impl Dialog{
    pub fn define()->Self{
        Self::Define{title:"自定形状".into(),folder:presets::MINE.into(),selection:false,keep:false}
    }
    pub fn paint(code:u16,d:&Desk)->Self{Self::Paint(Paint::new(code,d))}
    fn title(&self)->&'static str{
        match self{
            Self::Settings=>"路径与矢量线设置",Self::Panel=>"路径工作区",Self::Library=>"形状预设库",Self::Define{..}=>"定义自定形状",
            Self::Merge(..)=>"合并形状",Self::AddMask(_)=>"添加矢量蒙版",Self::Mask{..}=>"矢量蒙版属性",
            Self::Raster(_)=>"栅格化矢量图层",Self::Trace(..)=>"从选区建立工作路径",Self::Select(..)=>"从路径建立选区",
            Self::Paint(p)=>p.title(),Self::Save(_)=>"存储路径",Self::Rename(_)=>"重命名路径",Self::Remove=>"删除路径",
            Self::Clip(_)=>"剪贴路径",Self::Transform{..}=>"变换路径对象",Self::Geometry(..)=>"实时形状属性",
        }
    }
}
fn choice<T:Copy+PartialEq>(ui:&mut Ui,label:&str,current:&mut T,items:&[(T,&str)]){
    let active=items.iter().find(|(item,_)|*item==*current).map_or(label,|v|v.1);
    egui::ComboBox::from_id_salt(label).width((active.chars().count()as f32*14.+33.).max(78.))
        .selected_text(active).show_ui(ui,|ui|{
            for &(v,title) in items{ui.selectable_value(current,v,title);}
        }).response.on_hover_text(label);
}
fn number(ui:&mut Ui,title:&str,v:&mut f64,low:f64,high:f64,unit:&str){
    ui.label(title);
    ui.add(egui::DragValue::new(v).range(low..=high).speed(if high<=1.{0.005}else{0.2}).suffix(unit));
}
fn color(ui:&mut Ui,label:&str,v:&mut [u8;3]){ui.label(label);ui.color_edit_button_srgb(v);}
fn operations(ui:&mut Ui,value:&mut Option<Op>,side:f32){
    for (kind,title) in [(None,"新建形状"),(Some(Op::Add),"组合形状"),(Some(Op::Subtract),"减去顶层形状"),
        (Some(Op::Intersect),"保留相交区域"),(Some(Op::Xor),"排除重叠区域")]{
        let (rect,response)=ui.allocate_exact_size(vec2(side,side),Sense::click());
        let c=widgets::color(ui);
        let active=*value==kind;
        let ink=if active{c.accent}else{c.text};
        let surface=if active{c.pink}else if response.hovered(){c.hover}else{c.field};
        ui.painter().rect_filled(rect,4.,surface);
        let edge=Stroke::new(1.3,ink);let center=rect.center();
        let a=Rect::from_center_size(center-vec2(2.8,2.8),vec2(11.,11.));
        let b=Rect::from_center_size(center+vec2(2.8,2.8),vec2(11.,11.));
        let outline=|r|ui.painter().rect_stroke(r,1.,edge,egui::StrokeKind::Middle);
        let fill=|r,c|ui.painter().rect_filled(r,1.,c);
        match kind{
            None=>{outline(Rect::from_center_size(center,vec2(14.,14.)));}
            Some(Op::Add)=>{fill(a,ink);fill(b,ink);}
            Some(Op::Subtract)=>{fill(a,ink);fill(b,surface);outline(b);}
            Some(Op::Intersect)=>{outline(a);outline(b);fill(a.intersect(b),ink);}
            Some(Op::Xor)=>{fill(a,ink);fill(b,ink);fill(a.intersect(b),surface);}
        }
        if response.on_hover_text(title).clicked(){*value=kind;}
    }
}
impl Desk{
    pub fn paths_options(&mut self,ui:&mut Ui){
        let Some(code)=self.input.extra.filter(|v|Self::paths_tool(*v))else{return;};
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let side=if mobile{40.}else{26.};
        let mut next=None;
        let mut finish=None;
        let mut apply=false;
        ui.scope(|ui|{
            if mobile{ui.spacing_mut().interact_size.y=side;}
            let p=&mut self.paths.prefs;
            if shape_kind(code).is_some(){
                if mobile{
                    egui::ComboBox::from_id_salt("shape-choice").selected_text(SHAPES.iter().find(|s|s.0==code).map_or("形状",|s|s.1))
                        .width(86.).show_ui(ui,|ui|{
                            for &(id,label,_) in SHAPES{if ui.selectable_label(id==code,label).clicked(){next=Some(id);}}
                        });
                }
                choice(ui,"生成内容",&mut p.output,&[(Destination::Layer,"形状"),(Destination::Pixels,"像素"),(Destination::Path,"路径")]);
                if p.output!=Destination::Pixels{operations(ui,&mut p.combine,side);}
                if code==343&&ui.button("预设库").clicked(){next=Some(106);}
                if !matches!(code,339|342){
                    ui.checkbox(&mut p.fill,"填充");
                    let mut selected=if p.use_foreground{self.color}else{p.color};
                    if ui.color_edit_button_srgb(&mut selected).changed(){p.color=selected;p.use_foreground=false;}
                    ui.checkbox(&mut p.stroke,"描边");
                    ui.color_edit_button_srgb(&mut p.ink);
                }
                number(ui,"线宽",&mut p.width,0.1,2400.," px");
                if code==341{ui.label("边数");ui.add(egui::DragValue::new(&mut p.sides).range(3..=256));}
                if code==274{
                    number(ui,"圆角",&mut p.corners[0],0.,32768.," px");
                    if p.link{p.corners=[p.corners[0];4];}
                }
            }else if code==288{
                choice(ui,"钢笔模式",&mut p.pen,PENS);
                choice(ui,"钢笔目标",&mut p.pen_shape,&[(false,"路径"),(true,"形状")]);
                operations(ui,&mut p.combine,side);
                ui.checkbox(&mut p.auto,"自动增删");
                ui.checkbox(&mut p.rubber,"橡皮带");
                if self.paths.draft.is_some(){
                    if ui.button("结束").clicked(){finish=Some(false);}
                    if ui.button("闭合").clicked(){finish=Some(true);}
                    if widgets::icon(ui,Icon::X,"取消草稿",false,side).clicked(){self.paths.draft=None;}
                }
            }else if code==294{
                choice(ui,"修正方式",&mut p.action,ACTIONS);
                number(ui,"半径",&mut p.reach,1.,2048.," px");
                if matches!(p.action,Action::Width|Action::Opacity){number(ui,"修正量",&mut p.strength,0.1,100.,"");}
            }else if code==285{
                if widgets::icon(ui,Icon::Plus,"新建矢量图层",false,side).clicked(){next=Some(292);}
                let brush=&mut self.brushes[0];
                ui.label("笔径");ui.add(egui::DragValue::new(&mut brush.size).range(0.1..=2400.).speed(0.5).suffix(" px"));
                ui.checkbox(&mut p.pressure,"笔压");
                ui.checkbox(&mut p.fit_nodes,"平滑");
            }else{
                choice(ui,"框选对象",&mut p.inside,&[(false,"碰到即选"),(true,"完全框入")]);
                ui.checkbox(&mut p.handles,"显示控制点");
                if ui.button("变换").clicked(){self.paths.dialog=Some(Dialog::Transform{move_by:[0.;2],scale:[100.;2],angle:0.,copy:false});}
                if ui.button("应用样式").clicked(){apply=true;}
            }
            if widgets::icon(ui,Icon::SlidersHorizontal,"钢笔、形状与矢量线设置",false,side).clicked(){next=Some(295);}
            if widgets::icon(ui,Icon::Spline,"路径面板",self.paths.panel,side).clicked(){next=Some(414);}
        });
        if let Some(close)=finish{self.commit_pen(close);}
        if let Some(id)=next{self.paths_command(id);}
        if apply{self.style_chosen();}
    }
    pub fn paths_ui(&mut self,ctx:&Context){
        if self.gallery.open||self.projects.modal()||self.materials.modal()||self.close||self.shell.settings||
            self.selections.modal()||self.lan.open{return;}
        if let Some(dialog)=self.paths.dialog.take(){self.path_dialog(ctx,dialog);return;}
        if self.paths.panel&&!self.focus{self.path_panel(ctx);}
        if self.paths.modal(){return;}
        if let Some(job)=self.paths.job.as_ref(){
            let label=job.label;let mut cancel=false;
            egui::Area::new("paths-progress".into()).fixed_pos(self.view.rect.left_top()+vec2(8.,6.)).movable(false)
                .order(egui::Order::Foreground).show(ctx,|ui|{
                    egui::Frame::popup(ui.style()).show(ui,|ui|ui.horizontal(|ui|{
                        ui.spinner();ui.label(label);cancel=widgets::icon(ui,Icon::X,"取消操作",false,30.).clicked();
                    }));
                });
            if cancel{self.paths_cancel();}
            return;
        }
        if self.focus||self.shell.active_layout==crate::shell::Mode::Desktop||!self.input.extra.is_some_and(Self::paths_tool){return;}
        let view=self.view.rect;
        if view.width()<130.{return;}
        let width=(view.width()-24.).min(870.);
        let y=match self.shell.active_layout{crate::shell::Mode::Float|crate::shell::Mode::Sketch=>
            if !self.projects.tabs.is_empty()||self.projects.tabs_ui.visible_key().is_some(){104.}else{60.},_=>7.};
        egui::Area::new("paths-mobile".into()).fixed_pos(pos2(view.center().x-width*0.5,view.top()+y)).movable(false).show(ctx,|ui|{
            egui::Frame::popup(ui.style()).inner_margin(4).show(ui,|ui|{
                ui.set_width(width-8.);
                egui::ScrollArea::horizontal().id_salt("path-tools").max_width(width-8.)
                    .show(ui,|ui|ui.horizontal(|ui|self.paths_options(ui)));
            });
        });
    }
    fn style_chosen(&mut self){
        let prefs=self.paths.prefs.clone();let selected=self.paths.chosen.clone();
        let fg=self.path_rgb();let target=self.paths.current.clone();
        if selected.is_empty(){self.message="请选择要修改的路径对象".into();return;}
        self.path_job("应用形状样式",move|d,w|{
            let mut data=operations::source(d,&target)?;
            for i in selected{
                let c=data.items.get_mut(i).ok_or("原路径已变化")?;
                prefs.color_curve(c,fg,!c.closed);
            }
            operations::install(d,target,data,w)
        });
    }
}
