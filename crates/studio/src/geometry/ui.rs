use super::*;
use widgets::{icon,sep,color};
use frame::local;
use egui::{DragValue,Sense,StrokeKind};

pub(super) fn interpolation(ui:&mut Ui,k:&mut Kernel,area:bool){
    let label=|v:Kernel|if !area{match v{
        Kernel::Nearest=>"邻近 · 像素",Kernel::Linear=>"双线性",Kernel::Lanczos=>"高质量",_=>"自动",
    }}else{v.name()};
    egui::ComboBox::from_id_salt("interpolation").width(95.).selected_text(label(*k)).show_ui(ui,|ui|{
        for choice in [Kernel::Cubic,Kernel::Nearest,Kernel::Linear,Kernel::Lanczos,Kernel::Area]{
            if area||choice!=Kernel::Area{ui.selectable_value(k,choice,label(choice));}
        }
    }).response.on_hover_text("插值");
}
pub(super) fn anchor(ui:&mut Ui,current:&mut tx::Pt,side:f32){
    let (r,hit)=ui.allocate_exact_size(Vec2::splat(side),Sense::click());
    let c=color(ui);
    if hit.clicked()&&let Some(at)=hit.interact_pointer_pos(){
        let uv=(at-r.min)/side;
        *current=[uv.x,uv.y].map(|u|f64::from((3.*u).floor().clamp(0.,2.))*0.5);
    }
    let nine=r.shrink(2.);let cell=nine.width()/3.;
    for i in 0..9{
        let x=i%3;let y=i/3;let selected=*current==[x as f64*0.5,y as f64*0.5];
        let rect=Rect::from_min_size(nine.min+vec2(x as f32,y as f32)*cell,Vec2::splat(cell)).shrink(1.);
        ui.painter().rect(rect,0.5,if selected{c.accent}else{c.field},Stroke::new(0.9,if selected{c.accent}else{c.sub}),StrokeKind::Inside);
    }
    hit.on_hover_text("变换参考点");
}
fn mutate(ui:&mut Ui,label:&str,v:&mut f64,limit:f64,unit:&str)->bool{
    ui.label(label);
    ui.add(DragValue::new(v).range(-limit..=limit).speed(0.1).max_decimals(2).suffix(unit)).changed()
}
fn affine(ui:&mut Ui,s:&mut Session,p:&mut Settings,side:f32){
    let f=&mut s.frame.affine;let rect=s.frame.rect;
    if icon(ui,Icon::Crosshair,"显示参考点",p.pivot,side).clicked(){p.pivot=!p.pivot;}
    let mut pivot=f.pivot;
    anchor(ui,&mut pivot,side.max(29.));
    if f.pivot!=pivot{f.pivot_to(rect,pivot);}
    if icon(ui,Icon::Move,"使用相对位置",s.relative,side).clicked(){s.relative=!s.relative;}
    let origin=if s.relative{[0.;2]}else{local(f.pivot,rect)};
    for (i,name) in ["X","Y"].into_iter().enumerate(){
        let mut v=f.shift[i]+origin[i];
        if mutate(ui,name,&mut v,262144.,""){f.shift[i]=v-origin[i];}
    }
    sep(ui,side*0.64);
    for (i,name) in ["宽","高"].into_iter().enumerate(){
        if i==1&&icon(ui,if p.linked{Icon::Link2}else{Icon::Unlink2},"保持宽高比",p.linked,side).clicked(){p.linked=!p.linked;}
        let mut v=f.size[i]*100.;
        if mutate(ui,name,&mut v,32000.,"%")&&v!=0.{
            let value=v/100.;
            if p.linked{f.size[1-i]*=(value/f.size[i]).abs();}
            f.size[i]=value;
        }
    }
    mutate(ui,"旋转",&mut f.turn,65536.,"°");
    mutate(ui,"倾斜",&mut f.shear,89.5,"°");
    if icon(ui,Icon::FlipHorizontal2,"水平翻转",false,side).clicked(){f.size[0]*=-1.;}
    if icon(ui,Icon::FlipVertical2,"垂直翻转",false,side).clicked(){f.size[1]*=-1.;}
    f.normalize();
}
fn warp(ui:&mut Ui,s:&mut Session){
    match s.frame.mode{
        Mode::Free=>return,
        Mode::Puppet=>{
            ui.label("刚度");
            ui.add(egui::Slider::new(&mut s.frame.stiffness,0.0..=1.).max_decimals(2));
            if ui.add_enabled(!s.frame.pins.is_empty(),egui::Button::new("移除图钉")).clicked(){
                let i=s.selected.take().unwrap_or(usize::MAX).min(s.frame.pins.len()-1);
                s.frame.pins.remove(i);
            }
        }
        Mode::Grid|Mode::Planes=>{
            let (mut x,mut y)=(s.frame.grid.columns,s.frame.grid.rows);
            ui.label("列");ui.add(DragValue::new(&mut x).range(1..=12));
            ui.label("行");ui.add(DragValue::new(&mut y).range(1..=12));
            if (x,y)!=(s.frame.grid.columns,s.frame.grid.rows){s.frame.change_grid(x,y);s.selected=None;}
            if s.frame.mode==Mode::Grid{ui.checkbox(&mut s.frame.smooth,"平滑网格");}
            else if ui.button("拉直垂直线").clicked(){
                let g=&mut s.frame.grid;
                for x in 0..=g.columns{
                    let at=(0..=g.rows).map(|y|g.destination[y*(g.columns+1)+x][0]).sum::<f64>()/(g.rows+1) as f64;
                    for y in 0..=g.rows{g.destination[y*(g.columns+1)+x][0]=at;}
                }
            }
        }
        Mode::Corner|Mode::Distort=>{
            for (i,label) in ["左上","右上","右下","左下"].into_iter().enumerate(){
                if ui.selectable_label(s.selected==Some(i),label).clicked(){s.selected=Some(i);}
            }
        }
    }
    let at=s.selected.unwrap_or(0);
    let p=match s.frame.mode{
        Mode::Corner|Mode::Distort=>s.frame.corners.get_mut(at),
        Mode::Puppet=>s.frame.pins.get_mut(at).map(|pin|&mut pin.target),
        Mode::Grid|Mode::Planes=>s.frame.grid.destination.get_mut(at),
        _=>None,
    };
    if let Some(p)=p{
        sep(ui,22.);
        mutate(ui,"X",&mut p[0],262144.,"");
        mutate(ui,"Y",&mut p[1],262144.,"");
    }else if s.frame.mode==Mode::Puppet{ui.label("轻点添加图钉，拖动调整位置");}
}
fn active_bar(ui:&mut Ui,s:&mut Session,settings:&mut Settings,side:f32,now:f64)->Option<bool>{
    if s.committing{ui.spinner();ui.label("正在应用变换…");return None;}
    let mut action=None;
    let before=s.frame.clone();let prior=s.options.kernel;
    let height=side.max(29.);
    let width=(ui.available_width()-side*2.-18.).max(105.);
    let narrow=width<805.;
    ui.spacing_mut().item_spacing.x=5.;
    egui::ScrollArea::horizontal().id_salt("transform-strip").max_width(if narrow{(width-21.).max(90.)}else{width})
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                ui.set_height(height);
                ui.spacing_mut().interact_size.y=if side>=35.{38.}else{25.};
                ui.menu_button(title(s),|ui|{
                    if s.frame.mode==Mode::Free{
                        ui.checkbox(&mut settings.linked,"保持宽高比");
                        ui.checkbox(&mut settings.pivot,"显示参考点");
                        ui.separator();
                        for (name,d) in [("旋转 180°",180.),("顺时针旋转 90°",90.),("逆时针旋转 90°",-90.)]{
                            if ui.button(name).clicked(){s.frame.affine.turn+=d;ui.close_menu();}
                        }
                        ui.separator();
                    }
                    for mode in Mode::MODES{
                        if ui.selectable_label(s.frame.mode==mode,mode.title()).clicked(){
                            s.choose_mode(mode,false);ui.close_menu();
                        }
                    }
                    ui.separator();
                    if ui.button("还原变换").clicked(){s.frame=Frame::new(s.frame.mode,s.frame.source_rect());s.selected=None;ui.close_menu();}
                    if ui.button("取消变换    Esc").clicked(){action=Some(false);ui.close_menu();}
                    if ui.button("应用变换    Enter").clicked(){action=Some(true);ui.close_menu();}
                });
                if s.frame.mode==Mode::Free{affine(ui,s,settings,side);}else{warp(ui,s);}
                interpolation(ui,&mut s.options.kernel,false);
                if icon(ui,Icon::RotateCcw,"还原变换",false,side).clicked(){
                    s.frame=Frame::new(s.frame.mode,s.frame.source_rect());s.selected=None;
                }
                if icon(ui,Icon::Eye,"查看原始图层",s.comparison,side).clicked(){s.comparison=!s.comparison;}
                if s.precise.is_some()||s.preparing.is_some(){ui.spinner();}
            });
        });
    if narrow {
        let (r,h)=ui.allocate_exact_size(vec2(16.,height),egui::Sense::hover());
        crate::dock::chrome::glyph(ui,r,Icon::ChevronsLeftRight,15.,color(ui).sub);
        h.on_hover_text("左右滑动以查看全部变换参数");
    }
    if s.frame!=before||prior!=s.options.kernel{
        if prior!=s.options.kernel{settings.kernel=s.options.kernel;s.draft=None;}
        if ui.input(|i|i.pointer.any_down()){s.drag_change.get_or_insert(before);}
        else{s.remember(before);}
        s.changed(now);
    }
    if ui.input(|i|!i.pointer.any_down())&&let Some(start)=s.drag_change.take(){s.remember(start);}
    if icon(ui,Icon::X,"取消变换  Esc",false,side).clicked(){action=Some(false);}
    if icon(ui,Icon::Check,"应用变换  Enter",true,side).clicked(){action=Some(true);}
    action
}

