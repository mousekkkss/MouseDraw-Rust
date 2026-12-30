use super::*;
use crate::drafting::Shape as Draft;
use egui::Painter;

#[derive(Default)]
pub(super) struct Row{
    drag:Option<f32>,
    shown:Option<f32>,
    vertical:bool,
}
#[derive(Default)]
pub(super) struct Scroll{
    at:f32,
    speed:f32,
}
impl Scroll{
    fn advance(&mut self,dt:f32,limit:f32,wheel:f32,pressed:bool){
        if pressed||wheel!=0.{self.speed=0.;}
        let before=self.at;
        self.at=(self.at-self.speed*dt-wheel).clamp(0.,limit);
        self.speed*=(-dt*13.).exp();
        if self.speed.abs()<8.||before==self.at{self.speed=0.;}
    }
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
    Command(u16),Aid(Aux),Shape(Draft),Mirror(u8),Space(Kind),Lock,Navigator,Reference,
    Select(u8),Transform(u8),Edit(u8),Repeat(u8),
}
use Item::{Aid,Command,Lock,Mirror,Navigator,Reference,Shape,Space,Select,Transform,Edit,Repeat};

type Category=(&'static str,&'static [(&'static str,Item)]);
const EDIT:[Category;6]=[
    ("选择",&[("套索",Select(0)),("矩形",Select(1)),("魔棒",Select(2)),("笔刷",Select(3))]),
    ("",&[("多边形",Select(4)),("路径",Select(5)),("圆形",Select(6)),("颜色",Select(7))]),
    ("变形",&[("基本",Transform(0)),("锚",Transform(1)),("扭曲",Transform(2)),("变形",Transform(3))]),
    ("编辑",&[("填色",Edit(0)),("滤镜",Edit(1)),("曲线",Edit(2)),("液化",Edit(3)),("调色",Edit(4))]),
    ("图案",&[("对称",Repeat(0)),("路径",Repeat(1)),("缝制",Repeat(2)),("拼贴",Repeat(3))]),
    ("画布",&[("裁切",Command(268)),("调整尺寸",Command(60)),("拉直",Command(64)),("翻转",Command(213)),("适配",Command(209))]),
];

const MENU:[Category;6]=[
    ("工具",&[
        ("填充",Command(269)),("渐层",Command(270)),("图案",Command(101)),("文字",Command(267)),
        ("克隆",Aid(Aux::Clone)),("吸管",Command(261)),("裁剪",Command(268)),
        ("标尺测量",Command(244)),("套索",Command(272)),("魔棒",Command(273)),("移动",Command(264))
    ]),
    ("参考线",&[
        ("直线",Aid(Aux::Line)),("椭圆",Aid(Aux::Ellipse)),("单向排线",Aid(Aux::Hatch)),("Lazy橡筋",Aid(Aux::Lazy)),
        ("钢笔",Shape(Draft::Pen)),("弧形",Shape(Draft::Arc)),("参考线",Command(225)),("参考图",Reference),
        ("网格",Command(215)),("尺规",Command(230)),("智能参考线",Command(221)),("吸附设置",Command(229))
    ]),
    ("形状",&[
        ("线段",Shape(Draft::Line)),("矩形",Shape(Draft::Rectangle)),("圆形",Shape(Draft::Circle)),("路径",Shape(Draft::Path)),
        ("椭圆",Command(340)),("直线",Command(339)),
        ("多边形",Command(341)),("箭头",Command(342)),("自定形状",Command(343)),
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
        ("适应屏幕",Command(209)),("翻转",Command(213)),("锁定",Lock),("导航器",Navigator),
        ("放大",Command(211)),("缩小",Command(212)),("实际像素",Command(210)),("还原角度",Command(214))
    ]),
];

pub(super) fn symbol(a:Aux)->Icon{
    match a{
        Aux::Line=>Icon::Ruler,Aux::Ellipse=>Icon::Circle,Aux::Hatch=>Icon::AlignJustify,
        Aux::Lazy=>Icon::Spline,Aux::Symmetry=>Icon::FlipHorizontal2,Aux::Space=>Icon::Box,
        Aux::Clone=>Icon::Stamp,
    }
}
fn icon_for(item:Item)->Icon{
    match item{
        Command(code)=>match code{
            261=>Icon::Pipette,269=>Icon::PaintBucket,270=>Icon::Blend,267=>Icon::Type,268=>Icon::Crop,101=>Icon::Grid2X2,
            209=>Icon::Maximize,213=>Icon::FlipHorizontal2,211=>Icon::ZoomIn,212=>Icon::ZoomOut,
            210=>Icon::Square,214=>Icon::RotateCcw,60=>Icon::Maximize2,64=>Icon::Ruler,
            244=>Icon::Ruler,272=>Icon::Lasso,273=>Icon::Wand,264=>Icon::Move,
            225=>Icon::Plus,215=>Icon::Grid2X2,230=>Icon::DraftingCompass,221=>Icon::Magnet,229=>Icon::Settings2,
            340=>Icon::Circle,339=>Icon::Minus,341=>Icon::Hexagon,342=>Icon::ArrowUpRight,343=>Icon::Star,
            274=>Icon::Square,285=>Icon::PenTool,289=>Icon::MousePointer2,_=>Icon::SlidersHorizontal,
        }
        Shape(Draft::Pen)=>Icon::PenTool,Shape(Draft::Rectangle)=>Icon::Square,Shape(Draft::Arc)=>Icon::Spline,
        Shape(Draft::Line)=>Icon::Minus,Shape(Draft::Circle)=>Icon::Circle,Shape(Draft::Path)=>Icon::PenTool,
        Aid(a)=>symbol(a),Navigator=>Icon::Map,Reference=>Icon::Image,Mirror(_)=>Icon::FlipHorizontal2,
        Space(_)=>Icon::Box,Lock=>Icon::Lock,
        Select(n)=>match n{
            0=>Icon::Lasso,1=>Icon::Square,2=>Icon::Wand,3=>Icon::Brush,
            4=>Icon::Hexagon,5=>Icon::PenTool,6=>Icon::Circle,_=>Icon::Palette,
        },
        Transform(n)=>match n{0=>Icon::Maximize,1=>Icon::Move,2=>Icon::Spline,_=>Icon::Grid2X2},
        Edit(n)=>match n{0=>Icon::PaintBucket,1=>Icon::SlidersHorizontal,2=>Icon::Spline,4=>Icon::Palette,_=>Icon::Blend},
        Repeat(n)=>match n{0=>Icon::FlipHorizontal2,1=>Icon::Spline,2=>Icon::AlignJustify,_=>Icon::Grid2X2},
    }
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
        Lock=>d.creative_camera_locked(),
        Select(_)|Transform(_)|Edit(_)|Repeat(_)=>false,
        Command(213)=>d.view.mirror,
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
        Select(1|4|6)=>{
            let n=match item{Select(1)=>4,Select(4)=>6,_=>36};
            let side=if n==4{15.}else{12.};
            let initial=if n==4{PI*0.25}else{0.};
            let vertex=|i|center+Vec2::angled(initial+TAU*i as f32/n as f32)*side;
            for j in 0..n{
                let a=vertex(j);
                let b=vertex(j+1);
                let divisions=if n==4{4}else if n==6{3}else{1};
                if n==36&&j%2==1{continue}
                for i in 0..divisions{
                    let start=i as f32/divisions as f32;
                    let end=(i as f32+0.57)/divisions as f32;
                    p.line_segment([a.lerp(b,start),a.lerp(b,end)],stroke);
                }
            }
        }
        Select(7)=>{
            for (i,tint) in [C::from_rgb(240,130,141),C::from_rgb(130,218,157),C::from_rgb(120,169,238)].into_iter().enumerate(){
                let at=center+Vec2::angled(TAU*i as f32/3.-FRAC_PI_2)*7.;
                p.circle(at,6.,tint,Stroke::new(1.,color));
            }
        }
        Transform(n)=>{
            let knots=match n{
                1=>[(-10.,-8.),(10.,-8.),(10.,8.),(-10.,8.)],
                2=>[(-12.,-8.),(12.,-12.),(6.,5.),(-9.,11.)],
                _=>[(-10.,-10.),(10.,-10.),(10.,10.),(-10.,10.)],
            }.map(|(x,y)|center+vec2(x,y));
            p.add(egui::Shape::closed_line(knots.to_vec(),stroke));
            for v in knots{
                let pin=Rect::from_center_size(v,Vec2::splat(4.2));
                p.rect(pin,1.,BASE,Stroke::new(1.2,color),StrokeKind::Middle);
            }
            if n==1{
                p.circle_stroke(center,3.5,stroke);
                mark(-6.,0.,6.,0.);mark(0.,-6.,0.,6.);
            }else if n==3{
                for sign in [-1.,1.]{
                    let path=(0..=14).map(|i|{
                        let t=i as f32/14.;
                        center+vec2(20.*t-10.,(2.+(t*PI).sin()*3.)*sign)
                    }).collect();
                    p.add(egui::Shape::line(path,Stroke::new(1.1,color)));
                }
                mark(-4.,-10.,-4.,10.);mark(4.,-10.,4.,10.);
            }
        }
        Edit(2)=>{
            mark(-11.,-12.,-11.,11.);mark(-11.,11.,12.,11.);
            let path=(0..=22).map(|i|{
                let t=i as f32/22.;
                center+vec2(t*20.-9.,7.5-18.*t*t*(3.-2.*t))
            }).collect();
            p.add(egui::Shape::line(path,stroke));
            p.circle_filled(center+vec2(1.,-1.5),2.5,color);
        }
        Edit(3)=>{
            let spiral=(0..=60).map(|n|{
                let t=n as f32/60.;
                center+Vec2::angled(t*TAU*1.85)*(t*12.+1.)
            }).collect();
            p.add(egui::Shape::line(spiral,stroke));
        }
        Repeat(n)=>{
            if n==0{
                for i in 0..6{
                    let a=TAU*i as f32/6.;
                    let mut path=Vec::new();
                    for k in 0..16{
                        let t=TAU*k as f32/16.;
                        path.push(center+Vec2::angled(a)*(7.+5.*t.cos())+Vec2::angled(a+FRAC_PI_2)*(2.5*t.sin()));
                    }
                    p.add(egui::Shape::closed_line(path,Stroke::new(1.15,color)));
                }
            }else if n==1{
                for i in -3..=3{
                    let x=i as f32*4.;
                    p.circle_filled(center+vec2(x,(x/5.).sin()*7.),1.9,color);
                }
            }else{
                for i in -1..=1{
                    for j in -1..=1{
                        let c=center+vec2(i as f32*8.,j as f32*8.);
                        if n==2{
                            p.line_segment([c-vec2(2.,2.),c+vec2(2.,2.)],stroke);
                            p.line_segment([c-vec2(2.,-2.),c+vec2(2.,-2.)],stroke);
                        }else{
                            let cell=Rect::from_center_size(c,Vec2::splat(5.7));
                            p.rect_stroke(cell,1.,Stroke::new(1.3,color),StrokeKind::Inside);
                        }
                    }
                }
            }
        }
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
        if !matches!(item,Select(_)|Command(209..=214)|Lock|Navigator)
            &&self.creative_selecting()&&!self.creative_selection_close(true){return}
        if self.creative_filling()&&!self.creative_fill_close(false){return}
        match item{
            Select(n)=>{
                self.creative_abort_drag();
                if self.drafting.shape().is_some(){self.drafting_select(None);}
                self.dismiss_space();
                self.tracing.select(Axis::Off);
                self.creative_selection_tool(n);
            }
            Transform(n)=>{self.run_command([45,50,48,49][n as usize]);}
            Edit(n)=>{self.run_command([42,319,79,284,84][n as usize]);}
            Repeat(n)=>self.repeat_command(n),
            Aid(kind)=>self.creative_select(kind),
            Command(code @ (269|270|101))=>{
                if self.drafting.shape().is_some(){self.drafting_select(None);}
                self.creative_fill_open(code);
            }
            Command(code)=>{self.run_command(code);}
            Reference=>self.reference_from_file(),
            Navigator=>{
                if self.creative.navigator.open{self.creative.navigator.close();}
                else{self.creative.navigator.open=true;}
            }
            Shape(mode)=>{
                self.creative_abort_drag();
                self.dismiss_space();
                self.tracing.select(Axis::Off);
                self.drafting_select((self.drafting.shape()!=Some(mode)).then_some(mode));
            }
            Mirror(n)=>self.choose_symmetry(mirror(n)),
            Space(k)=>self.choose_space(k),
            Lock=>self.set_camera_lock(!self.creative_camera_locked()),
        }
        self.context.request_repaint();
    }
    pub(super) fn creative_catalog(&mut self,ui:&mut Ui,r:Rect,editing:bool){
        let cats=if editing{&EDIT}else{&MENU};
        let rect=Rect::from_min_max(r.min+vec2(5.,49.),r.max-vec2(5.,10.));
        let height=((rect.height()+if editing{18.}else{0.})/6.).clamp(85.,111.);
        let mut list=bar::sub(ui,rect,if editing{"edit-rows"}else{"creative-rows"});
        list.set_clip_rect(list.clip_rect().intersect(rect));
        let u=&mut list;
        let mut pick=None;
        let limit=(height*6.-rect.height()-if editing{18.}else{0.}).max(0.);
        let (pressed,wheel,dt)=u.input(|v|{
            let wheel=if v.pointer.hover_pos().is_some_and(|q|rect.contains(q)){v.smooth_scroll_delta.y}else{0.};
            (v.pointer.any_down(),wheel,v.stable_dt.clamp(0.001,0.05))
        });
        let scroll_id=usize::from(editing);
        let scroll=&mut self.creative.scroll[scroll_id];
        scroll.advance(dt,limit,wheel,pressed);
        if scroll.speed!=0.{u.ctx().request_repaint();}
        let mut y=rect.top()-scroll.at;
        for (i,(title,items)) in cats.iter().enumerate(){
            let header=if title.is_empty(){5.}else{24.};
            let row=Rect::from_min_size(pos2(rect.left(),y),vec2(rect.width(),if title.is_empty(){height-18.}else{height}));
            y+=row.height();
            let id=u.id().with(("row",i));
            let p=u.painter_at(row.intersect(rect));
            if !title.is_empty(){
                p.hline((row.min.x+12.)..=(row.max.x-12.),row.top(),Stroke::new(1.,C::from_white_alpha(22)));
                p.text(row.min+vec2(15.,14.),Align2::LEFT_CENTER,*title,FontId::proportional(13.5),SUB);
            }
            let count=items.len();
            let arrow=if count>4{27.}else{13.};
            let band=Rect::from_min_max(row.min+vec2(arrow,header),row.max-vec2(arrow,5.));
            let stride=(band.width()/4.).max(1.);
            let max=count.saturating_sub(4)as f32;
            let stored=if editing{&mut self.creative.edit_offsets[i]}else{&mut self.shell.options.creative_rows[i]};
            Row::shift(stored,0,count);
            if count>4{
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
            }
            // Keep the original row's drag ID alive even when its vertical
            // travel puts it outside the clip. Never turn a swipe into a tap.
            let grab=Rect::from_min_max(pos2(band.left(),row.top()),pos2(band.right(),row.bottom()));
            let hit=u.interact(grab,id,Sense::click_and_drag());
            let state=if editing{&mut self.creative.edit_rows[i]}else{&mut self.creative.rows[i]};
            if hit.drag_started(){
                let delta=u.input(|v|v.pointer.interact_pos().zip(v.pointer.press_origin())
                    .map_or(Vec2::ZERO,|(to,from)|to-from));
                state.vertical=limit>0.&&(count<=4||delta.y.abs()>delta.x.abs());
                state.drag=(!state.vertical).then_some(state.shown.unwrap_or(*stored as f32));
            }
            if hit.dragged(){
                let delta=hit.drag_delta();
                if state.vertical{
                    let scroll=&mut self.creative.scroll[scroll_id];
                    scroll.at=(scroll.at-delta.y).clamp(0.,limit);
                    u.ctx().request_repaint();
                }else if let Some(offset)=&mut state.drag{
                    *offset=(*offset-delta.x/stride).clamp(0.,max);
                    *stored=offset.round()as u8;
                }
            }
            if hit.drag_stopped(){
                let speed=u.input(|input|input.pointer.velocity());
                if state.vertical{
                    self.creative.scroll[scroll_id].speed=speed.y.clamp(-2600.,2600.);
                    u.ctx().request_repaint();
                }else if let Some(offset)=state.drag.take(){
                    *stored=(offset-(speed.x*0.075/stride).clamp(-2.,2.)).round().clamp(0.,max)as u8;
                }
            }
            if !hit.dragged()&&!hit.is_pointer_button_down_on(){state.drag=None;state.vertical=false;}
            let offset=state.place(*stored as f32,dt);
            if state.drag.is_none()&&offset!=*stored as f32{u.ctx().request_repaint();}
            if !rect.intersects(band){continue}
            let painter=p.with_clip_rect(band.intersect(rect));
            for (index,&(title,item)) in items.iter().enumerate(){
                let left=band.left()+(index as f32-offset)*stride;
                let cell=Rect::from_min_size(pos2(left,band.min.y),vec2(stride,band.height()));
                if !cell.intersects(band){continue}
                let active=selected(self,item);
                let locked=self.creative_camera_locked()&&matches!(item,Command(209..=214));
                let color=if locked{C::from_gray(134)}else if active{FOCUS}else{TEXT};
                let c=cell.center();
                if active{painter.rect_filled(cell.shrink2(vec2(3.,2.)),12.,C::from_rgb(54,76,96));}
                stencil(&painter,c-vec2(0.,11.),item,color);
                let font=(stride*0.92/title.chars().count()as f32).clamp(10.5,13.);
                painter.text(c+vec2(0.,18.),Align2::CENTER_CENTER,title,FontId::proportional(font),color);
                if !locked&&hit.clicked()&&hit.interact_pointer_pos().is_some_and(|pos|cell.contains(pos)&&band.contains(pos)&&rect.contains(pos)){
                    pick=Some(item);
                }
            }
        }
        if let Some(item)=pick{self.creative_choose(item);}
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn first_page_uses_four_columns_and_keeps_projection_and_camera_separate(){
        let first=|n:usize|[0,1,2,3].map(|i|MENU[n].1[i].0);
        assert_eq!(first(0),["填充","渐层","图案","文字"]);
        assert_eq!(first(1),["直线","椭圆","单向排线","Lazy橡筋"]);
        assert_eq!(first(2),["线段","矩形","圆形","路径"]);
        assert_eq!(first(3),["垂直","水平","径向","万花筒"]);
        assert_eq!(first(4),["一点","两点","三点","曲线"]);
        assert_eq!(first(5),["适应屏幕","翻转","锁定","导航器"]);
        assert!(MENU[5].1.iter().all(|&(_,item)|matches!(item,Command(209..=214)|Lock|Navigator)));
        assert!(EDIT.iter().all(|(_,items)|items.len()>=4));
        assert!(EDIT[0].1.iter().chain(EDIT[1].1).enumerate()
            .all(|(index,&(_,value))|matches!(value,Select(i)if i as usize==index)));
    }
    #[test]
    fn kinetic_motion_stops_on_touch_cancel_and_visible_boundary(){
        let mut s=Scroll{at:30.,speed:-2200.};
        s.advance(0.04,65.,0.,false);
        assert_eq!(s.at,65.);
        s.advance(0.04,65.,0.,false);
        assert_eq!(s.speed,0.);
        s.speed=1200.;
        s.advance(0.016,65.,0.,true);
        assert_eq!(s.at,65.);
        assert_eq!(s.speed,0.);
        s.advance(0.016,0.,0.,false);
        assert_eq!(s.at,0.);
    }
}
