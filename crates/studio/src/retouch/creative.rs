//! Clone source editing is a preview until the owning pointer lifts. Moving
//! an existing origin keeps its sampling plane, frozen pixels and transform.
use super::*;

pub(super) struct Sample{
    owner:Pointer,
    stamp:Stamp,
    slot:usize,
    start:Pos2,
    offset:egui::Vec2,
    at:Pos2,
    replace:bool,
}
fn point(pos:Pos2)->[f64;2]{[f64::from(pos.x),f64::from(pos.y)]}

impl Desk{
    pub(crate) fn clone_pending(&self)->bool{
        self.retouch.sources.pick||self.retouch.sources.active().is_none()
    }
    pub(crate) fn clone_pick(&mut self){
        self.ensure_retouch();
        self.retouch.sources.pick=!self.retouch.sources.pick;
        self.context.request_repaint();
    }
    pub(crate) fn clone_value(&self,size:bool)->f32{
        let tip=&self.retouch.tips[0];
        if !size{return tip.opacity*0.01}
        if tip.current{tip.linked_size.unwrap_or(self.brushes[0].size)}else{tip.diameter}
    }
    pub(crate) fn set_clone_value(&mut self,size:bool,v:f32){
        let tip=&mut self.retouch.tips[0];
        if !size{tip.opacity=(v*100.).clamp(1.,100.);}
        else if tip.current{tip.linked_size=Some(v.clamp(1.,1200.));}
        else{tip.diameter=v.clamp(1.,1200.);}
    }
    pub(crate) fn clone_parameters(&mut self,ui:&mut Ui)->bool{
        let rt=&mut self.retouch;
        let tip=&mut rt.tips[0];
        let s=&mut rt.sources;
        let mut pick=false;
        let mut setup=false;
        ui.horizontal_wrapped(|u|{
            pick=u.button("重新取样").clicked();
            setup=u.button("仿制源设置…").clicked();
        });
        ui.label("沿画布拖动蓝色靶心，松开后更新取样位置。");
        ui.horizontal_wrapped(|u|{
            ui::range(u,&mut s.range);
            if u.checkbox(&mut s.aligned,"对齐").changed()&&let Some(a)=&mut s.slots[s.index]{a.destination=None;}
        });
        ui.checkbox(&mut s.freeze,"冻结下次取样");
        if ui.checkbox(&mut tip.current,"沿用当前画笔笔尖").changed(){
            tip.linked_size=None;tip.linked_hardness=None;
        }
        if !tip.current{
            ui.label("硬度");
            ui.add(egui::Slider::new(&mut tip.hardness,0.0..=100.).suffix("%"));
            ui.checkbox(&mut tip.pressure,"压力控制大小");
        }
        ui.label("流量");
        ui.add(egui::Slider::new(&mut tip.flow,1.0..=100.).suffix("%"));
        ui.horizontal_wrapped(|u|{u.label("混合模式");ui::blend(u,&mut rt.blend,false);});
        if pick{s.pick=true;}
        if setup{self.retouch_command(296);}
        pick||setup
    }
    pub(crate) fn clone_anchor_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if let Some(mut sample)=self.retouch.sample_drag.take(){
            if (p.source,p.id)!=(sample.owner.source,sample.owner.id){
                if sample.owner.source==Source::Finger&&p.phase==Phase::Down{
                    if p.source==Source::Finger{
                        self.gesture(sample.owner,sample.start);
                        self.gesture(p,pos);
                        return true
                    }
                    return false
                }
                self.retouch.sample_drag=Some(sample);
                return true
            }
            self.context.request_repaint();
            if matches!(p.phase,Phase::Leave|Phase::Cancel)||!pos.is_finite()||!self.creative_active()
                ||self.input.extra!=Some(275)||self.retouch.sources.index!=sample.slot
                ||self.projects.current.key!=sample.stamp.project{return true}
            if p.phase==Phase::Move||p.phase==Phase::Up{
                let q=self.view.document(pos)+sample.offset;
                if q.is_finite(){sample.at=q;}
            }
            if p.phase!=Phase::Up{
                self.retouch.sample_drag=Some(sample);
                return true
            }
            if !sample.stamp.valid(self)||!self.view.hit(self.view.screen(sample.at)){
                self.message="取样点未更改".into();
                return true
            }
            if sample.replace{
                let mut sources=std::mem::take(&mut self.retouch.sources);
                self.message=match sources.select(self,point(sample.at)){
                    Ok(())=>format!("已设置仿制源 {}",sources.index+1),Err(e)=>e,
                };
                self.retouch.sources=sources;
            }else if (pos-sample.start).length_sq()>=1.
                &&let Some(a)=&mut self.retouch.sources.slots[sample.slot]{
                a.point=point(sample.at);
                a.destination=None;
                a.healing_destination=None;
            }
            self.retouch.overlay=Default::default();
            return true
        }
        if p.phase!=Phase::Down||p.buttons&6!=0||self.input.extra!=Some(275)||!self.creative_active()
            ||self.input.contact.is_some()||self.input.ui.is_some()||self.input.space||self.input.pan.is_some()
            ||self.input.gesture.active()||self.input.pan_tool||self.input.zoom_tool||self.input.turn_tool
            ||self.retouch.modal()||self.retouch.editing()||self.paint.busy()||self.editor.drawing()
            ||!self.in_canvas(pos)||!self.view.hit(pos){return false}
        self.ensure_retouch();
        let replace=self.clone_pending()||self.raw.modifiers.alt;
        let q=self.view.document(pos);
        let at=if replace{
            if p.source==Source::Finger&&!self.retouch.sources.pick&&!self.finger_paint{return false}
            q
        }else if let Some(anchor)=self.retouch.sources.active(){
            let [x,y]=anchor.point;
            let a=pos2(x as f32,y as f32);
            if self.view.screen(a).distance(pos)>if p.source==Source::Finger{24.}else{15.}{return false}
            a
        }else{return false};
        self.retouch.sample_drag=Some(Sample{owner:p,stamp:Stamp::new(self),slot:self.retouch.sources.index,
            start:pos,offset:at-q,at,replace});
        self.input.hover=None;
        self.timing.control();
        self.context.request_repaint();
        true
    }
    pub(crate) fn draw_clone_anchor(&self,p:&egui::Painter){
        if self.input.extra!=Some(275)||self.retouch.painting.captured()||self.retouch.modal()||self.focus{return}
        let preview=self.retouch.sample_drag.as_ref();
        let point=preview.map(|s|s.at).or_else(||{
            let [x,y]=self.retouch.sources.active()?.point;
            Some(pos2(x as f32,y as f32))
        });
        let Some(at)=point.map(|v|self.view.screen(v))else{
            p.text(self.view.rect.center_bottom()-vec2(0.,44.),egui::Align2::CENTER_CENTER,
                "用笔点按画布选取克隆源",egui::FontId::proportional(14.),C::from_rgb(72,145,237));
            return
        };
        let c=if preview.is_some()&&!self.view.hit(at){C::from_rgb(229,73,69)}else{C::from_rgb(58,147,247)};
        p.circle(at,15.,C::from_black_alpha(98),Stroke::new(2.,C::WHITE));
        p.circle_stroke(at,13.,Stroke::new(2.,c));
        for d in [vec2(0.,18.),vec2(18.,0.)]{
            for sign in [-1.,1.]{
                p.line_segment([at+d*(0.35*sign),at+d*sign],Stroke::new(1.6,C::WHITE));
            }
        }
        p.circle_filled(at,2.5,c);
        if let Some(s)=preview{
            let label=format!("{:.1}, {:.1}",s.at.x,s.at.y);
            let r=Rect::from_center_size(at-vec2(0.,43.),vec2(136.,26.));
            p.rect_filled(r,8.,C::from_black_alpha(205));
            p.text(r.center(),egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(12.),C::WHITE);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn pen(phase:Phase)->Pointer{Pointer{id:4,source:Source::Pen,phase,x:0.,y:0.,pressure:0.5,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:10,buttons:1}}
    fn studio()->Desk{
        let mut d=Desk::new(Default::default(),true,None);
        d.creative_example(0);
        d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(1120.,780.)));
        assert!(d.run_command(275));
        d
    }
    #[test]
    fn drag_replaces_neither_origin_nor_frozen_source_until_commit(){
        let mut d=studio();
        let c=d.view.rect.center();
        let next=c+vec2(38.,29.);
        d.retouch.sources.freeze=true;
        assert!(d.clone_anchor_pointer(pen(Phase::Down),c));
        assert!(d.retouch_pointer(pen(Phase::Up),c));
        let before=d.retouch.sources.active().unwrap().point;
        assert!(d.clone_anchor_pointer(pen(Phase::Down),c));
        assert!(d.retouch_pointer(pen(Phase::Move),next));
        assert!(d.retouch_pointer(pen(Phase::Cancel),next));
        assert_eq!(d.retouch.sources.active().unwrap().point,before);
        assert!(d.clone_anchor_pointer(pen(Phase::Down),c));
        assert!(d.retouch_pointer(pen(Phase::Up),next));
        let current=d.retouch.sources.active().unwrap();
        assert_eq!(current.point,point(d.view.document(next)));
        assert!(current.fixed.is_some());
        assert!(!d.retouch_captured());
    }
    #[test]
    fn dismiss_source_move_or_release_off_canvas_cannot_paint(){
        let mut d=studio();
        let before=d.editor.revision();
        let c=d.view.rect.center();
        d.clone_anchor_pointer(pen(Phase::Down),c);
        assert!(d.retouch_cancel());
        assert!(!d.retouch_captured());
        d.clone_anchor_pointer(pen(Phase::Down),c);
        d.retouch_pointer(pen(Phase::Up),pos2(-8.,-8.));
        assert!(d.retouch.sources.active().is_none());
        assert_eq!(d.editor.revision(),before);
    }
}
