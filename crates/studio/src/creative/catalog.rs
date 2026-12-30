use super::*;
use crate::drafting::Shape as Draft;
use egui::Painter;

#[derive(Default)]
pub(super) struct Row{
    drag:Option<f32>,
    shown:Option<f32>,
}
impl Row{
    pub(super) fn shift(stored:&mut u8,by:i32,count:usize){
        *stored=(i32::from(*stored)+by).clamp(0,count.saturating_sub(4) as i32)as u8;
    }
    fn place(&mut self,target:f32,elapsed:f32)->f32{
        if let Some(pos)=self.drag{self.shown=Some(pos);return pos}
        let old=self.shown.unwrap_or(target);
        let next=old+(target-old)*(1.-(-elapsed.clamp(0.001,0.05)*22.).exp());
        let value=if (next-target).abs()<0.003{target}else{next};
        self.shown=Some(value);
        value
    }
}
#[derive(Clone,Copy)]
enum Item{
    Command(u16),Aid(Aux),Shape(Draft),Mirror(u8),Space(Kind),Lens(u8),Navigator,Reference,
}
use Item::{Aid,Command,Lens,Mirror,Navigator,Reference,Shape,Space};

const MENU:[(&str,&[(&str,Item)]);6]=[
    ("工具",&[
        ("排线",Aid(Aux::Hatch)),("懒人笔",Aid(Aux::Lazy)),("导航器",Navigator),("吸管",Command(261)),
        ("油漆桶",Command(269)),("渐变",Command(270)),("文字",Command(267)),("裁剪",Command(268)),
        ("标尺测量",Command(244)),("套索",Command(272)),("魔棒",Command(273)),("移动",Command(264))
    ]),
    ("参考线",&[
        ("直尺",Aid(Aux::Line)),("椭圆尺",Aid(Aux::Ellipse)),("参考线",Command(225)),("参考图",Reference),
        ("网格",Command(215)),("尺规",Command(230)),("智能参考线",Command(221)),("吸附设置",Command(229))
    ]),
    ("形状",&[
        ("钢笔",Shape(Draft::Pen)),("矩形",Shape(Draft::Rectangle)),("弧形",Shape(Draft::Arc)),("椭圆",Command(340)),
        ("直线",Command(339)),("多边形",Command(341)),("箭头",Command(342)),("自定形状",Command(343)),
        ("矢量钢笔",Command(285)),("矢量矩形",Command(274)),("路径选择",Command(289))
    ]),
    ("对称",&[
        ("垂直",Mirror(0)),("水平",Mirror(1)),("径向",Mirror(2)),("万花筒",Mirror(3)),("双轴",Mirror(4))
    ]),
    ("透视",&[
        ("一点",Space(Kind::Perspective1)),("两点",Space(Kind::Perspective2)),("三点",Space(Kind::Perspective3)),
        ("曲线",Space(Kind::Fisheye)),("等距",Space(Kind::Isometric)),("方格",Space(Kind::Grid)),
    ]),
    ("相机",&[
        ("广角",Lens(0)),("标准",Lens(1)),("长焦",Lens(2)),("鱼眼",Lens(3)),("俯视",Lens(4)),("仰视",Lens(5)),
        ("移轴",Lens(6)),("显影",Command(287))
    ]),
];

