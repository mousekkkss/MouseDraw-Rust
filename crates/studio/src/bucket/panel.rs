use super::*;
use crate::dock::chrome::section;
use crate::workbench;
use egui::{Align,Layout,Sense};
mod settings;
mod presets;

fn choose<T:PartialEq+Copy>(ui:&mut Ui,key:&str,value:&mut T,choices:&[T],name:impl Fn(T)->&'static str,width:f32){
    egui::ComboBox::from_id_salt(key).width(width).selected_text(name(*value)).show_ui(ui,|ui|{
        for &option in choices{ui.selectable_value(value,option,name(option));}
    });
}
fn opacity(ui:&mut Ui,opt:&mut Options){
    let old=(i32::from(opt.opacity)*100+32767)/65535;
    let n=settings::integral(ui,"不透明度",old,(0,100),"%",Some(172.));
    if n!=old{opt.opacity=((n*65535+50)/100) as u16;}
}
fn heading(ui:&mut Ui,title:&str){workbench::divider(ui,title);}
fn button(ui:&mut Ui,icon:Icon,label:&str)->bool{
    let size=if ui.spacing().interact_size.y>=38.{if ui.ctx().screen_rect().width()<=620.{33.}else{39.}}else{30.};
    widgets::icon(ui,icon,label,false,size).clicked()
}
impl Desk{
    /// Hosted by either the desktop options strip or the scrollable touch bar.
    pub fn bucket_options(&mut self,ui:&mut Ui){
        let o=&mut self.bucket.settings.options;
        let before=*o;
        let open=button(ui,Icon::SlidersHorizontal,"填充设置");
        choose(ui,"bucket-mode",&mut o.mode,Mode::ALL,Mode::name,86.);
        if o.mode!=Mode::Lasso{
            choose(ui,"bucket-source",&mut o.reference,Reference::ALL,Reference::name,109.);
            if o.mode==Mode::Missed{ui.label("直径");ui.add(egui::DragValue::new(&mut o.diameter).range(1..=1200).suffix(" px"));}
            if o.mode==Mode::Point{
                o.tolerance=settings::integral(ui,"容差",o.tolerance.into(),(0,255),"",Some(143.))as u8;
                ui.checkbox(&mut o.contiguous,"连续");
            }else{choose(ui,"bucket-match",&mut o.target,Target::ALL,Target::name,120.);}
        }
        opacity(ui,o);
        if o.gaps(){ui.label("闭隙");ui.add(egui::DragValue::new(&mut o.gap).range(0..=64).suffix(" px"));}
        ui.label("缩放");ui.add(egui::DragValue::new(&mut o.scale).range(-128..=128).suffix(" px"));
        ui.checkbox(&mut o.aa,"消除锯齿");
        choose(ui,"bucket-paint",&mut o.ink,Ink::ALL,Ink::name,92.);
        if o.ink==Ink::Custom{
            ui.color_edit_button_srgb(&mut o.custom).on_hover_text("指定填充色");
        }
        if *o!=before{self.context.request_repaint();}
        if open{self.open_bucket_settings();}
    }
}
#[derive(Clone,Copy)]
struct LayoutPlan{
    size:Vec2, stacked:bool, short:bool, split_footer:bool, compact:bool, slim:bool,
}
impl LayoutPlan{
    fn new(screen:Vec2)->Self{
        let compact=screen.x<=1100.;
        let slim=screen.x<=880.;
        let stacked=screen.x<=620.;
        let short=screen.y<=690.;
        let split_footer=screen.x<515.;
        let max_height=if compact||short{screen.y-22.}else{(screen.y-48.).min(720.)};
        let size=vec2((screen.x-20.).clamp(180.,1010.),max_height.max(215.));
        Self{size,stacked,short,split_footer,compact,slim}
    }
    fn areas(self,r:Rect)->[Rect;4]{
        let top=if self.short{49.}else{59.};
        let bottom=if self.split_footer{91.}else if self.short{52.}else{62.};
        let title=Rect::from_min_size(r.min,vec2(r.width(),top));
        let footer=Rect::from_min_max(pos2(r.left(),r.bottom()-bottom),r.max);
        let horizontal=if self.stacked{9.}else if self.compact{13.}else{20.};
        let vertical=if self.short{9.}else if self.compact{11.}else{14.};
        let body=Rect::from_min_max(pos2(r.left()+horizontal,title.bottom()+vertical),
            pos2(r.right()-horizontal,footer.top()-vertical));
        let mut sample=body;
        let mut controls=body;
        if self.stacked{
            sample.max.y=body.top()+(body.height()*0.45).round();
            controls.min.y=sample.bottom()+9.;
        }else{
            let width=if self.slim{274.}else{((r.width()+20.)*0.33).round().clamp(298.,367.)};
            controls.min.x=body.right()-if self.compact{width}else{367.};
            sample.max.x=controls.left()-if self.slim{10.}else if self.compact{13.}else{19.};
        }
        [title,sample,controls,footer]
    }
}
impl Dialog{
    fn inspector(&mut self,d:&Desk,ui:&mut Ui,plan:LayoutPlan)->bool{
        let r=ui.max_rect();
        let gap=if plan.short{6.}else{10.};
        let toolbar=if plan.stacked{42.}else{38.};
        let mut menu=Rect::from_min_size(r.min,vec2(r.width(),toolbar));
        let mut tabs=Rect::from_min_size(pos2(r.left(),menu.bottom()+gap),vec2(r.width(),44.));
        if plan.stacked{
            menu.max.x=(r.left()+r.width()*0.35).max(r.left()+88.);
            tabs=Rect::from_min_max(pos2(menu.right()+5.,r.top()),pos2(r.right(),menu.bottom()));
        }
        let mut mode_picker=section(ui,"fill-type-picker",menu);
        mode_picker.spacing_mut().interact_size.y=toolbar;
        mode_picker.spacing_mut().combo_width=menu.width();
        mode_picker.visuals_mut().widgets.inactive.weak_bg_fill=widgets::color(ui).sheet;
        let mode=&mut self.settings.options.mode;
        choose(&mut mode_picker,"fill-type",mode,Mode::ALL,Mode::name,menu.width());
        let lasso=*mode==Mode::Lasso;
        if lasso&&self.tab==Tab::Source{self.tab=Tab::Region;}
        let active=match self.tab{Tab::Region=>0,Tab::Source=>1,Tab::Paint if lasso=>1,Tab::Paint=>2};
        let names:&[&str]=if lasso{&["区域","颜色"]}else{&["区域","参照","颜色"]};
        self.tab=match workbench::tabs(ui,tabs,names,active){
            0=>Tab::Region,1 if !lasso=>Tab::Source,_=>Tab::Paint,
        };
        let scroll=Rect::from_min_max(pos2(r.left()+1.,tabs.bottom()+gap),r.max-vec2(5.,0.));
        if !scroll.is_positive(){return false;}
        let mut columns=section(ui,"fill-scroll",scroll);
        columns.spacing_mut().item_spacing=vec2(if plan.slim{5.}else{9.},gap);
        columns.spacing_mut().interact_size.y=38.;
        egui::ScrollArea::vertical().id_salt(("bucket-parameters",self.tab as u8,*mode as u8))
            .min_scrolled_height(12.).auto_shrink([false,false]).show(&mut columns,|ui|{
                match self.tab{
                    Tab::Region=>{settings::region(ui,&mut self.settings.options);false},
                    Tab::Source=>self.references(ui,d),
                    Tab::Paint=>{settings::ink(ui,d,&mut self.settings.options);false},
                }
            }).inner
    }
    pub(super) fn show(&mut self,d:&Desk,ctx:&Context)->Option<bool>{
        let c=crate::dock::chrome::Chrome::from_visuals(&ctx.style().visuals);
        let plan=LayoutPlan::new(ctx.screen_rect().size());
        let old=self.settings.options;
        let old_preset=self.preset;
        let mut refs_changed=false;
        let result=egui::Modal::new("bucket-dialog".into())
            .frame(workbench::surface(c)).show(ctx,|ui|{
            workbench::skin(ui);
            let r=ui.allocate_exact_size(plan.size,Sense::hover()).0;
            let [heading,demo,options,foot]=plan.areas(r);
            workbench::title(ui,heading,"填充设置","FILL",c);
            let close_box=Rect::from_center_size(heading.right_center()-vec2(34.,0.),Vec2::splat(39.));
            let close=c.icon(ui,close_box,"关闭填充设置",Icon::X,16.,false).clicked();
            ui.painter().hline(foot.x_range(),foot.top(),Stroke::new(1.,c.edge));
            let mut preview=section(ui,"bucket-preview",demo);
            self.demo(d,&mut preview,demo);
            let mut inspector=section(ui,"bucket-controls",options);
            refs_changed=self.inspector(d,&mut inspector,plan);
            let mut presets=foot.shrink2(vec2(if plan.slim{12.}else{20.},3.));
            let mut commit=presets;
            if plan.split_footer{
                presets.max.y=presets.top()+40.;
                commit.min.y=presets.bottom()+3.;
            }else{
                commit.min.x=commit.right()-183.;
                presets.max.x=commit.left()-9.;
            }
            let mut row=section(ui,"fill-presets",presets);
            row.spacing_mut().item_spacing.x=4.;
            row.spacing_mut().interact_size.y=38.;
            self.presets(&mut row);
            if !self.error.is_empty(){
                let mut warn=section(ui,"fill-warning",Rect::from_min_max(pos2(demo.left(),demo.bottom()-28.),demo.max));
                warn.painter().rect_filled(warn.max_rect(),3.,c.sheet);
                warn.add(egui::Label::new(RichText::new(&self.error).color(c.accent)).truncate()).on_hover_text(&self.error);
            }
            let mut actions=section(ui,"fill-accept",commit);
            let (cancel,apply)=actions.with_layout(Layout::right_to_left(Align::Center),|ui|{
                ui.spacing_mut().item_spacing.x=8.;
                let apply=workbench::accept(ui,"应用设置",105.,40.);
                let cancel=ui.add_sized([61.,40.],egui::Button::new(RichText::new("取消").color(c.sub)).frame(false));
                (cancel,apply)
            }).inner;
            #[cfg(test)] {self.bounds=[r,heading,demo,options,foot,cancel.rect,apply.rect];}
            if cancel.clicked()||close{Some(false)}else if apply.clicked(){Some(true)}else{None}
        });
        if self.settings.options!=old||refs_changed{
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

#[cfg(test)]
mod layout_tests{
    use super::*;
    #[test]
    fn sample_and_inspector_keep_the_desktop_and_small_window_dimensions(){
        for (size,target,preview_width,option_width) in [
            (vec2(1280.,800.),vec2(1010.,720.),584.,367.),
            (vec2(800.,500.),vec2(780.,478.),470.,274.),
            (vec2(805.,1200.),vec2(785.,1178.),475.,274.),
        ]{
            let plan=LayoutPlan::new(size);
            assert_eq!(plan.size,target);
            let outer=Rect::from_center_size(Pos2::ZERO,plan.size);
            let [head,demo,params,footer]=plan.areas(outer);
            assert_eq!(demo.width(),preview_width);
            assert_eq!(params.width(),option_width);
            assert!(demo.right()<params.left());
            assert!(head.bottom()<params.top()&&params.bottom()<footer.top());
            assert_eq!(demo.y_range(),params.y_range());
        }
    }
    #[test]
    fn phone_stacks_controls_but_retains_most_of_the_parameter_view(){
        let plan=LayoutPlan::new(vec2(392.,752.));
        let [title,sample,parameters,actions]=plan.areas(Rect::from_min_size(Pos2::ZERO,plan.size));
        assert!(title.bottom()<sample.top()&&sample.bottom()<parameters.top());
        assert!(parameters.bottom()<actions.top()&&actions.height()>=90.);
        assert!(sample.height()>180.&&parameters.height()>sample.height());
        assert_eq!(parameters.x_range(),sample.x_range());
    }
}
