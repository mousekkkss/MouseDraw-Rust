use super::*;
use crate::dock::chrome::section;

pub(super) fn parameter_count(s:&Step)->usize{
    match &s.op{Op::Grade(_)=>9,Op::Filter(r)=>r.values.len(),_=>0}
}
fn cell(r:Rect,i:usize,count:usize)->Rect{
    let w=r.width()/count as f32;
    Rect::from_min_size(r.min+vec2(i as f32*w,0.),vec2(w,r.height()))
}
fn pad(r:Rect,top:f32,height:f32)->Rect{
    Rect::from_min_size(r.min+vec2(0.,top),vec2(r.width(),height))
}
fn focus_picker(ui:&mut Ui,r:Rect,step:&mut Step,last:&mut fx::Focus){
    let mut u=section(ui,"focus-choice",r);
    let name=match step.focus{None=>"全图",Some(f) if f.band.is_some()=>"带状",_=>"焦点"};
    egui::ComboBox::from_id_salt("effect-falloff").width(r.width()).selected_text(name).show_ui(&mut u,|ui|{
        if ui.selectable_label(step.focus.is_none(),"全图").clicked(){
            if let Some(m)=step.focus.take(){*last=m;}
        }
        for (title,band)in [("焦点",false),("带状",true)]{
            let active=step.focus.is_some_and(|f|f.band.is_some()==band);
            if ui.selectable_label(active,title).clicked(){
                let mut f=step.focus.unwrap_or(*last);
                f.band=band.then_some(f.band.unwrap_or(0.));
                *last=f;step.focus=Some(f);
            }
        }
        if let Some(f)=&mut step.focus{
            ui.checkbox(&mut f.invert,"反转蒙版");
            ui.separator();
            ui.label("内圈 · 画布短边");
            let mut a=f.inner*100.;
            if ui.add(egui::DragValue::new(&mut a).range(0.0..=f.outer*100.).speed(0.25).suffix("%")).changed(){
                f.inner=(a/100.).min(f.outer);
            }
            ui.label("外圈 · 画布短边");
            let mut b=f.outer*100.;
            if ui.add(egui::DragValue::new(&mut b).range(f.inner*100.0..=800.).speed(0.25).suffix("%")).changed(){
                f.outer=(b/100.).clamp(f.inner,8.);
            }
            if let Some(x)=&mut f.band{
                let mut a=x.to_degrees();
                if ui.add(egui::DragValue::new(&mut a).range(-180.0..=180.).suffix("°").speed(0.1)).changed(){
                    *x=a.to_radians();
                }
            }
            if ui.button("重置范围").clicked(){
                *f=fx::Focus{band:f.band.map(|_|0.),..Default::default()};
            }
            *last=*f;
        }
    });
}

fn slider(ui:&mut Ui,area:Rect,s:&mut Step,k:usize,scale:f32){
    let (mut value,low,high,quantum,title,unit)=match &s.op{
        Op::Grade(g)=>(g.values[k],-100.,100.,0.1,fx::Grade::LABELS[k],"%"),
        Op::Filter(r) if !r.values.is_empty()=>{
            let p=fx::definition(r.code).unwrap().params[k];
            (r.value(k),p.low,p.high,p.quantum,p.label,"")
        }
        _=>(f64::from(s.opacity)*100./65535.,0.,100.,0.1,"强度","%"),
    };
    let from=area.left()+7.*scale;
    let to=area.right()-60.*scale;
    let span=(to-from).max(1.);
    let pos=|value:f64|from+span*((value-low)/(high-low).max(f64::EPSILON)).clamp(0.,1.)as f32;
    let r=Rect::from_min_max(area.min,pos2(to+8.*scale,area.bottom()));
    let response=ui.interact(r,ui.id().with(("fx-range",k)),Sense::click_and_drag());
    let old=value;
    if response.is_pointer_button_down_on()&&let Some(p)=response.interact_pointer_pos(){
        let raw=low+(high-low)*((p.x-from)/span).clamp(0.,1.)as f64;
        let q=quantum.max(0.0001);
        value=(low+((raw-low)/q).round()*q).clamp(low,high);
    }
    if response.double_clicked(){
        value=match &s.op{
            Op::Grade(_)=>0.,
            Op::Filter(r)if !r.values.is_empty()=>fx::definition(r.code).unwrap().params[k].initial,
            _=>100.,
        };
    }
    let edit=Rect::from_min_max(pos2(to+10.*scale,area.top()+3.*scale),area.max-vec2(0.,3.*scale));
    ui.put(edit,egui::DragValue::new(&mut value).speed(quantum.max(0.1)).max_decimals(2)
        .range(low..=high).suffix(unit)).on_hover_text(title);
    if old!=value{
        match &mut s.op{
            Op::Grade(g)=>g.values[k]=value,
            Op::Filter(r)if !r.values.is_empty()=>r.values[k]=value,
            _=>s.opacity=(value*655.35).round()as u16,
        }
    }
    let y=area.center().y;
    let p=ui.painter();
    p.hline(from..=to,y,Stroke::new(1.4*scale,C::from_gray(84)));
    let begin=pos(0.);
    let x=pos(value);
    p.hline(begin.min(x)..=begin.max(x),y,Stroke::new(1.7*scale,TEXT));
    p.circle_filled(pos2(x,y),scale*if response.dragged(){7.8}else{6.3},C::WHITE);
}