impl Desk{
    pub fn geometry_options(&mut self,ui:&mut Ui,mobile:bool)->bool{
        let side=if mobile{40.}else{28.};
        if let Some(begin)=&self.geometry.begin{
            if self.now-begin.started>0.12{ui.spinner();}
            ui.label("自由变换");
            if icon(ui,Icon::X,"取消",false,side).clicked(){self.geometry_cancel();}
            return true;
        }
        if let Some(s)=&mut self.geometry.session&& !s.move_tool{
            match active_bar(ui,s,&mut self.geometry.settings,side,self.now){
                Some(true)=>{self.transform_accept();}
                Some(false)=>{self.geometry_cancel();}
                _=>{}
            }
            return true;
        }
        if self.input.extra!=Some(264){return false;}
        let g=&mut self.geometry;
        let p=&mut g.settings;
        if mobile&&icon(ui,Icon::ArrowLeft,"退出移动",false,side).clicked(){self.input.clear_tools();return true;}
        ui.checkbox(&mut p.auto,"自动选择");
        egui::ComboBox::from_id_salt("pick-group").width(62.).selected_text(if p.group{"组"}else{"图层"}).show_ui(ui,|ui|{
            ui.selectable_value(&mut p.group,false,"图层");ui.selectable_value(&mut p.group,true,"组");
        });
        if icon(ui,Icon::Settings2,"自动选择设置",false,side).clicked(){g.options=Some(*p);}
        if ui.button("自由变换").clicked(){self.geometry_command(45);}
        true
    }
    pub fn geometry_ui(&mut self,ctx:&egui::Context){
        if self.gallery.open{return;}
        if self.geometry.regions.open(){self.regions_ui(ctx);return;}
        if self.geometry.page_open(){self.page_ui(ctx);return;}
        if self.creative_transform_ui(ctx){return;}
        let overlay=self.focus||self.shell.active_layout!=crate::shell::Mode::Desktop;
        if overlay&&(self.geometry.active()||self.input.extra==Some(264))&&!self.geometry.modal(){
            let view=self.view.rect;
            let floating=matches!(self.shell.active_layout,crate::shell::Mode::Sketch|crate::shell::Mode::Float);
            let top=if !self.focus&&floating{if self.projects.tabs.is_empty(){59.}else{104.}}else{7.};
            let width=if self.geometry.active(){view.width()-26.}else{(view.width()-26.).min(408.)};
            if width>120.{
                egui::Area::new("floating-transform-bar".into()).order(egui::Order::Middle)
                    .movable(false).fixed_pos(pos2(view.center().x-width*0.5,view.top()+top)).show(ctx,|ui|{
                        egui::Frame::popup(ui.style()).inner_margin(4).show(ui,|ui|{
                            ui.set_width(width-8.);ui.set_height(42.);
                            ui.horizontal_centered(|ui|{self.geometry_options(ui,true);});
                        });
                    });
            }
        }
        if let Some(mut cfg)=self.geometry.options.take(){
            let answer=egui::Modal::new("auto-select-options".into()).show(ctx,|ui|{
                ui.set_width(305f32.min(ctx.screen_rect().width()-50.).max(180.));
                ui.heading("自动选择设置");ui.separator();
                ui.checkbox(&mut cfg.auto,"自动选择图层");
                ui.checkbox(&mut cfg.group,"选择所在组");
                ui.checkbox(&mut cfg.locked,"包括锁定图层");
                ui.checkbox(&mut cfg.integer,"移动时对齐整数像素");
                ui.checkbox(&mut cfg.outline,"悬停预览图层轮廓");
                ui.add(egui::Slider::new(&mut cfg.threshold,1..=255).text("不透明度阈值"));
                ui.separator();
                ui.horizontal(|ui|{
                    if ui.button("恢复默认").clicked(){cfg=Default::default();}
                    if ui.button("取消").clicked(){return Some(false);}
                    if ui.button("确定").clicked(){return Some(true);}
                    None
                }).inner
            });
            if answer.inner==Some(true){self.geometry.settings=cfg;}
            else if answer.inner.is_none()&&!answer.should_close(){self.geometry.options=Some(cfg);}
        }
        if self.geometry.restore{
            let result=egui::Modal::new("restore-before-crop".into()).show(ctx,|ui|{
                ui.heading("恢复裁剪前工程");
                ui.label("将恢复裁剪前的图层、选区和画布。可以通过撤销回到当前状态。");
                ui.horizontal(|ui|if ui.button("取消").clicked(){Some(false)}
                    else if ui.button("恢复").clicked(){Some(true)}else{None}).inner
            });
            self.geometry.restore=result.inner.is_none()&&!result.should_close();
            if result.inner==Some(true){self.edit_pixels("恢复裁剪前工程",crop::restore);}
        }
    }
}
