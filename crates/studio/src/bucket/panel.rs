use super::*;
use crate::dock::chrome::section;
use egui::{Align,Layout,Sense};
mod settings;
mod presets;

fn choose<T:PartialEq+Copy>(ui:&mut Ui,key:&str,value:&mut T,choices:&[T],name:impl Fn(T)->&'static str,width:f32){
    egui::ComboBox::from_id_salt(key).width(width).selected_text(name(*value)).show_ui(ui,|ui|{
        for &option in choices{ui.selectable_value(value,option,name(option));}
    });
}
fn opacity(ui:&mut Ui,opt:&mut Options){
    let mut n=f64::from(opt.opacity)/655.35;
    if ui.add(egui::Slider::new(&mut n,0.0..=100.).text("不透明度").suffix("%")).changed(){opt.opacity=(n*655.35).round() as u16;}
}
fn heading(ui:&mut Ui,title:&str){ui.add_space(3.);ui.strong(title);}
fn button(ui:&mut Ui,icon:Icon,label:&str)->bool{widgets::icon(ui,icon,label,false,30.).clicked()}
impl Desk{
    /// Hosted by either the desktop options strip or the scrollable touch bar.
    pub fn bucket_options(&mut self,ui:&mut Ui){
        let o=&mut self.bucket.settings.options;
        let before=*o;
        choose(ui,"bucket-mode",&mut o.mode,Mode::ALL,Mode::name,86.);
        let open=button(ui,Icon::SlidersHorizontal,"填充设置");
        let prev=ui.spacing().slider_width;
        ui.spacing_mut().slider_width=68.;
        if o.mode!=Mode::Lasso{
            choose(ui,"bucket-source",&mut o.reference,Reference::ALL,Reference::name,109.);
            if o.mode==Mode::Missed{ui.label("直径");ui.add(egui::DragValue::new(&mut o.diameter).range(1..=1200).suffix(" px"));}
            if o.mode==Mode::Point{
                ui.label("容差");ui.add(egui::DragValue::new(&mut o.tolerance).range(0..=255));
                ui.checkbox(&mut o.contiguous,"连续");
            }else{choose(ui,"bucket-match",&mut o.target,Target::ALL,Target::name,120.);}
        }
        opacity(ui,o);
        if o.gaps(){ui.label("闭隙");ui.add(egui::DragValue::new(&mut o.gap).range(0..=64).suffix(" px"));}
        ui.label("扩缩");ui.add(egui::DragValue::new(&mut o.scale).range(-128..=128).suffix(" px"));
        ui.checkbox(&mut o.aa,"抗锯齿");
        ui.spacing_mut().slider_width=prev;
        if *o!=before{self.context.request_repaint();}
        if open{self.open_bucket_settings();}
    }
}
impl Dialog{
    fn inspector(&mut self,d:&Desk,ui:&mut Ui){
        let mode=&mut self.settings.options.mode;
        let width=(ui.available_width()-8.).clamp(110.,360.);
        choose(ui,"fill-type",mode,Mode::ALL,Mode::name,width);
        if *mode==Mode::Lasso&&self.tab==Tab::Source{self.tab=Tab::Region;}
        ui.horizontal_wrapped(|ui|{
            for (tab,label) in [(Tab::Region,"区域"),(Tab::Source,"参照"),(Tab::Paint,"颜色")]{
                if tab!=Tab::Source||*mode!=Mode::Lasso{ui.selectable_value(&mut self.tab,tab,label);}
            }
        });
        ui.separator();
        ui.spacing_mut().slider_width=(ui.available_width()-143.).clamp(65.,170.);
        egui::ScrollArea::vertical().id_salt(("bucket-parameters",self.tab as u8,*mode as u8))
            .min_scrolled_height(15.).auto_shrink([false,false]).show(ui,|ui|{
                match self.tab{
                    Tab::Region=>settings::region(ui,&mut self.settings.options),
                    Tab::Source=>self.references(ui,d),
                    Tab::Paint=>settings::ink(ui,d,&mut self.settings.options),
                }
            });
    }
    pub(super) fn show(&mut self,d:&Desk,ctx:&Context)->Option<bool>{
        let c=crate::dock::chrome::Chrome::from_visuals(&ctx.style().visuals);
        let screen=ctx.screen_rect().size();
        let portrait=screen.y>screen.x*1.08&&screen.y>490.;
        let size=(screen-vec2(16.,16.)).min(vec2(1010.,if portrait{1120.}else{734.})).max(vec2(274.,260.));
        let narrow=size.x<650.;
        let stacked=portrait||narrow&&size.y>490.;
        let touch=d.android||stacked;
        let old=self.settings.options;
        let old_preset=self.preset;
        let old_refs=self.refs.clone();
        let result=egui::Modal::new("bucket-dialog".into())
            .frame(egui::Frame::new().corner_radius(9.).fill(c.sheet)).show(ctx,|ui|{
            let r=ui.allocate_exact_size(size,Sense::hover()).0;
            let heading=Rect::from_min_size(r.min,vec2(r.width(),42.));
            let foot=Rect::from_min_max(pos2(r.left(),r.bottom()-if narrow{89.}else{49.}),r.max);
            ui.painter().hline(heading.x_range(),heading.bottom(),Stroke::new(1.,c.edge));
            ui.painter().hline(foot.x_range(),foot.top(),Stroke::new(1.,c.edge));
            let mut header=section(ui,"bucket-title",heading.shrink2(vec2(10.,1.)));
            let close=header.horizontal_centered(|ui|{
                ui.strong("填充设置");
                if !narrow{ui.add_space(9.);ui.weak("FILL");}
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|button(ui,Icon::X,"关闭")).inner
            }).inner;
            let body=Rect::from_min_max(pos2(r.left()+10.,heading.bottom()+5.),pos2(r.right()-10.,foot.top()-6.));
            let mut demo=body;let mut options=body;
            if stacked{
                demo.max.y=body.top()+body.height()*0.50;
                options.min.y=demo.bottom()+10.;
                ui.painter().hline(body.x_range(),demo.bottom()+5.,Stroke::new(1.,c.edge));
            }else{
                let width=if narrow{(body.width()*0.48).clamp(169.,310.)}else{(body.width()*0.38).clamp(295.,364.)};
                options.min.x=body.right()-width;
                demo.max.x=options.left()-18.;
                ui.painter().vline(options.left()-9.,body.y_range(),Stroke::new(1.,c.edge));
            }
            let mut preview=section(ui,"bucket-preview",demo);
            self.demo(d,&mut preview,demo);
            let mut inspector=section(ui,"bucket-controls",options);
            inspector.spacing_mut().item_spacing=vec2(6.,5.);
            inspector.spacing_mut().interact_size.y=if touch{32.}else{26.};
            self.inspector(d,&mut inspector);
            let mut presets=foot.shrink2(vec2(9.,2.));
            let mut commit=presets;
            if narrow{presets.max.y=presets.top()+39.;commit.min.y=presets.bottom()+2.;}
            else{commit.min.x=commit.right()-192.;presets.max.x=commit.left()-10.;}
            let mut row=section(ui,"fill-presets",presets);
            row.spacing_mut().item_spacing.x=3.;
            self.presets(&mut row);
            if !self.error.is_empty(){
                let mut warn=section(ui,"fill-warning",Rect::from_min_max(pos2(demo.left(),demo.bottom()-28.),demo.max));
                warn.painter().rect_filled(warn.max_rect(),3.,c.sheet);
                warn.add(egui::Label::new(RichText::new(&self.error).color(c.accent)).truncate()).on_hover_text(&self.error);
            }
            let mut row=section(ui,"fill-accept",commit);
            let (cancel,apply)=row.horizontal_centered(|ui|{
                ui.spacing_mut().item_spacing.x=6.;
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    let text=RichText::new("应用设置").strong().color(c.accent);
                    let apply=ui.add_sized([99.,34.],egui::Button::new(text).fill(c.pink));
                    let cancel=ui.add_sized([73.,34.],egui::Button::new("取消"));
                    (cancel,apply)
                }).inner
            }).inner;
            #[cfg(test)] {self.bounds=[r,heading,demo,options,foot,cancel.rect,apply.rect];}
            if cancel.clicked()||close{Some(false)}else if apply.clicked(){Some(true)}else{None}
        });
        if self.settings.options!=old||self.refs!=old_refs{
            if self.preset==old_preset{self.preset=None;}
            if old.mode!=self.settings.options.mode{self.preview.reset(self.settings.options.mode);}
            else{self.preview.invalidate(d.now+0.065);}
            self.error.clear();
            ctx.request_repaint();
        }
        if self.preset_prompt(ctx){return None;}
        if result.should_close(){return Some(false);}
        result.inner
    }
}