fn parameters(ui:&mut Ui,r:Rect,step:&Step,selected:&mut usize,scale:f32){
    let n=parameter_count(step);
    let mut area=section(ui,"floating-controls",r.shrink2(vec2(2.,0.)));
    let p=area.painter().clone();
    let w=(r.width()/n as f32).max(48.*scale);
    egui::ScrollArea::horizontal().id_salt("grade-scroll").show(&mut area,|ui|{
        ui.spacing_mut().item_spacing.x=0.;
        ui.horizontal(|ui|{
            for i in 0..n{
                let (slot,hit)=ui.allocate_exact_size(vec2(w,r.height()),Sense::click());
                if hit.clicked(){*selected=i;}
                let on=i==*selected;
                let color=if on{TEXT}else{DIM};
                let label=match &step.op{
                    Op::Grade(_)=>fx::Grade::LABELS[i],
                    Op::Filter(v)=>fx::definition(v.code).unwrap().params[i].label,
                    _=>"",
                };
                if on{p.rect_filled(slot.shrink(2.),7.,C::from_white_alpha(11));}
                let center=slot.center();
                let mark=if matches!(step.op,Op::Grade(_)){
                    [Icon::Sun,Icon::Contrast,Icon::CircleDot,Icon::Moon,Icon::Blend,Icon::Sparkles,Icon::SlidersHorizontal,Icon::Palette,Icon::RotateCcw][i]
                }else{Icon::Settings2};
                glyph(ui,Rect::from_center_size(center-vec2(0.,7.)*scale,Vec2::splat(20.*scale)),mark,15.*scale,color);
                p.with_clip_rect(slot.intersect(ui.clip_rect())).text(center+vec2(0.,10.)*scale,Align2::CENTER_CENTER,
                    label,FontId::proportional((w/label.chars().count().max(1)as f32-0.7).clamp(8.,11.*scale.max(0.8))),color);
            }
        });
    });
}

