use super::*;
use egui::StrokeKind;
pub(super) fn insert(line:&mut Vec<Knot>,x:u16,y:u16)->usize{
    match line.binary_search_by_key(&x,|p|p.input){
        Ok(i)=>{line[i].output=y;i}
        Err(i) if line.len()<256=>{line.insert(i,Knot{input:x,output:y});i}
        Err(i)=>{let at=i.min(line.len()-1);line[at].output=y;at}
    }
}
fn sample_curve(line:&[Knot])->Vec<Knot>{
    (0..=255u16).map(|n|Knot{input:n*257,output:tone::word(tone::curve(line,(n*257) as f64))}).collect()
}
fn smooth(line:&mut [Knot]){
    let old=line.to_vec();
    for i in 1..line.len()-1{
        line[i].output=((old[i-1].output as u32+old[i+1].output as u32+2*old[i].output as u32+2)/4) as u16;
    }
}
fn bounds(line:&[Knot],i:usize)->(u16,u16){
    let min=if i==0{0}else{line[i-1].input.saturating_add(1)};
    let max=if i+1==line.len(){65535}else{line[i+1].input.saturating_sub(1)};
    (min,max)
}
fn position(area:Rect,p:Knot)->egui::Pos2{
    pos2(area.left()+area.width()*p.input as f32/65535.,area.bottom()-area.height()*p.output as f32/65535.)
}
fn channel(channel:usize,c:Chrome)->C{
    match channel{1=>C::from_rgb(232,84,94),2=>C::from_rgb(69,177,117),3=>C::from_rgb(72,139,226),_=>c.text}
}
impl Panel{
    pub(super) fn auto(&mut self){
        let Some(study)=&self.study else{return};
        for i in 0..3{
            let lo=study.auto.black[i];let hi=study.auto.white[i];
            if lo>=hi{continue}
            if self.model.command==78{
                let k=5*(i+1);
                self.model.values[k]=lo as f64/257.;self.model.values[k+1]=1.;self.model.values[k+2]=hi as f64/257.;
            }else if self.model.command==79{
                self.model.curves[i+1]=vec![Knot{input:lo,output:0},Knot{input:hi,output:65535}]
            }
        }
    }
    pub(super) fn chart(&mut self,ui:&mut Ui){
        let curve=self.model.command==79;
        let c=Chrome::from_visuals(ui.visuals());let hue=channel(self.channel,c);
        if curve{
            ui.horizontal_wrapped(|ui|{
                ui.selectable_value(&mut self.draw,false,"曲线");
                if ui.selectable_value(&mut self.draw,true,"铅笔").clicked(){
                    let line=&mut self.model.curves[self.channel];
                    if line.len()!=256{*line=sample_curve(line)}
                }
                if ui.button("平滑").clicked(){smooth(&mut self.model.curves[self.channel])}
                ui.toggle_value(&mut self.grid,"细网格");
                ui.toggle_value(&mut self.histogram,"直方图");
                if ui.add_enabled(self.study.is_some(),egui::Button::new("自动")).clicked(){self.auto()}
            });
        }
        let width=ui.available_width();
        let (rect,handle)=ui.allocate_exact_size(vec2(width,if curve{(width*0.62).clamp(118.,275.)}else{96.}),if curve{Sense::click_and_drag()}else{Sense::hover()});
        let area=rect.shrink(6.);
        let p=ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(area,0.,c.field);
        if self.histogram&&let Some(study)=&self.study{
            let chart=&study.chart[self.channel];
            let w=area.width()/chart.len() as f32;
            for (i,&n) in chart.iter().enumerate(){
                let x=area.left()+i as f32*w;
                p.rect_filled(Rect::from_min_max(pos2(x,area.bottom()-n*area.height()),pos2(x+w+0.25,area.bottom())),0.,hue.gamma_multiply(0.24));
            }
        }
        if curve{
            let n=if self.grid{10}else{4};
            for t in 1..n{
                let v=t as f32/n as f32;
                p.hline(area.x_range(),area.top()+v*area.height(),Stroke::new(0.75,c.edge));
                p.vline(area.left()+v*area.width(),area.y_range(),Stroke::new(0.75,c.edge));
            }
            p.line_segment([area.left_bottom(),area.right_top()],Stroke::new(0.8,c.grip));
        }
        p.rect_stroke(area,0.,Stroke::new(1.,c.sub),StrokeKind::Inside);
        if !curve{return}
        let line=&mut self.model.curves[self.channel];
        self.point=self.point.min(line.len()-1);
        if handle.is_pointer_button_down_on()&&let Some(pos)=handle.interact_pointer_pos(){
            let x=tone::word(((pos.x-area.left())/area.width()) as f64*65535.);
            let y=tone::word(((area.bottom()-pos.y)/area.height()) as f64*65535.);
            if self.draw{
                if line.len()!=256{*line=sample_curve(line)}
                let at=(x as usize+128)/257;
                let [last,old]=self.brush_position.unwrap_or([at as u16,y]);
                let last=last as usize;
                for i in last.min(at)..=at.max(last){
                    let f=if at==last{1.}else{(i as f64-last as f64)/(at as f64-last as f64)};
                    line[i].output=tone::word(old as f64+f*(y as f64-old as f64));
                }
                self.brush_position=Some([at as u16,y]);self.point=at;
            }else{
                if !self.grab{
                    self.point=line.iter().position(|v|position(area,*v).distance(pos)<9.).unwrap_or_else(||insert(line,x,y));
                    self.grab=true;
                }
                let (a,b)=bounds(line,self.point);
                line[self.point]=Knot{input:x.clamp(a,b),output:y}
            }
        }else{self.grab=false;self.brush_position=None}
        let graph=(0..=256).map(|n|{
            let k=tone::word(n as f64*65535./256.);
            position(area,Knot{input:k,output:tone::word(tone::curve(line,k as f64))})
        }).collect();
        p.add(egui::Shape::line(graph,Stroke::new(1.7,hue)));
        for (i,&knot) in line.iter().enumerate(){
            if line.len()>64&&i!=self.point{continue}
            p.circle(position(area,knot),if i==self.point{4.3}else{3.},if i==self.point{hue}else{c.field},Stroke::new(1.3,hue));
        }
        ui.horizontal_wrapped(|ui|{
            let (lo,hi)=bounds(line,self.point);
            for (text,input) in [("输入",true),("输出",false)]{
                let selected=&mut line[self.point];
                let v=if input{&mut selected.input}else{&mut selected.output};
                let mut n=*v as f64/257.;
                ui.label(text);
                if ui.add(egui::DragValue::new(&mut n).range(0.0..=255.).speed(0.2).max_decimals(4)).changed(){
                    let val=tone::word(n*257.);*v=if input{val.clamp(lo,hi)}else{val}
                }
            }
            ui.weak(format!("{} / {}",self.point+1,line.len()));
            if line.len()>2&&icon(ui,Icon::Trash2,"删除控制点",false,26.).clicked(){
                line.remove(self.point);self.point=self.point.saturating_sub(1);
            }
        });
    }
}
