//! Tablet transform controls always edit the active transaction. In particular
//! stamp/copy never commits an intermediate layer or changes the source IDs.
use super::*;
use egui::{Align2,Area,Context,FontId,Order,Sense};
use crate::dock::chrome::glyph;
#[cfg(test)]
mod tests;

const TOOLS:[Mode;4]=[Mode::Free,Mode::Puppet,Mode::Distort,Mode::Grid];
const BASE:C=C::from_rgb(39,40,43);
const ACTIVE:C=C::from_rgb(115,198,255);
const TEXT:C=C::from_rgb(239,240,243);

pub(super) fn supported(mode:Mode,scope:Scope)->bool{
    scope==Scope::Layers&&TOOLS.contains(&mode)
}
fn label(mode:Mode)->(&'static str,Icon){
    match mode{
        Mode::Free=>("基本",Icon::Maximize),
        Mode::Puppet=>("锚",Icon::Move),
        Mode::Distort=>("扭曲",Icon::Spline),
        _=>("变形",Icon::Grid2X2),
    }
}
pub(super) fn scale(r:Rect)->f32{
    (r.width()/720.).min(r.height()/450.).clamp(0.92,16./9.)
        .min((r.width()-8.).max(1.)/274.).min((r.height()-6.).max(1.)/145.)
}
struct Layout{strip:Rect,menu:Rect,scale:f32}
impl Layout{
    fn new(r:Rect)->Self{
        let scale=scale(r);
        let strip=Rect::from_min_size(r.center_top()+vec2(-137.,16.)*scale,vec2(274.,38.)*scale);
        let menu=Rect::from_min_size(strip.min+vec2(62.,2.)*scale,vec2(58.,127.)*scale);
        Self{strip,menu,scale}
    }
    fn cell(&self,n:usize)->Rect{
        let start=[0.,32.,62.,152.,181.,210.,239.,274.];
        Rect::from_min_max(self.strip.min+vec2(start[n],0.)*self.scale,self.strip.min+vec2(start[n+1],38.)*self.scale)
    }
    fn row(&self,i:usize)->Rect{
        let h=self.menu.height()/4.;
        Rect::from_min_size(self.menu.min+vec2(0.,i as f32*h),vec2(self.menu.width(),h))
    }
}

