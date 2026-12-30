//! Shared generation panel. The dock follows the width of the normal right
//! sidebar. The tablet panel floats above the canvas and can be folded.
use super::*;
use crate::widgets::icon;

pub(super) const PANEL:Color32=Color32::from_rgb(35,35,38);
pub(super) const BACK:Color32=Color32::from_rgb(26,26,29);
pub(super) const CARD:Color32=Color32::from_rgb(44,44,48);
pub(super) const EDGE:Color32=Color32::from_rgb(69,69,73);
pub(super) const HIGHLIGHT:Color32=Color32::from_rgb(49,50,54);
pub(super) const ACCENT:Color32=Color32::from_rgb(192,39,62);
pub(super) const PINK:Color32=Color32::from_rgb(255,151,164);
pub(super) const MUTED:Color32=Color32::from_rgb(185,184,192);
pub(super) const ERROR:Color32=Color32::from_rgb(255,163,127);

pub(super) fn theme(ui:&mut Ui){
    if !ui.visuals().dark_mode{*ui.visuals_mut()=egui::Visuals::dark();}
    let v=ui.visuals_mut();
    v.window_fill=PANEL;v.panel_fill=PANEL;
    v.extreme_bg_color=BACK;
    v.widgets.inactive.bg_fill=HIGHLIGHT;
    v.widgets.inactive.weak_bg_fill=HIGHLIGHT;
    v.widgets.inactive.fg_stroke.color=Color32::from_gray(220);
    v.widgets.noninteractive.fg_stroke.color=Color32::from_gray(227);
    v.widgets.noninteractive.bg_stroke.color=EDGE;
    v.selection.bg_fill=Color32::from_rgb(94,48,62);
    v.selection.stroke=Stroke::new(1.3,PINK);
    ui.spacing_mut().interact_size.y=26.;
    ui.spacing_mut().item_spacing=vec2(6.,6.);
    ui.spacing_mut().button_padding=vec2(8.,4.);
    ui.spacing_mut().slider_width=(ui.available_width()-114.).clamp(64.,210.);
}
pub(super) fn primary(ui:&mut Ui,name:&str,on:bool)->Response{
    ui.add_enabled(on,egui::Button::new(RichText::new(name).strong().color(Color32::WHITE))
        .min_size(vec2(78.,31.)).fill(ACCENT).corner_radius(4.))
}
pub(super) fn inset(ui:&mut Ui,h:f32,body:impl FnOnce(&mut Ui)){
    let w=ui.available_width().min(1800.).max(1.);
    ui.allocate_ui_with_layout(vec2(w,h),egui::Layout::left_to_right(egui::Align::Center),|ui|{
        ui.set_max_width(w);
        ui.add_space(9.);
        body(ui);
    });
}
pub(super) fn card(ui:&mut Ui,title:&str,body:impl FnOnce(&mut Ui)){
    let w=ui.available_width();
    egui::Frame::new().inner_margin(10).fill(CARD).corner_radius(8).stroke(Stroke::new(1.,EDGE)).show(ui,|ui|{
        ui.set_width((w-22.).max(70.));
        if !title.is_empty(){ui.label(RichText::new(title).strong().size(13.5));ui.add_space(1.);}
        body(ui);
    });
}
pub(super) fn small(ui:&mut Ui,text:impl Into<String>){
    ui.label(RichText::new(text.into()).size(12.).color(MUTED));
}
pub(super) fn nav(ui:&mut Ui,active:bool,label:&str,w:f32)->bool{
    let text=RichText::new(label).size(13.).color(if active{PINK}else{Color32::from_gray(227)});
    ui.add_sized([w.max(26.),28.],egui::Button::new(text).fill(if active{HIGHLIGHT}else{Color32::TRANSPARENT}).corner_radius(4.).truncate()).clicked()
}

