use super::*;
use crate::dock::chrome::glyph;
use egui::{Align2,Order,Response,StrokeKind};
use lucide_icons::Icon;

const PAPER:C=C::from_rgb(39,40,43);
const FIELD:C=C::from_rgb(55,56,60);
const TEXT:C=C::from_rgb(234,235,237);
const DIM:C=C::from_rgb(137,139,144);
const BLUE:C=C::from_rgb(106,183,255);
const TOOLS:[u8;8]=[0,1,6,4,5,2,3,7];
fn item(tool:u8)->(&'static str,Icon){
    use Icon::*;
    match tool{
        0=>("套索",Lasso),1=>("矩形",Square),2=>("魔术棒",Wand),
        3=>("笔刷",Brush),4=>("多边形",Hexagon),5=>("路径",Spline),
        6=>("圆形",Circle),_=>("颜色",Pipette),
    }
}
fn actions()->[(u16,&'static str,Icon);14]{
    use Icon::*;
    [(176,"全部选取",Scan),(179,"负片效果",ArrowLeftRight),(177,"清除",X),
        (203,"变形",Maximize),(198,"扩展",Plus),(199,"收缩",Minus),(200,"羽化",Feather),
        (45,"变形",Move),(113,"重复",CopyPlus),(31,"复制合并",Copy),(114,"隔离",Layers),
        (36,"删除",Trash2),(0,"剪贴板",Box),(259,"笔刷",Brush)]
}

fn area(ctx:&Context,id:&'static str,r:Rect,draw:impl FnOnce(&mut Ui,Rect)){
    egui::Area::new(id.into()).order(Order::Foreground).movable(false).fixed_pos(r.min)
        .show(ctx,|ui|{
            ui.spacing_mut().item_spacing=Vec2::ZERO;
            let (r,_)=ui.allocate_exact_size(r.size(),Sense::hover());
            draw(ui,r);
        });
}
fn cell(ui:&Ui,r:Rect,id:u16,enabled:bool)->Response{
    let sense=if enabled{Sense::click()}else{Sense::hover()};
    let hit=ui.interact(r,ui.id().with(id),sense);
    if enabled&&(hit.hovered()||hit.is_pointer_button_down_on()){ui.painter().rect_filled(r,4.,FIELD);}
    hit
}
fn toggle(p:&mut Popup,next:Popup){
    *p=if *p==next{Popup::None}else{next};
}
fn combine(ui:&Ui,q:Pos2,scale:f32,mode:Mode){
    let shape=|v|Rect::from_center_size(q+Vec2::splat(v*scale),Vec2::splat(11.*scale));
    let first=shape(-2.8);
    let second=shape(2.8);
    let line=Stroke::new(1.3*scale,TEXT);
    let p=ui.painter();
    p.rect_stroke(first,2.,line,StrokeKind::Inside);
    if mode!=Mode::Replace{
        p.rect_filled(second,2.,PAPER);
        p.rect_stroke(second,2.,line,StrokeKind::Inside);
        p.line_segment([second.center()-vec2(3.,0.)*scale,second.center()+vec2(3.,0.)*scale],line);
        if mode==Mode::Add{
            p.line_segment([second.center()-vec2(0.,3.)*scale,second.center()+vec2(0.,3.)*scale],line);
        }else if mode==Mode::Intersect{p.rect_filled(first.intersect(second),0.,BLUE);}
    }
}
fn list(ctx:&Context,frame:Rect,top:Pos2,scale:f32,n:usize,mut draw:impl FnMut(&Ui,usize,Rect)){
    let slot=33.*scale;
    let size=vec2((132.*scale).min(frame.width()),(slot*n as f32+10.).min((top.y-frame.top()).max(40.)));
    let x=(top.x-size.x*0.5).clamp(frame.left(),(frame.right()-size.x).max(frame.left()));
    let at=pos2(x,(top.y-size.y).max(frame.top()));
    area(ctx,"tablet-selection-popup",Rect::from_min_size(at,size),|ui,r|{
        ui.painter().rect_filled(r,7.,C::from_rgb(26,27,29));
        let space=r.shrink2(vec2(4.,5.));
        let mut contents=ui.new_child(egui::UiBuilder::new().max_rect(space));
        contents.set_clip_rect(space);
        egui::ScrollArea::vertical().id_salt(n).auto_shrink([false,false]).max_height(space.height())
            .show(&mut contents,|ui|{
                for row in 0..n{
                    let (cell,_)=ui.allocate_exact_size(vec2(ui.available_width(),slot),Sense::hover());
                    draw(ui,row,cell);
                }
            });
    });
}
// Reserve two 41-unit end caps, the wider sampling control group and
// a five-unit gutter on each side, even below the usual tablet width.
fn upper_scale(r:Rect,scale:f32)->f32{
    (r.width()/(2.*(41.+(123.-35.)+5.))).min(scale)
}

pub(super) fn panel(view:Rect)->(Rect,f32){
    let scale=(view.width()/768.).min(view.height()/480.).clamp(0.85,1.6);
    let inset=if view.width()<350.{8.}else{scale*25.};
    let width=(view.width()-2.*inset).min(718.*scale).max(180.);
    let at=pos2(view.center().x,view.bottom()-80.5*scale);
    (Rect::from_center_size(at,vec2(width,99.*scale)),scale)
}

#[cfg(test)]
#[test]
fn tablet_selection_reference_slot_geometry_and_narrow_scroll_reserve(){
    let (r,s)=panel(Rect::from_min_size(Pos2::ZERO,vec2(768.,480.)));
    assert_eq!(s,1.);
    assert_eq!(r,Rect::from_min_max(pos2(25.,350.),pos2(743.,449.)));
    assert_eq!(r.center().x-18.-46.,320.);
    assert_eq!(r.center().x-18.+66.,432.);
    for width in [200.,238.,320.,440.,680.]{
        let (r,s)=panel(Rect::from_min_size(Pos2::ZERO,vec2(width,440.)));
        let upper=upper_scale(r,s);
        let tools=r.center().x-35.*upper;
        assert!(tools-46.*upper>r.left()+41.*upper);
        assert!(tools+123.*upper<r.right()-41.*upper);
    }
}
impl Desk{
    pub(in crate::selection) fn creative_selection_bar(&mut self,ctx:&Context){
        let Some(session)=self.selections.creative.as_ref()else{return;};
        let view=self.view.rect.intersect(ctx.screen_rect());
        if view.width()<200.||view.height()<150.{return;}
        let tool=session.tool;
        let selected=session.current.is_some();
        let mut popup=session.popup;
        let mut mode=self.selections.options.mode;
        let busy=self.selections.busy();
        let (bar,s)=panel(view);
        let mut switch=None;
        let mut action=None;
        let mut done=None;
        let sampling=matches!(tool,2|7);
        let mut all=self.selections.options.all_layers;
        let mut wants_settings=false;
        let choices=sampling||tool==3;
        let y=bar.top()+24.*s;
        let upper=upper_scale(bar,s);
        let cx=bar.center().x-if sampling{35.*upper}else{18.*upper};
        let selector=pos2(cx,y);
        let square=Vec2::splat(38.*upper);
        area(ctx,"tablet-selection",bar,|ui,r|{
            ui.painter().rect_filled(r,6.,PAPER);
            let lower=s;
            let s=upper;
            for (ok,x,icon) in [(false,r.left()+22.*s,Icon::X),(true,r.right()-22.*s,Icon::Check)]{
                let button=Rect::from_center_size(pos2(x,y),square);
                if cell(ui,button,900+u16::from(ok),true).clicked(){done=Some(ok);}
                glyph(ui,button,icon,19.*s,TEXT);
            }
            let tool_rect=Rect::from_center_size(selector,vec2(92.,29.)*s);
            ui.painter().rect_filled(tool_rect,5.,FIELD);
            let (name,symbol)=item(tool);
            glyph(ui,Rect::from_center_size(selector-vec2(30.,0.)*s,square),symbol,16.*s,TEXT);
            ui.painter().text(selector,Align2::CENTER_CENTER,name,FontId::proportional(12.*s),TEXT);
            glyph(ui,Rect::from_center_size(selector+vec2(34.,0.)*s,square),Icon::ChevronDown,13.*s,TEXT);
            if ui.interact(tool_rect,ui.id().with(902),Sense::click()).clicked(){toggle(&mut popup,Popup::Tools);}
            let mix=Rect::from_center_size(selector+vec2(66.,0.)*s,square);
            let hit=cell(ui,mix,903,true);
            if hit.clicked(){mode=if mode==Mode::Add{Mode::Subtract}else{Mode::Add};popup=Popup::None;}
            if hit.secondary_clicked()||hit.long_touched(){toggle(&mut popup,Popup::Combine);}
            combine(ui,mix.center(),s,mode);
            hit.on_hover_text("切换添加、减去，长按选择组合模式");
            if sampling{
                let layers=Rect::from_center_size(selector+vec2(104.,0.)*s,square);
                if cell(ui,layers,904,true).on_hover_text("全图层取样").clicked(){all=!all;}
                glyph(ui,layers,Icon::Layers,18.*s,if all{BLUE}else{DIM});
            }
            if busy&&bar.width()>345.*s{
                ui.painter().text(pos2(r.left()+49.*s,y),Align2::LEFT_CENTER,"计算中",FontId::proportional(11.*s),DIM);
            }
            let s=lower;
            let slots=Rect::from_min_max(r.min+vec2(8.,45.)*s,r.max-vec2(8.,4.)*s);
            let mut row=ui.new_child(egui::UiBuilder::new().max_rect(slots).id_salt("mask-tools"));
            row.set_clip_rect(slots);
            let step=(slots.width()/14.).max(45.*s);
            egui::ScrollArea::horizontal().auto_shrink([false,false]).max_height(slots.height())
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(&mut row,|ui|{
                let (full,_)=ui.allocate_exact_size(vec2(step*14.,slots.height()),Sense::hover());
                for (i,(code,title,icon)) in actions().into_iter().enumerate(){
                    let r=Rect::from_min_size(full.min+vec2(step*i as f32,0.),vec2(step,slots.height()));
                    let enabled=!busy&&(selected||matches!(code,0|176|259));
                    let ink=if enabled{TEXT}else{DIM};
                    let hit=cell(ui,r,code,enabled);
                    if hit.clicked(){if code==0{toggle(&mut popup,Popup::Clipboard);}else{action=Some(code);}}
                    let q=pos2(r.center().x,r.top()+14.*s);
                    glyph(ui,Rect::from_center_size(q,square),icon,18.*s,ink);
                    ui.painter().text(q+vec2(0.,22.)*s,Align2::CENTER_CENTER,title,
                        FontId::proportional((10.7*s).min((step-2.)/4.)),ink);
                    if code==203{hit.on_hover_text("变形选框");}else if code==45{hit.on_hover_text("变形选中内容");}
                }
            });
        });
        if choices{
            let gear=Rect::from_min_size(view.min+vec2(6.,6.)*s,Vec2::splat(37.*s));
            area(ctx,"tablet-selection-settings",gear,|ui,r|{
                ui.painter().rect_filled(r,6.,PAPER);
                glyph(ui,r,Icon::Settings,19.*s,TEXT);
                wants_settings=ui.interact(r,ui.id().with(920),Sense::click()).clicked();
            });
            if wants_settings{toggle(&mut popup,Popup::Options);}
        }
        let top=pos2(cx,bar.top()-4.);
        match popup{
            Popup::None=>{}
            Popup::Tools=>list(ctx,view,top,s,8,|ui,n,r|{
                let (title,icon)=item(TOOLS[n]);
                let active=tool==TOOLS[n];
                if active{ui.painter().rect_filled(r,4.,FIELD);}
                if cell(ui,r,n as u16,true).clicked(){switch=Some(TOOLS[n]);}
                let ink=if active{BLUE}else{TEXT};
                glyph(ui,Rect::from_center_size(r.left_center()+vec2(20.*s,0.),square),icon,17.*s,ink);
                ui.painter().text(r.left_center()+vec2(42.*s,0.),Align2::LEFT_CENTER,title,FontId::proportional(13.*s),ink);
            }),
            Popup::Clipboard=>list(ctx,view,pos2(bar.right()-69.*s,top.y),s,7,|ui,n,r|{
                let code=29+n as u16;
                let enabled=selected||matches!(code,32|33);
                if cell(ui,r,code,enabled).clicked(){action=Some(code);}
                ui.painter().text(r.center(),Align2::CENTER_CENTER,self.shortcuts.title(code),
                    FontId::proportional(12.*s),if enabled{TEXT}else{DIM});
            }),
            Popup::Combine=>list(ctx,view,top+vec2(65.*s,0.),s,4,|ui,n,r|{
                let selected=[Mode::Replace,Mode::Add,Mode::Subtract,Mode::Intersect][n];
                if cell(ui,r,n as u16,true).clicked(){mode=selected;popup=Popup::None;}
                combine(ui,r.left_center()+vec2(23.*s,0.),s,selected);
                ui.painter().text(r.center(),Align2::CENTER_CENTER,["新建","添加","减去","交叉"][n],
                    FontId::proportional(13.*s),if selected==mode{BLUE}else{TEXT});
            }),
            Popup::Options=>{
                let o=&mut self.selections.options;
                let size=vec2((228.*s).min(view.width()-10.),if sampling{91.*s}else{140.*s});
                area(ctx,"tablet-selection-options",Rect::from_min_size(view.min+vec2(4.,5.)*s,size),|ui,r|{
                    ui.painter().rect_filled(r,7.,PAPER);
                    let close=Rect::from_min_size(r.min,Vec2::splat(40.*s));
                    glyph(ui,close,Icon::Settings,19.*s,TEXT);
                    if ui.interact(close,ui.id().with(930),Sense::click()).clicked(){popup=Popup::None;}
                    let label=if sampling{"公差"}else{"选择笔"};
                    let value=if sampling{format!("{:.0}",o.tolerance)}else{format!("{:.0} px",o.diameter)};
                    ui.painter().text(r.min+vec2(44.,20.)*s,Align2::LEFT_CENTER,label,FontId::proportional(13.*s),TEXT);
                    ui.painter().text(r.right_top()+vec2(-15.,20.)*s,Align2::RIGHT_CENTER,value,FontId::proportional(13.*s),TEXT);
                    let mut child=ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
                        r.min+vec2(14.,44.)*s,r.max-vec2(14.,8.)*s)));
                    child.spacing_mut().slider_width=(r.width()-28.*s).max(1.);
                    child.spacing_mut().interact_size.y=29.*s;
                    if sampling{child.add(egui::Slider::new(&mut o.tolerance,0.0..=255.).integer().show_value(false));}
                    else{
                        child.add(egui::Slider::new(&mut o.diameter,1.0..=1200.).logarithmic(true).show_value(false));
                        child.add(egui::Slider::new(&mut o.hardness,0.0..=1.).show_value(false)).on_hover_text("硬度");
                        child.checkbox(&mut o.pressure,"压感大小");
                    }
                });
            }
        }
        self.selections.options.mode=mode;
        self.selections.options.all_layers=all;
        if let Some(session)=self.selections.creative.as_mut(){session.popup=popup;}
        if let Some(ok)=done{
            if ok{self.creative_accept();}else{self.creative_selection_close(false);}
        }else if let Some(tool)=switch{self.creative_selection_tool(tool);}
        else if let Some(code)=action{self.creative_operation(code);}
    }
}