#[derive(Default)]
pub(super) struct Strip{
    more:bool,
    paired:bool,
    rows:bool,
    fixed:bool,
}
impl Strip{
    pub(super) fn pin_lock(&self)->bool{self.fixed}
    pub(super) fn dismiss(&mut self)->bool{std::mem::take(&mut self.more)}
    pub(super) fn modifiers(&self,active:bool,mode:Mode,scope:Scope,mut m:Modifiers)->Modifiers{
        if active&&supported(mode,scope){
            m.show_pivot=false;
            m.compact=true;
            m.center|=match mode{Mode::Distort=>self.paired,Mode::Grid=>self.rows,_=>false};
            if mode==Mode::Puppet{m.lock=self.fixed;}
        }
        m
    }
    fn control<'a>(&'a mut self,mode:Mode,settings:&'a mut Settings)->(&'a mut bool,&'static str){
        match mode{
            Mode::Distort=>(&mut self.paired,"围绕中心联动对边"),
            Mode::Grid=>(&mut self.rows,"联动同行与同列"),
            Mode::Puppet=>(&mut self.fixed,"锁定锚点数量"),
            _=>(&mut settings.linked,"锁定宽高比"),
        }
    }
}
impl Frame{
    pub(super) fn puppet_map(&mut self,map:tx::Matrix){
        self.basis=self.basis.then(map);
        for pin in &mut self.pins{
            pin.origin=map.map(pin.origin);
            pin.target=map.map(pin.target);
        }
    }
    fn orient(&mut self,flip:bool){
        if self.mode==Mode::Free{
            let f=&mut self.affine;
            if flip{f.turn=-f.turn;f.shear=-f.shear;f.size[0]*=-1.;}
            else{f.turn+=45.;}
            f.normalize();
            return
        }
        let center=tx::bilinear(self.quad(),[0.5;2]);
        let map=if flip{tx::Matrix::scale([-1.,1.])}else{tx::Matrix::rotation(std::f64::consts::FRAC_PI_4)}.about(center);
        match self.mode{
            Mode::Puppet=>self.puppet_map(map),
            Mode::Grid|Mode::Planes=>for p in &mut self.grid.destination{*p=map.map(*p);},
            Mode::Corner|Mode::Distort=>self.corners=self.corners.map(|p|map.map(p)),
            Mode::Free=>{}
        }
    }
}
impl Session{
    fn stamp(&mut self,doc:&Document)->Result<()>{
        let mut next=self.options;
        next.copy=!next.copy;
        // Copying deliberately skips linked siblings. A different range would
        // move a different source than the on-screen preview.
        if tx::targets(doc,&self.ids,next)?!=tx::targets(doc,&self.ids,self.options)?{
            return Err("请先同时选中链接图层，再启用图章".into())
        }
        self.options=next;
        self.draft=None;
        self.preparing=None;
        self.projection=Default::default();
        Ok(())
    }
}
#[derive(Clone,Copy)]
enum Action{Close,Apply,Chooser,Switch(Mode),Lock,Flip,Turn,Stamp}
fn tile(ui:&Ui,r:Rect,ic:Icon,tip:&str,selected:bool,scale:f32)->bool{
    let h=ui.interact(r,ui.id().with(tip),Sense::click());
    if selected||h.hovered()||h.is_pointer_button_down_on(){
        ui.painter().rect_filled(r.shrink(2.*scale),6.*scale,if selected{C::from_rgb(50,74,97)}else{C::from_white_alpha(19)});
    }
    glyph(ui,r,ic,15.*scale,if selected{ACTIVE}else{TEXT});
    h.on_hover_text(tip).clicked()
}
fn mode_item(ui:&Ui,r:Rect,mode:Mode,active:bool,arrow:bool,scale:f32)->bool{
    let (title,ic)=label(mode);
    let h=ui.interact(r,ui.id().with(mode.code()),Sense::click());
    if h.hovered()||active{ui.painter().rect_filled(r.shrink(2.),5.,C::from_white_alpha(22));}
    let tint=if active{ACTIVE}else{TEXT};
    let at=r.left_center()+vec2(14.,0.)*scale;
    glyph(ui,Rect::from_center_size(at,Vec2::splat(24.*scale)),ic,14.*scale,tint);
    ui.painter().text(r.left_center()+vec2(26.,0.)*scale,Align2::LEFT_CENTER,title,FontId::proportional(12.*scale),tint);
    if arrow{
        let c=r.right_center()-vec2(12.,0.)*scale;
        glyph(ui,Rect::from_center_size(c,Vec2::splat(21.*scale)),Icon::ChevronDown,12.*scale,TEXT);
    }
    h.clicked()
}
fn floating(ctx:&Context,r:Rect,menu:bool,s:f32,body:impl FnOnce(&mut Ui)){
    Area::new(egui::Id::new(("creative-transform",menu))).fixed_pos(r.min)
        .default_size(r.size()).order(if menu{Order::Foreground}else{Order::Middle})
        .movable(false).fade_in(false).constrain(false).show(ctx,|ui|{
            ui.set_min_size(r.size());ui.set_max_size(r.size());
            for i in [2.,4.,6.]{
                ui.painter().rect_filled(r.expand(i).translate(vec2(0.,2.)),9.*s+i,C::from_black_alpha(18));
            }
            ui.painter().rect_filled(r,8.*s,if menu{C::from_rgb(25,26,28)}else{BASE});
            body(ui);
        });
}
impl Desk{
    pub(super) fn creative_transform_ui(&mut self,ctx:&Context)->bool{
        if !self.creative_active()||self.geometry.modal(){return false}
        let layout=Layout::new(self.view.rect);
        let k=layout.scale;
        let mut action=None;
        let set=&mut self.geometry.settings;
        let Some(s)=self.geometry.session.as_mut()else{
            if let Some(b)=&self.geometry.begin&&b.movement.is_none()&&supported(b.mode,b.options.scope){
                floating(ctx,layout.strip,false,k,|ui|{
                    if tile(ui,layout.cell(0),Icon::X,"取消变换",false,k){action=Some(Action::Close);}
                    ui.painter().text(layout.strip.center(),Align2::CENTER_CENTER,"正在读取变换范围",FontId::proportional(12.*k),TEXT);
                });
                if action.is_some(){self.geometry_cancel();}
                return true
            }
            return false
        };
        let mode=s.frame.mode;
        if s.move_tool||!supported(mode,s.options.scope){return false}
        let menu=s.strip.more;
        floating(ctx,layout.strip,false,k,|ui|{
            if s.committing{
                ui.painter().text(layout.strip.center(),Align2::CENTER_CENTER,"正在应用变换",FontId::proportional(12.*k),TEXT);
                return
            }
            if tile(ui,layout.cell(0),Icon::X,"取消变换",false,k){action=Some(Action::Close);}
            let (locked,tip)=s.strip.control(mode,set);
            if tile(ui,layout.cell(1),Icon::Lock,tip,*locked,k){action=Some(Action::Lock);}
            if mode_item(ui,layout.cell(2),mode,false,true,k){action=Some(Action::Chooser);}
            if tile(ui,layout.cell(3),Icon::FlipHorizontal2,"水平翻转",false,k){action=Some(Action::Flip);}
            let turn=layout.cell(4);
            if tile(ui,turn,Icon::RotateCw,"顺时针旋转 45°",false,k){action=Some(Action::Turn);}
            ui.painter().text(turn.center(),Align2::CENTER_CENTER,"45",FontId::proportional(5.5*k),TEXT);
            let tip=if self.editor.doc().selection.is_some(){"图章 · 保留原选区内容，在本层复制"}else{"图章 · 保留原图层，应用时创建副本"};
            if tile(ui,layout.cell(5),Icon::Stamp,tip,s.options.copy,k){action=Some(Action::Stamp);}
            if tile(ui,layout.cell(6),Icon::Check,"应用变换",false,k){action=Some(Action::Apply);}
        });
        if menu&&!s.committing{
            floating(ctx,layout.menu,true,k,|ui|{
                for (i,item) in TOOLS.into_iter().enumerate(){
                    if mode_item(ui,layout.row(i),item,mode==item,false,k){action=Some(Action::Switch(item));}
                }
            });
            if ctx.input(|i|i.pointer.any_pressed()&&i.pointer.interact_pos().is_some_and(|p|!layout.menu.contains(p))){
                s.strip.more=false;
                ctx.request_repaint();
            }
        }
        let Some(action)=action else{return true};
        if s.drag.is_some()||s.committing{return true}
        s.strip.more=false;
        s.last_click=None;
        s.comparison=false;
        let copy=s.options.copy;
        let before=s.frame.clone();
        match action{
            Action::Apply=>{self.transform_accept();return true}
            Action::Close=>{self.geometry_cancel();return true}
            Action::Chooser=>s.strip.more=!menu,
            Action::Lock=>{let (value,_)=s.strip.control(mode,set);*value=!*value;}
            Action::Switch(next)=>s.choose_mode(next,true),
            Action::Flip=>s.frame.orient(true),
            Action::Turn=>s.frame.orient(false),
            Action::Stamp=>if let Err(e)=s.stamp(self.editor.doc()){s.error=e;},
        }
        if before!=s.frame||copy!=s.options.copy{
            s.remember_with_copy(before,copy);s.changed(self.now);
        }
        ctx.request_repaint();
        true
    }
    pub(crate) fn transform_dropdown_open(&self)->bool{
        self.geometry.session.as_ref().is_some_and(|s|s.strip.more)
    }
}