pub(super) fn symbol(a:Aux)->Icon{
    match a{
        Aux::Line=>Icon::Ruler,Aux::Ellipse=>Icon::Circle,Aux::Hatch=>Icon::AlignJustify,
        Aux::Lazy=>Icon::Spline,Aux::Symmetry=>Icon::FlipHorizontal2,Aux::Space=>Icon::Box,
    }
}
fn icon_for(item:Item)->Icon{
    match item{
        Command(code)=>match code{
            261=>Icon::Pipette,269=>Icon::PaintBucket,270=>Icon::Blend,267=>Icon::Type,268=>Icon::Crop,
            244=>Icon::Ruler,272=>Icon::Lasso,273=>Icon::Wand,264=>Icon::Move,
            225=>Icon::Plus,215=>Icon::Grid2X2,230=>Icon::DraftingCompass,221=>Icon::Magnet,229=>Icon::Settings2,
            340=>Icon::Circle,339=>Icon::Minus,341=>Icon::Hexagon,342=>Icon::ArrowUpRight,343=>Icon::Star,
            274=>Icon::Square,285=>Icon::PenTool,289=>Icon::MousePointer2,_=>Icon::SlidersHorizontal,
        }
        Shape(Draft::Pen)=>Icon::PenTool,Shape(Draft::Rectangle)=>Icon::Square,Shape(Draft::Arc)=>Icon::Spline,
        Aid(a)=>symbol(a),Navigator=>Icon::Map,Reference=>Icon::Image,Mirror(_)=>Icon::FlipHorizontal2,
        Space(_)=>Icon::Box,Lens(n)=>match n{
            0=>Icon::ZoomOut,1=>Icon::Camera,2=>Icon::ZoomIn,3=>Icon::Aperture,
            4=>Icon::ArrowDown,5=>Icon::ArrowUp,_=>Icon::Move,
        },
    }
}
fn camera(which:u8)->(Kind,guides::Camera){
    let mut cam=guides::Camera{fov:65.,yaw:32.,pitch:15.,..Default::default()};
    let mut kind=Kind::Perspective3;
    match which{
        0=>cam.fov=106.,1=>cam.fov=55.,2=>cam.fov=25.,
        3=>{kind=Kind::Fisheye;cam.fov=192.;}
        4=>cam.pitch=55.,5=>cam.pitch=-55.,
        _=>{kind=Kind::Perspective2;cam.shift_y=-29.;cam.pitch=0.;}
    }
    (kind,cam)
}
fn mirror(which:u8)->Symmetry{
    match which{
        0=>Symmetry::X,1=>Symmetry::Y,2=>Symmetry::fan(6,1.,false,false),
        3=>Symmetry::fan(6,1.,true,false),_=>Symmetry::XY
    }
}
fn selected(d:&Desk,item:Item)->bool{
    match item{
        Aid(a)=>d.creative_enabled(a),
        Navigator=>d.creative.navigator.open,
        Reference=>false,
        Command(215)=>d.grid,
        Command(221)=>d.aids.preferences().smart,
        Command(code)=>d.tool_id()==code,
        Shape(mode)=>d.drafting.shape()==Some(mode),
        Mirror(n)=>{
            let sym=d.shell.options.symmetry;
            if n==2||n==3{matches!(sym.base(),Symmetry::Radial(_))&&sym.detail().2==(n==3)}
            else{sym.base()==mirror(n)}
        }
        Space(k)=>d.creative.space.as_ref().is_some_and(|s|s.kind()==k),
        Lens(n)=>d.creative.space.as_ref().is_some_and(|s|{
            let (kind,cam)=camera(n);
            s.kind()==kind&&s.rule().camera.as_ref()==Some(&cam)
        }),
    }
}
fn stencil(p:&Painter,center:Pos2,item:Item,color:C){
    let stroke=Stroke::new(1.65,color);
    let mark=|a:f32,b:f32,c:f32,d:f32|{p.line_segment([center+vec2(a,b),center+vec2(c,d)],stroke);};
    let spokes=|n:usize|{
        for i in 0..n{
            let d=Vec2::angled(TAU*i as f32/n as f32);
            p.line_segment([center+d*2.,center+d*13.],stroke);
        }
    };
    match item{
        Mirror(n)=>{
            if n==2{spokes(8)}
            else if n==3{
                spokes(12);
                p.circle_stroke(center,9.,stroke);
            }else{
                if n!=1{mark(0.,-13.,0.,13.);}
                if n!=0{mark(-13.,0.,13.,0.);}
                if n<2{
                    for s in [-1.,1.]{
                        let path=if n==0{[vec2(s*4.,-8.),vec2(s*12.,8.),vec2(s*4.,8.)]}
                            else{[vec2(-8.,s*4.),vec2(8.,s*12.),vec2(8.,s*4.)]};
                        p.add(egui::Shape::closed_line(path.map(|v|center+v).to_vec(),stroke));
                    }
                }
            }
        }
        Space(Kind::Grid)=>{
            for i in [-10.,0.,10.]{mark(i,-10.,i,10.);mark(-10.,i,10.,i);}
        }
        Space(Kind::Isometric)=>{
            for i in 0..6{
                let a=Vec2::angled(PI*i as f32/3.+FRAC_PI_2);
                let b=Vec2::angled(PI*(i+1)as f32/3.+FRAC_PI_2);
                p.line_segment([center+a*13.,center+b*13.],stroke);
                if i%2==0{p.line_segment([center,center+a*13.],stroke);}
            }
        }
        Space(Kind::Fisheye)|Aid(Aux::Ellipse)=>{
            for (x,y) in [(13.,7.),(6.,13.),(13.,13.)]{
                let path=(0..32).map(|i|{
                    let t=TAU*i as f32/32.;
                    center+vec2(x*t.cos(),y*t.sin())
                }).collect();
                p.add(egui::Shape::closed_line(path,stroke));
                if matches!(item,Aid(_)){break}
            }
        }
        Space(kind)=>{
            let vps=match kind{Kind::Perspective1=>&[(0.,-4.)][..],Kind::Perspective2=>&[(-13.,-5.),(13.,-5.)][..],
                _=>&[(-13.,-5.),(13.,-5.),(0.,12.)][..]};
            mark(-14.,-5.,14.,-5.);
            for &(x,y) in vps{
                p.circle_filled(center+vec2(x,y),2.6,color);
                let target=if y>0.{-11.}else{10.};
                for end in [-10.,10.]{mark(x,y,end,target);}
            }
        }
        Aid(Aux::Hatch)=>{
            for i in -2..=2{let x=i as f32*4.1;mark(x-4.,11.,x+4.,-11.);}
        }
        _=>{p.text(center,Align2::CENTER_CENTER,char::from(icon_for(item)),FontId::new(25.,egui::FontFamily::Name("lucide".into())),color);}
    }
}
impl Desk{
    fn creative_choose(&mut self,item:Item){
        self.creative.pane=None;
        match item{
            Aid(kind)=>self.creative_select(kind),
            Command(code)=>{self.run_command(code);}
            Reference=>self.reference_from_file(),
            Navigator=>{
                if self.creative.navigator.open{self.creative.navigator.close();}
                else{self.creative.navigator.open=true;}
            }
            Shape(mode)=>{
                self.creative_abort_drag();
                self.creative.space=None;
                self.tracing.select(Axis::Off);
                self.drafting_select((self.drafting.shape()!=Some(mode)).then_some(mode));
            }
            Mirror(n)=>self.choose_symmetry(mirror(n)),
            Space(k)=>self.choose_space(k),
            Lens(n)=>{
                let (kind,cam)=camera(n);
                self.choose_space(kind);
                let dimensions=self.editor.doc().dimensions();
                if let Some(space)=&mut self.creative.space&&let Err(error)=space.camera(cam,dimensions){self.message=error;}
            }
        }
        self.context.request_repaint();
    }
    pub(super) fn creative_catalog(&mut self,ui:&mut Ui,r:Rect){
        let rect=Rect::from_min_max(r.min+vec2(5.,49.),r.max-vec2(5.,10.));
        let height=(rect.height()/6.).clamp(87.,107.);
        let mut list=bar::sub(ui,rect,"creative-rows");
        list.set_clip_rect(list.clip_rect().intersect(rect));
        list.spacing_mut().item_spacing=Vec2::ZERO;
        let mut pick=None;
        egui::ScrollArea::vertical().id_salt("creative-list").auto_shrink([false,false])
            .show(&mut list,|u|{
                for (i,(title,items)) in MENU.iter().enumerate(){
                    let (row,_)=u.allocate_exact_size(vec2(u.available_width(),height),Sense::hover());
                    if !u.is_rect_visible(row){continue}
                    let id=u.id().with(("row",i));
                    let p=u.painter_at(row);
                    p.hline((row.min.x+12.)..=(row.max.x-12.),row.top(),Stroke::new(1.,C::from_white_alpha(22)));
                    p.text(row.min+vec2(15.,14.),Align2::LEFT_CENTER,*title,FontId::proportional(13.5),SUB);
                    let arrow=26.;
                    let band=Rect::from_min_max(row.min+vec2(arrow,24.),row.max-vec2(arrow,5.));
                    let stride=band.width()/4.;
                    let count=items.len();
                    let max=count.saturating_sub(4)as f32;
                    let stored=&mut self.shell.options.creative_rows[i];
                    Row::shift(stored,0,count);
                    for dir in [-1,1]{
                        let left=dir<0;
                        let c=pos2(if left{row.left()+13.}else{row.right()-13.},band.center().y);
                        let enabled=if left{*stored>0}else{f32::from(*stored)<max};
                        let hit=Rect::from_center_size(c,vec2(arrow,band.height()));
                        if enabled&&u.interact(hit,id.with(dir),Sense::click()).clicked(){Row::shift(stored,dir,count)}
                        let offset=4.5*dir as f32;
                        let a=c-vec2(offset*0.5,6.);
                        let b=c+vec2(offset*0.5,0.);
                        p.add(egui::Shape::line(vec![a,b,a+vec2(0.,12.)],Stroke::new(1.8,if enabled{SUB}else{C::from_white_alpha(38)})));
                    }
                    let hit=u.interact(band,id,Sense::click_and_drag());
                    let state=&mut self.creative.rows[i];
                    let dt=u.input(|v|v.stable_dt);
                    if hit.drag_started(){state.drag=Some(state.shown.unwrap_or(*stored as f32));}
                    if hit.dragged()&&let Some(offset)=&mut state.drag{
                        *offset=(*offset-hit.drag_delta().x/stride).clamp(0.,max);
                        *stored=offset.round()as u8;
                    }
                    if hit.drag_stopped()&&let Some(offset)=state.drag.take(){
                        let speed=u.input(|input|input.pointer.velocity().x);
                        *stored=(offset-(speed*0.075/stride).clamp(-2.,2.)).round().clamp(0.,max)as u8;
                    }
                    if !hit.dragged()&&!hit.is_pointer_button_down_on(){state.drag=None;}
                    let offset=state.place(*stored as f32,dt);
                    if state.drag.is_none()&&offset!=*stored as f32{u.ctx().request_repaint();}
                    let painter=p.with_clip_rect(band);
                    for (index,&(title,item)) in items.iter().enumerate(){
                        let left=band.left()+(index as f32-offset)*stride;
                        let cell=Rect::from_min_size(pos2(left,band.min.y),vec2(stride,band.height()));
                        if !cell.intersects(band){continue}
                        let active=selected(self,item);
                        let color=if active{FOCUS}else{TEXT};
                        let c=cell.center();
                        if active{painter.rect_filled(cell.shrink2(vec2(3.,2.)),12.,C::from_rgb(54,76,96));}
                        stencil(&painter,c-vec2(0.,11.),item,color);
                        let font=(stride*0.92/title.chars().count()as f32).clamp(10.5,13.);
                        painter.text(c+vec2(0.,18.),Align2::CENTER_CENTER,title,FontId::proportional(font),color);
                        if hit.clicked()&&hit.interact_pointer_pos().is_some_and(|pos|cell.contains(pos)){
                            pick=Some(item);
                        }
                    }
                }
            });
        if let Some(item)=pick{self.creative_choose(item);}
    }
}
