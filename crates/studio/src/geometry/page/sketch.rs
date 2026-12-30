//! Compact canvas commands for the optional drawing layout. The usual
//! inspector, page presets and desktop keyboard shortcuts stay available
//! when the compact layout is off.
use super::*;
use egui::{Align2,FontId,StrokeKind};
use std::f64::consts::PI;

const TEXT:C=C::from_rgb(242,243,245);
const MUTED:C=C::from_rgb(127,128,133);
const SELECTED:C=C::from_rgb(117,194,255);
pub(super) struct Sketch{
    pub bar:Rect,
    pub locked:bool,
    pub line:bool,
}
impl Sketch{
    pub fn new(m:&mut Model)->Self{
        if m.kind==Kind::Level{m.rect=[0.,0.,m.size[0],m.size[1]];}
        m.grid=0;
        m.shade=0.70;
        Self{bar:Rect::NOTHING,locked:false,line:false}
    }
}
impl Model{
    /// Clamp the moving side before changing the crop. Clamping the size
    /// and then recentring would drag the opposite side across the image
    /// as soon as the pointer left the canvas.
    pub(super) fn crop_handle(&mut self,index:usize,delta:Pt,shift:bool,alt:bool){
        let uv=frame::HANDLES[index];
        let pivot=if alt{[0.5,0.5]}else{uv.map(|v|1.-v)};
        let fixed=frame::local(pivot,self.rect);
        let old=dimensions(self.rect);
        let mut size=old;
        let mut bound=self.size;
        for i in 0..2{
            if uv[i]!=0.5{size[i]=(old[i]+delta[i]/(uv[i]-pivot[i])).max(1.);}
            if pivot[i]>0.{bound[i]=bound[i].min(fixed[i]/pivot[i]);}
            if pivot[i]<1.{bound[i]=bound[i].min((self.size[i]-fixed[i])/(1.-pivot[i]));}
        }
        let linked=(self.ratio!=0)^shift;
        if linked{
            let ratio=if self.ratio==0{old[0]/old[1]}else{self.ratio_value()};
            if uv[1]==0.5||uv[0]!=0.5&&(size[0]-old[0]).abs()>(size[1]-old[1]).abs()*ratio{
                size[1]=size[0]/ratio;
            }else{size[0]=size[1]*ratio;}
            let k=(bound[0]/size[0]).min(bound[1]/size[1]).min(1.);
            size=size.map(|x|x*k);
        }
        let [w,h]=[0,1].map(|i|{
            if pivot[i]==0.5{
                let min=if old[i]%2.==0.{2.}else{1.};
                (old[i]+2.*((size[i]-old[i])*0.5).round()).clamp(min,bound[i].max(min))
            }else{size[i].round().clamp(1.,bound[i].max(1.))}
        });
        let x=(fixed[0]-w*pivot[0]).round();
        let y=(fixed[1]-h*pivot[1]).round();
        self.rect=[x,y,x+w,y+h];
        self.normalize();
    }
    /// The inverse crop angle is stored in document space. Reset the
    /// original extent before fitting each new angle. Returning to zero
    /// restores the entire document even after several separate drags.
    pub(super) fn level_drag(&mut self,start:Pt,end:Pt,line:bool,snap:bool,zoom:f64){
        let c=self.size.map(|v|v*0.5);
        let delta=sub(end,start);
        let spin=if line{
            let a=delta[1].atan2(delta[0]).to_degrees();
            self.line=Some([start,end]);
            (a/90.).round()*90.-a
        }else{
            self.line=None;
            let p=sub(start,c);let q=sub(end,c);
            if p[0].hypot(p[1])*zoom<12.{delta[0]*zoom*0.25}
            else{(q[1].atan2(q[0])-p[1].atan2(p[0])).to_degrees()}
        };
        self.angle+=if self.flip[0]^self.flip[1]{spin}else{-spin};
        if snap{self.angle=(self.angle/15.).round()*15.;}
        if self.angle.abs()<1e-6{self.angle=0.;}
        self.rect=[0.,0.,self.size[0],self.size[1]];
        self.normalize();
    }
    pub(super) fn preview_view(self,mut view:View)->View{
        if self.kind==Kind::Level{
            view.mirror^=self.flip[0]^self.flip[1];
            let angle=self.angle.to_radians();
            let phi=if view.mirror{angle}else{-angle};
            view.radians+=(phi+if self.flip[1]{PI}else{0.})as f32;
        }
        view
    }
    fn compact_plan(self,fg:[u8;3],bg:[u8;3])->crop::Frame{
        let mut plan=self.plan(fg,bg);
        if self.flip[0]{let [a,b,c,d]=plan.source;plan.source=[b,a,d,c];}
        if self.flip[1]{let [a,b,c,d]=plan.source;plan.source=[d,c,b,a];}
        plan
    }
    fn pure_turn(self)->Option<Basis>{
        if self.kind!=Kind::Level||self.angle!=0.||self.rect!=[0.,0.,self.size[0],self.size[1]]{
            return None;
        }
        match self.flip{
            [true,false]=>Some(Basis::FlipX),
            [false,true]=>Some(Basis::FlipY),
            [true,true]=>Some(Basis::Half),
            _=>None,
        }
    }
    fn set_size_locked_axis(&mut self,axis:usize,wanted:u32){
        let wanted=if self.kind==Kind::Crop{
            let mut max=self.size[axis];
            if self.ratio!=0{
                let r=self.ratio_value();
                max=max.min(if axis==0{self.size[1]*r}else{self.size[0]/r});
            }
            (wanted as f64).min(max).max(1.)
        }else{wanted as f64};
        self.set_dimensions(axis,wanted,false);
    }
    fn toggle_ratio(&mut self){
        if self.ratio!=0{self.ratio=0;}
        else{self.ratio=11;self.aspect=dimensions(self.rect);}
    }
}

