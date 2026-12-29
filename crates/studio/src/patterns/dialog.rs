use super::*;
use crate::workbench;

pub(super) fn unit()->Rect{Rect::from_min_max(pos2(0.,0.),pos2(1.,1.))}
pub(super) fn checker(ui:&Ui,r:Rect,_c:Chrome){
    if !r.is_positive(){return}
    let base=C::from_gray(239);
    let other=C::from_gray(208);
    let p=ui.painter_at(r);
    let side=(r.width().max(r.height())/38.).max(8.);
    p.rect_filled(r,3.,base);
    for y in 0..(r.height()/side).ceil()as usize{
        for x in (y%2..(r.width()/side).ceil()as usize).step_by(2){
            p.rect_filled(cell(r.left()+x as f32*side,r.top()+y as f32*side,side,side),0.,other);
        }
    }
}
pub(super) fn spacing(ui:&mut Ui,mobile:bool){
    workbench::skin(ui);
    let c=Chrome::from_visuals(ui.visuals());
    ui.visuals_mut().extreme_bg_color=if ui.visuals().dark_mode{c.mist}else{c.sheet};
    ui.visuals_mut().widgets.inactive.weak_bg_fill=if ui.visuals().dark_mode{c.mist}else{c.sheet};
    let space=ui.spacing_mut();
    space.item_spacing=vec2(7.,7.);
    space.button_padding=vec2(8.,4.);
    space.interact_size.y=if mobile{36.}else{32.};
}
pub(super) fn input(value:&mut String,length:usize)->egui::TextEdit<'_>{
    egui::TextEdit::singleline(value).char_limit(length).margin(egui::Margin::symmetric(9,8))
}
pub(super) fn primary(ui:&mut Ui,label:&str,enabled:bool,_c:Chrome)->bool{
    let width=label.chars().count()as f32*13.+47.;
    ui.add_enabled_ui(enabled,|ui|workbench::accept(ui,label,width,39.)).inner.clicked()
}
impl Patterns{
    pub(super) fn draw(&mut self,d:&Desk,ctx:&Context)->Act{
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let available=ctx.screen_rect().size();
        let small=available.x<580.;
        let ypad=if available.y<571.{4.}else{12.};
        let blocked=self.blocked();
        let mut action=Act::None;let mut close=false;
        let (title,en,limit,error)=match self.panel.as_ref(){
            Some(Panel::Define(v))=>("定义图案","DEFINE PATTERN",vec2(940.,690.),v.warning.as_str()),
            Some(Panel::Browser(v))=>(if v.pending(){"载入图案"}else{"图案预设"},"PAT",vec2(930.,660.),v.error()),
            None=>return Act::None,
        };
        let message=if !self.warning.is_empty(){&self.warning}else if !error.is_empty(){error}else{&self.notice}.to_owned();
        let alert=!self.warning.is_empty()||!error.is_empty();
        let result=egui::Modal::new("pattern-workbench".into()).frame(workbench::surface(c)).show(ctx,|ui|{
            workbench::skin(ui);
            let size=(available-vec2(if small{8.}else{30.},2.*ypad)).min(limit).max(vec2(260.,216.));
            let area=ui.allocate_exact_size(size,Sense::hover()).0;
            let h=if size.y<399.{40.}else{53.};
            let header=cell(area.left(),area.top(),size.x,h);
            let footer=cell(area.left(),area.bottom()-h,size.x,h);
            workbench::title(ui,header,title,en,c);
            let mut controls=section(ui,"pattern-actions",cell(header.right()-95.,header.top(),84.,h));
            controls.horizontal_centered(|ui|{
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    close=ui.add_enabled_ui(!self.writing&&self.intent.is_none(),|ui|icon(ui,Icon::X,"关闭",false,31.)).inner.clicked();
                    if blocked{ui.spinner();}
                });
            });
            let pad=if small{6.}else if size.y>565.&&size.x>785.{18.}else{12.};
            let note=if message.is_empty(){0.}else{25.};
            let inset=if pad>16.{15.}else{9.};
            let content=Rect::from_min_max(header.left_bottom()+vec2(pad,inset),footer.right_top()-vec2(pad,inset-1.+note));
            let mut body=section(ui,"pattern-body",content);
            let mut foot=section(ui,"pattern-confirm",footer.shrink2(vec2(pad,2.)));
            spacing(&mut foot,d.android);
            foot.spacing_mut().interact_size.y=(h-6.).min(39.);
            if blocked{body.disable();foot.disable();}
            ui.painter().hline(footer.x_range(),footer.top(),Stroke::new(1.,c.edge));
            action=match self.panel.as_mut(){
                Some(Panel::Define(v))=>{
                    v.body(&mut body,content,c,&self.store,d);
                    v.footer(&mut foot,d,c,self.read_only)
                }
                Some(Panel::Browser(v))=>v.layout(&mut body,&mut foot,content,c,d,&self.store,!self.read_only),
                None=>Act::None,
            };
            if !message.is_empty(){
                let mut line=section(ui,"pattern-notice",cell(content.left(),content.bottom()+3.,content.width(),24.));
                line.add(egui::Label::new(egui::RichText::new(&message).color(if alert{c.accent}else{c.sub})).truncate()).on_hover_text(&message);
            }
        });
        if close||result.should_close(){Act::Close}else if blocked{Act::None}else{action}
    }
}