impl Room{
    pub(super) fn service_name(&self,b:&Book)->&'static str{
        if b.local(self.full).rat.is_some(){"Rat Image AI"}else{"NovelAI"}
    }
    pub(super) fn status(&self,b:&Book)->String{
        if b.local(self.full).rat.is_some(){
            if let Some(c)=&self.services.rat{
                if c.is_remote(){"配对电脑已连接"}else{"本机已连接"}
            }else{"未连接"}.into()
        }else if let Some(account)=self.services.account{format!("{} Anlas",account.balance)}
        else if self.services.transient(){"本次使用".into()}
        else if self.services.present{"密钥已保存".into()}
        else{"未设置密钥".into()}
    }
    pub(super) fn submit(&mut self,d:&Desk,b:&Book,all:bool,queue:bool,upscale:Option<Bytes>){
        let first=self.jobs.rows.len();
        let wants_rat=b.local(self.full).rat.is_some();
        self.error.clear();
        if let Err(e)=self.jobs.enqueue(d,b,&self.services,self.full,all,&self.refs,upscale){
            self.error=e;return;
        }
        self.last_action=Some(b.local(self.full).clone());
        self.info=format!("已暂存 {} 项，请逐项检查并确认",self.jobs.rows.len()-first);
        if queue||self.jobs.busy()||self.jobs.product.is_some(){
            self.page=Page::Queue;return;
        }
        if (!wants_rat&&!self.services.present&&!self.services.transient())||(wants_rat&&self.services.rat.is_none()){
            self.page=Page::Queue;
            self.services.dialog=true;
            return;
        }
        let result=self.jobs.inspect(d,&self.services,first);
        if result.is_err(){self.page=Page::Queue;}
        self.tell(result);
    }
    fn summary(&self,b:&Book)->String{
        if self.jobs.preparing(){return "正在准备发送预览…".into();}
        if let Some((s,_))=self.jobs.status(){return s;}
        if self.files.busy(){return "正在处理文件…".into();}
        if !b.failure.is_empty(){return "精修草稿未保存，点此处理".into();}
        let p=b.local(self.full);
        if self.full||p.mode==Mode::Refine{
            if let Some(f)=b.frame(self.full){
                return format!("{} · {} × {} · {} 个候选",f.name,f.area[2],f.area[3],f.candidates.len());
            }
            return "请先建立精修框".into();
        }
        if p.mode==Mode::Text{format!("{} · 普通图层 · {} × {}",p.mode.name(),p.width,p.height)}
        else{format!("{} · {} · {}%",p.source.name(),p.scope.name(),(p.result_opacity*100.).round())}
    }
    pub(super) fn tabs(&mut self,ui:&mut Ui,b:&Book){
        let tabs:&[(Page,&str)]=if self.full{
            &[(Page::Boxes,"细化框"),(Page::Generate,"设置"),(Page::Quality,"高清"),(Page::Export,"工程导出")]
        }else{
            &[(Page::Generate,"生成"),(Page::Boxes,"精修"),(Page::Queue,"队列"),(Page::History,"历史")]
        };
        let before=self.page;
        let width=ui.available_width();
        egui::Frame::new().inner_margin(2).fill(BACK).corner_radius(5).show(ui,|ui|{
            ui.spacing_mut().item_spacing.x=1.;
            ui.horizontal(|ui|{
                for &(k,title)in tabs{
                    let suffix=if k==Page::Queue&&!self.jobs.rows.is_empty(){format!(" {}",self.jobs.rows.len())}else{String::new()};
                    if nav(ui,self.page==k,&format!("{title}{suffix}"),(width-8.)/tabs.len()as f32){self.page=k;}
                }
            });
        });
        if before!=self.page{
            self.regions.cancel(None);
            self.regions.edit=self.page==Page::Boxes&&!self.full;
            self.subpage=0;
        }
        if self.page==Page::Generate{
            let labels=if self.full{["顶部","来源","提示词","参数","尺寸","回贴"]}else{["顶部","底图","提示词","参数","尺寸","回贴"]};
            // Reserve an extra ideograph for the prompt tab. On a
            // narrow dock, use two complete rows so no target is clipped.
            let columns = if width < 245. { 3 } else { 6 };
            for (row, group) in labels.chunks(columns).enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 1.;
                    ui.spacing_mut().button_padding.x = 2.;
                    let extra = if group.contains(&"提示词") { 14. } else { 0. };
                    let cell = (width - columns as f32 - extra) / columns as f32;
                    for (j, &label) in group.iter().enumerate() {
                        let i = (row * columns + j) as u8;
                        let w = if label == "提示词" { cell + extra } else { cell };
                        if nav(ui, self.subpage == i, label, w) { self.subpage = i; }
                    }
                });
            }
        }
        if !b.failure.is_empty()&&ui.button(RichText::new("保存遇到冲突 · 查看草稿").color(ERROR)).clicked(){self.restore=true;}
    }
    pub(super) fn sidebar(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui,height:f32){
        let top=ui.cursor().min.y;
        ui.set_min_height(height);
        self.tabs(ui,b);
        let show_action=matches!(self.page,Page::Boxes|Page::Generate);
        let footer=if show_action{77.}else{4.};
        let h=(height-(ui.cursor().min.y-top)-footer-12.).max(56.);
        let w=ui.available_width();
        ui.allocate_ui(vec2(w,h),|ui|{
            ui.set_max_height(h);
            egui::ScrollArea::vertical().auto_shrink([false,false]).max_height(h)
                .id_salt(("generate-nav",self.page as u8,self.subpage,self.full,b.key)).show(ui,|ui|{
                    ui.set_width(ui.available_width().max(90.));
                    ui.spacing_mut().item_spacing.y=8.;
                    if !self.error.is_empty()||!self.info.is_empty()||!b.warning.is_empty(){
                        let bad=!self.error.is_empty();
                        let message=if bad{&self.error}else if !b.warning.is_empty(){&b.warning}else{&self.info};
                        if ui.add(egui::Button::new(RichText::new(message).size(12.).color(if bad{ERROR}else{MUTED}))
                            .wrap().frame(false)).on_hover_text("关闭提示").clicked(){
                            if bad{self.error.clear();}else if !b.warning.is_empty(){b.warning.clear();}else{self.info.clear();}
                        }
                    }
                    if self.jobs.preparing(){
                        ui.horizontal(|ui|{ui.spinner();ui.label("正在检查任务");if ui.button("取消").clicked(){self.jobs.dismiss();}});
                    }
                    match self.page{
                        Page::Generate=>self.controls(d,b,ui),
                        Page::Boxes=>self.box_panel(d,b,ui),
                        Page::History=>self.history(d,b,ui),
                        Page::Queue=>self.queue(d,b,ui),
                        Page::Quality=>self.quality_ui(d,b,ui),
                        Page::Export=>self.export(d,b,ui),
                    }
                    ui.add_space(10.);
                });
        });
        if show_action{
            ui.separator();
            let summary=self.summary(b);
            let label=if self.error.is_empty(){summary.as_str()}else{self.error.as_str()};
            if ui.add_sized([w,22.],egui::Button::new(RichText::new(label).size(12.)
                .color(if self.error.is_empty(){MUTED}else{ERROR})).truncate().frame(false)).on_hover_text(label).clicked(){
                if !b.failure.is_empty(){self.restore=true;}else if !self.error.is_empty(){self.error.clear();}else{self.page=Page::Queue;}
            }
            let enabled=!self.jobs.preparing()&&!self.files.busy()&&!b.moving;
            let p=b.local(self.full);
            let title=if self.jobs.running()||self.jobs.product.is_some(){"加入待确认队列".to_owned()}
                else if self.full{if p.ordinary_layer{"生成并置入普通图层"}else{"生成当前框候选"}.to_owned()}
                else if self.page==Page::Boxes||p.mode==Mode::Refine{"生成当前精修框".into()}
                else{format!("生成并置入图层 · {}×{}",p.width,p.height)};
            let button=egui::Button::new(RichText::new(title).strong().color(Color32::WHITE))
                .min_size(vec2(w,36.)).fill(ACCENT).corner_radius(4.);
            if ui.add_enabled(enabled,button).on_hover_text("先核对输入图片、参数和费用").clicked(){
                if !self.full&&self.page==Page::Boxes{b.params.mode=Mode::Refine;}
                self.submit(d,b,false,false,None);
            }
        }
    }
    pub(super) fn floating(&mut self,d:&mut Desk,b:&mut Book,ctx:&Context){
        let screen=ctx.screen_rect();
        let docked=d.shell.active_layout==crate::shell::Mode::Desktop&&screen.width()>900.;
        let side=if docked{(screen.right()-d.view.rect.right()).clamp(334.,500.)}else{401.};
        let top=if docked{(d.view.rect.top()+38.).min(screen.bottom()-200.)}else{(screen.top()+64.).min(screen.height()*0.17)};
        let right=screen.right()-if docked{0.}else{9.};
        let bottom=screen.bottom()-if docked{30.}else{12.};
        let w=if self.collapse{155.}else{side.min((right-8.).max(140.))};
        let blocked=self.blocked()||self.regions.captured();
        let response=egui::Area::new("generation-dock".into()).movable(false).fixed_pos(pos2(right-w,top)).order(egui::Order::Middle).show(ctx,|ui|{
            ui.set_width(w);
            if blocked{ui.disable();}
            let f=egui::Frame::new().fill(PANEL).inner_margin(10).stroke(Stroke::new(1.,EDGE))
                .corner_radius(if docked{0}else{9});
            f.show(ui,|ui|{
                ui.set_width((w-22.).max(115.));
                theme(ui);
                ui.horizontal(|ui|{
                    if icon(ui,Icon::Sparkles,"展开或折叠",true,25.).clicked(){self.collapse=!self.collapse;}
                    ui.label(RichText::new(self.service_name(b)).size(14.).strong().color(PINK));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                        if icon(ui,Icon::X,"关闭面板",false,24.).clicked(){
                            if b.clean(){self.hide();}else{self.close_after_save=true;b.due=d.now;if !b.failure.is_empty(){self.restore=true;}}
                        }
                        if !self.collapse{
                            if ui.small_button(self.status(b)).clicked(){self.services.dialog=true;}
                            if icon(ui,Icon::Maximize,"独立工作台",false,24.).clicked(){self.board_mode(true);}
                        }
                    });
                });
                if !self.collapse&&self.open&&!self.full{self.sidebar(d,b,ui,(bottom-top-56.).max(124.));}
            });
        });
        self.bounds=Some(response.response.rect);
    }
}