fn button(ui:&mut Ui,index:u8,r:Rect,icon:Option<Icon>,hint:&str,selected:bool,muted:bool)->bool{
    let res=ui.interact(r,ui.id().with(("compact-page",index)),Sense::click()).on_hover_text(hint);
    let c=if selected{SELECTED}else if muted{MUTED}else{TEXT};
    if selected||res.hovered()||res.is_pointer_button_down_on(){
        ui.painter().rect_filled(r.shrink(1.),4.,if selected{C::from_rgb(51,70,89)}else{C::from_gray(68)});
    }
    let size=(r.height()*0.61).min(r.width()*0.72);
    if let Some(icon)=icon{
        glyph(ui,r,icon,size,c);
    }else{
        let center=r.center();
        let path=|points:&[[f32;2]]|points.iter().map(|&[x,y]|center+vec2(x,y)*size).collect::<Vec<_>>();
        if index==1{
            let corners=path(&[[-0.26,-0.45],[0.47,-0.20],[0.25,0.45],[-0.48,0.20],[-0.26,-0.45]]);
            ui.painter().add(egui::Shape::line(corners,Stroke::new(1.3,c)));
            ui.painter().hline(r.shrink((r.width()-size)*0.5).x_range(),center.y,Stroke::new(1.,c));
        }else{
            for sign in [-1f32,1.]{
                let mut pts=[[-0.08*sign,-0.44],[-0.08*sign,0.44],[-0.45*sign,0.44]];
                if index==3{for p in &mut pts{p.swap(0,1);}}
                let fill=if sign<0.{c}else{C::TRANSPARENT};
                ui.painter().add(egui::Shape::convex_polygon(path(&pts),fill,Stroke::new(1.15,c)));
            }
        }
    }
    res.clicked()
}
fn dimension(ui:&mut Ui,r:Rect,index:usize,m:&mut Model,locked:bool){
    let mut value=m.result()[index];
    let max=if m.kind==Kind::Crop{m.size[index]as u32}else{canvas::MAX_SIDE};
    let changed={
        // A parent scope here would append another row underneath the
        // full-screen canvas and shift the entire centred modal upwards.
        let mut ui=ui.new_child(egui::UiBuilder::new().id_salt(("dimension",index)).max_rect(r));
        let font=(r.height()*0.405).clamp(10.,20.);
        ui.style_mut().override_font_id=Some(FontId::proportional(font));
        ui.spacing_mut().button_padding=Vec2::ZERO;
        ui.spacing_mut().interact_size=r.size();
        let visuals=ui.visuals_mut();
        visuals.override_text_color=Some(if locked{MUTED}else{TEXT});
        visuals.widgets.inactive.weak_bg_fill=C::TRANSPARENT;
        visuals.widgets.inactive.bg_fill=C::TRANSPARENT;
        visuals.widgets.inactive.bg_stroke=Stroke::NONE;
        if locked{ui.disable();}
        ui.put(r,egui::DragValue::new(&mut value).speed((m.size[index]/760.).clamp(0.4,12.)).range(1..=max))
            .on_hover_text(if locked{"画框尺寸已锁定"}else if index==0{"宽度（像素）"}else{"高度（像素）"}).changed()
    };
    if changed&&!locked{m.set_size_locked_axis(index,value);}
}
impl Page{
    fn compact_bar(&mut self,d:&Desk,ui:&mut Ui,outer:Rect)->bool{
        let level=self.m.kind==Kind::Level;
        let resize=self.m.kind==Kind::Resize;
        let scale=(outer.width()/680.).min(outer.height()/425.).clamp(1.,1.9);
        let desired=if level{vec2(172.,33.)}else{vec2(164.,31.)};
        let scale=scale.min((outer.width()-4.)/desired.x).max(0.6);
        let size=desired*scale;
        let bar=Rect::from_min_size(pos2(outer.center().x-size.x*0.5,outer.top()+15.*scale),size);
        let Some(extra)=self.sketch.as_mut()else{return false;};
        extra.bar=bar.expand(2.);
        let p=ui.painter();
        p.rect_filled(bar.translate(vec2(0.,scale)).expand(0.5*scale),6.*scale,C::from_black_alpha(55));
        p.rect(bar,5.*scale,C::from_rgb(39,40,43),Stroke::new(0.6,C::from_gray(65)),StrokeKind::Inside);
        let box_at=|x:f32,w:f32|Rect::from_min_size(bar.min+vec2(x,2.)*scale,vec2(w,desired.y-4.)*scale);
        let close=button(ui,0,box_at(1.,22.),Some(Icon::X),"取消",false,false);
        let mut reset=false;
        if level{
            let line_hint=if extra.line{"沿应水平或垂直的线拖动"}else{"画参考线拉直，或直接拖动画布旋转"};
            if button(ui,1,box_at(24.,31.),None,line_hint,extra.line,false){
                extra.line=!extra.line;self.m.line=None;
            }
            if button(ui,2,box_at(55.,31.),None,"水平翻转",self.m.flip[0],false){self.m.flip[0]=!self.m.flip[0];}
            if button(ui,3,box_at(86.,31.),None,"垂直翻转",self.m.flip[1],false){self.m.flip[1]=!self.m.flip[1];}
            reset=button(ui,4,box_at(118.,27.),Some(Icon::RotateCcw),"重置",false,false);
        }else{
            dimension(ui,box_at(24.,34.),0,&mut self.m,extra.locked);
            if button(ui,1,box_at(58.,20.),Some(Icon::Link2),"保持当前宽高比",false,self.m.ratio==0){
                self.m.toggle_ratio();
            }
            dimension(ui,box_at(78.,34.),1,&mut self.m,extra.locked);
            if resize{
                let tip=if extra.locked{"解除画框尺寸锁定"}else{"锁定画框尺寸，仍可平移和缩放查看"};
                let symbol=if extra.locked{Icon::Lock}else{Icon::LockOpen};
                if button(ui,4,box_at(113.,25.),Some(symbol),tip,extra.locked,false){
                    extra.locked=!extra.locked;
                }
            }else{
                reset=button(ui,4,box_at(113.,25.),Some(Icon::RotateCcw),"恢复完整裁剪框",false,false);
            }
        }
        if reset{
            let mut m=Model::new(self.m.kind,d.editor.doc());
            m.rect=[0.,0.,m.size[0],m.size[1]];
            *extra=Sketch::new(&mut m);extra.bar=bar.expand(2.);
            self.m=m;self.fit=true;
        }
        if button(ui,5,box_at(desired.x-25.,24.),Some(Icon::Check),"确认",false,false){self.confirm=true;}
        if !self.error.is_empty()||extra.locked||extra.line{
            let text=if !self.error.is_empty(){self.error.as_str()}
                else if extra.locked{"尺寸已锁定，可平移或缩放查看"}else{"沿水平或垂直边缘拖动"};
            let at=bar.center_bottom()+vec2(0.,11.*scale);
            let font=FontId::proportional(10.*scale);
            let galley=ui.painter().layout(text.into(),font,TEXT,(outer.width()-40.).min(320.*scale));
            let label=Rect::from_center_size(at,galley.size()+vec2(14.,7.));
            ui.painter().rect_filled(label,4.,C::from_black_alpha(184));
            ui.painter().galley(label.min+vec2(7.,3.5),galley,TEXT);
        }else if level&&self.m.angle!=0.{
            let at=bar.center_bottom()+vec2(0.,12.*scale);
            let pad=Rect::from_center_size(at,vec2(57.,16.)*scale);
            ui.painter().rect_filled(pad,4.,C::from_black_alpha(165));
            ui.painter().text(at,Align2::CENTER_CENTER,format!("{:.2}°",-self.m.angle),FontId::proportional(10.*scale),TEXT);
        }
        close
    }
    pub(super) fn sketch_page(&mut self,d:&mut Desk,ctx:&Context)->bool{
        self.keys(ctx);
        self.m.grid=0;
        let before=self.m;
        let mut close=false;
        let size=ctx.screen_rect().size();
        let touch=d.android||size.x<780.;
        let modal=egui::Modal::new("compact-canvas-tools".into()).frame(egui::Frame::NONE).show(ctx,|ui|{
            let (outer,_)=ui.allocate_exact_size(size,Sense::hover());
            self.board(d,ui,outer,touch);
            close=self.compact_bar(d,ui,outer);
        });
        if close||modal.should_close(){return false;}
        if self.m!=before&&self.drag.is_none(){
            self.change.get_or_insert(before);
            self.m.normalize();
            self.error.clear();
            ctx.request_repaint();
        }
        if !ctx.input(|i|i.pointer.any_down()){self.finish_change();}
        if std::mem::take(&mut self.confirm)&&self.allowed(){
            let plan=self.m.compact_plan(d.color,d.background);
            if plan.source==rectangle(tx::canvas(d.editor.doc().dimensions()))&&plan.output==d.editor.doc().dimensions(){
                return false;
            }
            let label=self.m.kind.label();
            let mut recorded=self.m;
            // A four-point action carries the exact handedness of an
            // asymmetric flip. An angle alone cannot represent it.
            if self.m.flip!=[false;2]{recorded.kind=Kind::Perspective;}
            let action=d.action_frame(recorded,plan);
            let turn=self.m.pure_turn();
            d.edit_recorded(label,action,move|doc,work|{
                if let Some(basis)=turn{
                    if crop::can_reveal(doc){crop::preserve_for_warp(doc,work)?;}
                    Layout::turn(doc.dimensions(),basis).apply(doc,work)
                }else{plan.apply(doc,work)}
            });
            if !d.edits.busy(){self.error=d.message.clone();return true;}
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::geometry::tests::desk;
    fn creative(code:u16)->Page{
        let mut d=desk();
        d.creative_example(0);
        let mut page=Page::new(&d,code);
        page.view=d.view;page.fit=false;page.snap=false;
        page
    }
    fn send(page:&mut Page,phase:Phase,at:Pos2){
        let p=Pointer{id:1,source:Source::Pen,phase,x:at.x,y:at.y,pressure:0.8,tilt_x:0.,tilt_y:0.,
            azimuth:0.,time_us:1,buttons:1};
        assert!(page.pointer(p,at,egui::Modifiers::default(),false,false));
    }
    #[test]
    fn only_the_drawing_layout_uses_the_compact_canvas_bar(){
        let d=desk();
        for code in [60,62,64,268]{
            assert!(Page::new(&d,code).sketch.is_none());
            assert!(creative(code).sketch.is_some());
        }
        for code in [61,63,65]{assert!(creative(code).sketch.is_none());}
    }
    #[test]
    fn any_crop_edge_moves_and_the_chain_uses_the_current_ratio(){
        let mut page=creative(268);
        let start=page.view.screen(pos2(44.,0.));
        let end=page.view.screen(pos2(44.,22.));
        send(&mut page,Phase::Down,start);send(&mut page,Phase::Up,end);
        assert_eq!(page.m.rect,[0.,22.,264.,142.]);
        page.m.toggle_ratio();
        page.m.set_size_locked_axis(0,132);
        assert_eq!(page.m.result(),[132,60]);
        page.m.toggle_ratio();
        page.m.set_size_locked_axis(1,48);
        assert_eq!(page.m.result(),[132,48]);
    }
    #[test]
    fn dragging_outside_the_image_does_not_move_the_fixed_edge(){
        let mut m=creative(268).m;
        m.rect=[23.,21.,155.,117.];
        m.crop_handle(4,[410.,900.],false,false);
        assert_eq!(m.rect,[23.,21.,264.,142.]);
        m.rect=[23.,21.,155.,117.];
        m.toggle_ratio();
        m.crop_handle(0,[-910.,-240.],false,false);
        assert_eq!(m.rect[2..],[155.,117.]);
        assert_eq!(m.rect[0],0.);
        assert!(m.rect[1]>=0.);
        m.rect=[32.,28.,164.,124.];
        m.crop_handle(7,[-200.,0.],false,true);
        assert_eq!(center(m.rect),[98.,76.]);
        assert_eq!(m.rect[3],142.);
    }
    #[test]
    fn locked_resize_keeps_the_frame_and_still_allows_navigation(){
        let mut p=creative(60);
        p.sketch.as_mut().unwrap().locked=true;
        let before=p.view.pan;
        let at=p.view.screen(pos2(264.,142.));
        send(&mut p,Phase::Down,at);
        send(&mut p,Phase::Up,at+vec2(50.,40.));
        assert_eq!(p.m.result(),[264,142]);
        assert!((p.view.pan-before).length_sq()>100.);
        p.m.set_size_locked_axis(0,132);
        assert_eq!(p.m.result(),[132,71]);
    }
    #[test]
    fn inverse_sampling_corners_match_the_mirrored_rotated_preview(){
        let mut p=creative(64);
        p.m.level_drag([5.,3.],[135.,26.],true,false,1.);
        assert!(p.m.angle>9.);
        for flip in [[false,false],[true,false],[false,true],[true,true]]{
            p.m.flip=flip;
            let plan=p.m.compact_plan([0;3],[0;3]);
            assert!(tx::convex(plan.source));
            let display=p.m.preview_view(p.view);
            for (input,output) in plan.source.into_iter().zip(rectangle(p.m.rect)){
                let a=display.screen(pos(input));let b=p.view.screen(pos(output));
                assert!(a.distance(b)<0.001,"{flip:?} {a:?} {b:?}");
            }
        }
        p.m.flip=[false;2];
        p.m.level_drag([5.,3.],[135.,-20.],true,false,1.);
        assert_eq!(p.m.angle,0.);
        assert_eq!(p.m.result(),[264,142]);
        p.m.flip=[true,false];assert_eq!(p.m.pure_turn(),Some(Basis::FlipX));
        p.m.flip=[false,true];assert_eq!(p.m.pure_turn(),Some(Basis::FlipY));
        p.m.flip=[true,true];assert_eq!(p.m.pure_turn(),Some(Basis::Half));
    }
}