impl Panel{
    pub(super) fn dock(&mut self,s:&mut Session,d:&Desk,ui:&mut Ui,l:Layout,action:&mut Action){
        let a=l.scale;
        let tools=l.history;
        let bar=l.bar;
        let w=bar.width();
        let painter=ui.painter().clone();
        painter.rect_filled(tools,11.,PANEL);
        painter.rect_filled(bar,if l.curve{13.}else{8.},PANEL);
        let free=self.drag.is_none()&&!self.auto_accept;
        let now=Setting::current(&s.step);
        let mut navigate=None;
        if icon(ui,cell(tools,0,4),"fx-back",Icon::Undo2,"撤销调整",false,free&&!self.history.past.is_empty()).clicked(){navigate=Some(false);}
        if icon(ui,cell(tools,1,4),"fx-again",Icon::Redo2,"重做调整",false,free&&!self.history.future.is_empty()).clicked(){navigate=Some(true);}
        if icon(ui,cell(tools,2,4),"fx-reset",Icon::RotateCcw,"重置当前参数",false,free).clicked(){
            if l.curve{self.graph.reset(&mut s.step);}
            else{match &mut s.step.op{
                Op::Filter(r)=>*r=fx::definition(r.code).unwrap().defaults(d.color,d.background),
                Op::Grade(g)=>*g=fx::Grade::default(),
                _=>{}
            }s.step.opacity=65535;}
        }
        if l.curve{
            let k=self.graph.channel;
            let len=chart::line(&s.step,k).len();
            let can=self.graph.point.is_some_and(|i|i>0&&i+1<len);
            if icon(ui,cell(tools,3,4),"fx-cut",Icon::Trash2,"删除所选控制点",false,can&&free).clicked(){
                self.graph.delete(&mut s.step);
            }
        }else if icon(ui,cell(tools,3,4),"fx-fit",Icon::Maximize,"适合窗口",false,free).clicked()
            &&let Some(v)=&mut self.view{v.fit();}
        let row=pad(bar,1.*a,42.*a);
        let n=if l.curve{8}else{10};
        let close=icon(ui,cell(row,0,n),"fx-leave",Icon::X,"取消",false,true);
        if close.clicked(){*action=Action::Cancel;}
        let commit=icon(ui,cell(row,n-1,n),"fx-commit",Icon::Check,"确认调整",false,free&&s.error.is_empty());
        if commit.clicked(){self.auto_accept=true;ui.ctx().request_repaint();}
        let peek=if l.curve{
            for (i,name) in chart::NAMES.into_iter().enumerate(){
                let r=cell(row,i+1,8);
                let hit=ui.interact(r,ui.id().with(("curve-channel",i)),Sense::click());
                if free&&hit.clicked(){self.graph.channel=i;self.graph.point=None;}
                let active=i==self.graph.channel;
                if active||hit.hovered(){painter.circle_filled(r.center(),r.width().min(r.height())*0.46,ACTIVE);}
                painter.text(r.center(),Align2::CENTER_CENTER,name,FontId::proportional(17.*a),if active{TEXT}else{DIM});
                hit.on_hover_text(["总通道","红","绿","蓝","透明度"][i]);
            }
            cell(row,6,8)
        }else{
            let picker=Rect::from_center_size(bar.center_top()+vec2(-13.,24.)*a,vec2(111.,29.)*a);
            focus_picker(ui,picker,&mut s.step,&mut self.last_focus);
            let flip=Rect::from_center_size(pos2(picker.right()+23.*a,row.center().y),Vec2::splat(38.*a));
            if icon(ui,flip,"fx-inset",Icon::FlipHorizontal2,"反转范围",s.step.focus.is_some_and(|f|f.invert),s.step.focus.is_some()&&free).clicked()
                &&let Some(f)=&mut s.step.focus{f.invert=!f.invert;self.last_focus=*f;}
            let offset=w*0.1;
            if w>388.*a{
                painter.text(pos2(bar.left()+offset+4.*a,row.center().y),Align2::LEFT_CENTER,
                    s.step.op.name().chars().take(6).collect::<String>(),FontId::proportional(11.5*a),DIM);
            }
            let params=parameter_count(&s.step);
            self.selected=self.selected.min(params.saturating_sub(1));
            if params>1{parameters(ui,pad(bar,82.*a,50.*a),&s.step,&mut self.selected,a);}
            let range=pad(bar,45.*a,36.*a);
            let rail=Rect::from_min_max(pos2(bar.left()+offset,range.top()),pos2(bar.right()-offset,range.bottom()));
            let focus_on=s.step.focus.is_some();
            if icon(ui,cell(range,0,10),"fx-enable",Icon::Focus,"启用或暂时解除范围",focus_on,free).clicked(){
                if let Some(f)=s.step.focus.take(){self.last_focus=f;}
                else{s.step.focus=Some(self.last_focus);}
            }
            slider(ui,rail,&mut s.step,self.selected,a);
            cell(range,9,10)
        };
        let eye=icon(ui,peek,"fx-eye",if self.preview{Icon::Eye}else{Icon::EyeOff},"按住比较原图",self.preview,free);
        self.preview=eye.is_pointer_button_down_on();
        if let Some(redo)=navigate{
            self.history.step(&mut s.step,redo);
            self.graph.point=None;
        }else if now!=Setting::current(&s.step)&&self.history.held.is_none(){
            if ui.input(|i|i.pointer.any_down()){self.history.held=Some(now);}
            else{self.history.push(now);}
        }
    }
}
