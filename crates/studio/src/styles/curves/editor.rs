//! An expanded contour is a view of the preset until the first edit. A
//! touch can select a knot without nudging it or converting the preset.
use super::*;
use egui::Pos2;

#[derive(Default)]
pub(in crate::styles) struct CurveState{
    pub open:bool,
    node:usize,
    offset:Option<Vec2>,
    keyboard:Option<egui::Id>,
}
impl CurveState{
    pub fn focused(&self,ctx:&Context)->bool{
        self.open&&self.keyboard.is_some_and(|id|ctx.memory(|m|m.has_focus(id)))
    }
    fn insert(&mut self,list:&mut Vec<Knot>,x:f64,y:f64)->bool{
        if list.len()>=32||x<=0.||x>=1.||list.iter().any(|p|(p.x-x).abs()<1./65535.){return false}
        let index=list.partition_point(|p|p.x<x);
        if index==0||index==list.len(){return false}
        list.insert(index,Knot{x,y:y.clamp(0.,1.),curved:true});
        self.node=index;
        true
    }
    fn remove(&mut self,list:&mut Vec<Knot>)->bool{
        if self.node==0||self.node+1>=list.len(){return false}
        list.remove(self.node);self.node-=1;true
    }
    fn move_knot(&self,list:&mut [Knot],mut next:Knot)->bool{
        let i=self.node;
        next.y=next.y.clamp(0.,1.);
        next.x=if i==0||i+1>=list.len(){list[i].x}else{
            let low=list[i-1].x;let high=list[i+1].x;
            let margin=((high-low)/3.).min(0.001);
            if low+margin>high-margin{list[i].x}else{next.x.clamp(low+margin,high-margin)}
        };
        let changed=next!=list[i];
        list[i]=next;changed
    }
    fn graph(&mut self,ui:&mut Ui,list:&mut Vec<Knot>,preset:Contour,custom:bool)->bool{
        let c=Chrome::from_visuals(ui.visuals());
        let (area,response)=ui.allocate_exact_size(vec2(ui.available_width(),161.),Sense::click_and_drag());
        let r=area.shrink(11.);
        let screen=|v:Knot|pos2(r.left()+v.x as f32*r.width(),r.bottom()-v.y as f32*r.height());
        let norm=|pt:Pos2|Knot{x:f64::from((pt.x-r.left())/r.width()),y:f64::from((r.bottom()-pt.y)/r.height()),curved:true};
        let mut changed=false;
        if response.drag_started()||response.clicked(){
            response.request_focus();self.keyboard=Some(response.id);
            if let Some(point)=ui.input(|i|i.pointer.press_origin()).or_else(||response.interact_pointer_pos()){
                let closest=list.iter().enumerate().min_by(|(_,a),(_,b)|
                    screen(**a).distance_sq(point).total_cmp(&screen(**b).distance_sq(point))).map_or(0,|(i,_)|i);
                let pt=screen(list[closest]);
                if pt.distance(point)<13.{
                    self.node=closest;self.offset=Some(point-pt);
                    if crate::widgets::double(&response){list[closest].curved=!list[closest].curved;changed=true;}
                }else{
                    let at=norm(point);
                    if self.insert(list,at.x,at.y){changed=true;self.offset=Some(Vec2::ZERO);}
                    else{self.offset=None;}
                }
            }
        }
        if response.dragged()&&let Some(point)=response.interact_pointer_pos()&&let Some(delta)=self.offset{
            let mut next=norm(point-delta);
            next.curved=list[self.node].curved;
            changed|=self.move_knot(list,next);
        }
        if response.drag_stopped()||response.clicked(){self.offset=None;}
        if response.has_focus(){
            let mut next=list[self.node];
            let step=if ui.input(|i|i.modifiers.shift){0.1}else{0.01};
            let mut moved=false;
            for (key,x,y)in [(Key::ArrowLeft,-step,0.),(Key::ArrowRight,step,0.),(Key::ArrowUp,0.,step),(Key::ArrowDown,0.,-step)]{
                if ui.input(|i|i.key_pressed(key)){next.x+=x;next.y+=y;moved=true;}
            }
            if moved{changed|=self.move_knot(list,next);}
            if ui.input(|i|i.key_pressed(Key::Delete)){changed|=self.remove(list);}
        }
        let p=ui.painter_at(area);
        p.rect(r,3.,c.field,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
        for n in 1..4{
            let at=n as f32/4.;
            p.vline(r.left()+at*r.width(),r.y_range(),Stroke::new(0.7,c.edge));
            p.hline(r.x_range(),r.top()+at*r.height(),Stroke::new(0.7,c.edge));
        }
        paint(ui,r,preset,(custom||changed).then_some(list.as_slice()),c.accent);
        for (i,node)in list.iter().enumerate(){
            let ink=if i==self.node{c.accent}else{c.sheet};
            let stroke=Stroke::new(1.5,c.accent);
            if node.curved{p.circle(screen(*node),6.,ink,stroke);}
            else{p.rect(Rect::from_center_size(screen(*node),Vec2::splat(12.)),1.,ink,stroke,egui::StrokeKind::Inside);}
        }
        changed
    }
    pub fn show(&mut self,ui:&mut Ui,source:&mut Option<Vec<Knot>>,preset:Contour){
        let mut list=source.clone().unwrap_or_else(||defaults(preset));
        if list.len()<2{return}
        self.node=self.node.min(list.len()-1);
        let mut changed=false;let mut reset=false;
        ui.horizontal(|ui|{
            let mut corner=!list[self.node].curved;
            if chrome::check(ui,&mut corner,"角点"){list[self.node].curved=!corner;changed=true;}
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                reset=chrome::tool(ui,Icon::RotateCcw,"恢复预设曲线",36.,false,source.is_some());
                if chrome::tool(ui,Icon::Minus,"移除当前控制点",36.,false,self.node>0&&self.node+1<list.len()){
                    changed|=self.remove(&mut list);
                }
                if chrome::tool(ui,Icon::Plus,"增加控制点",36.,false,list.len()<32){
                    let i=self.node.min(list.len()-2);
                    let x=(list[i].x+list[i+1].x)*0.5;
                    let y=fx::evaluate(preset,(changed||source.is_some()).then_some(&list[..]),x);
                    changed|=self.insert(&mut list,x,y);
                }
            });
        });
        if reset{*source=None;self.node=0;return}
        let label=|i:usize|format!("控制点 {}    {:.1}%  →  {:.1}%",i+1,list[i].x*100.,list[i].y*100.);
        egui::ComboBox::from_id_salt("knots").width(ui.available_width()).selected_text(label(self.node)).show_ui(ui,|ui|{
            for i in 0..list.len(){ui.selectable_value(&mut self.node,i,label(i));}
        });
        changed|=self.graph(ui,&mut list,preset,changed||source.is_some());
        ui.horizontal_wrapped(|ui|{
            let mut node=list[self.node];
            let mut x=node.x*100.;let mut y=node.y*100.;
            ui.label("输入");
            let a=ui.add_enabled(self.node>0&&self.node+1<list.len(),egui::DragValue::new(&mut x).speed(0.1).max_decimals(1).range(0.0..=100.).suffix("%"));
            ui.add_space(10.);ui.label("输出");
            let b=ui.add(egui::DragValue::new(&mut y).speed(0.1).max_decimals(1).range(0.0..=100.).suffix("%"));
            if a.changed()||b.changed(){node.x=x/100.;node.y=y/100.;changed|=self.move_knot(&mut list,node);}
        });
        ui.weak("点击曲线增加控制点，双击切换角点，方向键微调。");
        if changed{*source=Some(list);}
    }
}
fn defaults(preset:Contour)->Vec<Knot>{
    if preset==Contour::Steps{
        let mut out=vec![Knot{x:0.,y:0.,curved:false}];
        for n in 0..4{
            let at=0.125+0.25*n as f64;
            out.push(Knot{x:at-0.0001,y:n as f64/4.,curved:false});
            out.push(Knot{x:at,y:(n+1)as f64/4.,curved:false});
        }
        out.push(Knot{x:1.,y:1.,curved:false});return out
    }
    let count=match preset{Contour::Linear=>1,Contour::Cone=>2,Contour::Ring=>16,_=>8};
    (0..=count).map(|i|{
        let x=i as f64/count as f64;
        Knot{x,y:fx::evaluate(preset,None,x),curved:preset!=Contour::Cone}
    }).collect()
}
pub(super) fn paint(ui:&Ui,area:Rect,preset:Contour,points:Option<&[Knot]>,color:C){
    let steps=if area.width()<64.{40}else{156};
    let dots=(0..=steps).map(|i|{
        let x=i as f64/steps as f64;
        pos2(area.left()+x as f32*area.width(),area.bottom()-fx::evaluate(preset,points,x)as f32*area.height())
    }).collect::<Vec<_>>();
    ui.painter().add(egui::Shape::line(dots,Stroke::new(1.75,color)));
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn editable_curves_never_cross_or_delete_an_endpoint(){
        let mut state=CurveState::default();
        for &preset in Contour::ALL{
            let mut list=defaults(preset);
            state.node=0;
            assert!(!state.remove(&mut list));
            assert!(state.insert(&mut list,0.374,0.81));
            assert!(state.move_knot(&mut list,Knot{x:-1.,y:1.05,curved:false}));
            assert!(list.windows(2).all(|p|p[0].x<p[1].x));
            assert_eq!(list[state.node].y,1.);
            assert!(state.remove(&mut list));
            assert_eq!(list.first().unwrap().x,0.);assert_eq!(list.last().unwrap().x,1.);
        }
    }
}
