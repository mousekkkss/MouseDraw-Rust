use super::*;
use crate::gesture::Barrel;

pub(super) struct Path{
    pub points:Vec<Point>,pub mode:Mode,code:u16,when:u64,
}
pub(super) struct Drag{
    moving:Option<egui::Rect>,
    pub first:Pointer,pub origin:Pos2,pub fixed:usize,pub code:u16,pub mode:Mode,
    pub points:Vec<InkPoint>,pub center:bool,pub square:bool,pub paint:Option<paint::Recording>,
}
fn position(p:&InkPoint)->Point{[p.x,p.y]}
fn delta(a:Point,b:Point)->f32{(a[0]-b[0]).hypot(a[1]-b[1])}
pub(super) fn operation(default:Mode,code:u16,selection:bool,shift:bool,alt:bool)->Mode{
    if code==336{return Mode::Subtract;}
    if !selection{return Mode::Replace;}
    match (shift,alt){
        (true,true)=>Mode::Intersect,(true,false)=>Mode::Add,(false,true)=>Mode::Subtract,
        _ if matches!(code,333|335)&&default==Mode::Replace=>Mode::Add,
        _=>default,
    }
}
impl Drag{
    pub fn start(&self)->Point{position(&self.points[0])}
    pub fn end(&self)->Point{position(self.points.last().unwrap())}
    pub fn bounds(&self,[w,h]:[u32;2])->[Point;2]{
        let [mut a,mut b]=self.start();
        let [mut x,mut y]=self.end();
        if self.square{
            let side=(x-a).abs().max((y-b).abs());
            x=a+side*(x-a).signum(); y=b+side*(y-b).signum();
        }
        if self.center{a=2.*a-x;b=2.*b-y;}
        match self.code{
            329=>[[0.,y.floor()],[w as f32,y.floor()+1.]],
            330=>[[x.floor(),0.],[x.floor()+1.,h as f32]],
            _=>[[a.min(x).floor(),b.min(y).floor()],[a.max(x).ceil(),b.max(y).ceil()]]
        }
    }
}
fn coords(p:Point)->Pos2{pos2(p[0],p[1])}
fn snap_axis(a:Point,b:Point)->Point{
    let angle=((b[1]-a[1]).atan2(b[0]-a[0])/std::f32::consts::FRAC_PI_4).round()*std::f32::consts::FRAC_PI_4;
    let distance=delta(a,b);[a[0]+angle.cos()*distance,a[1]+angle.sin()*distance]
}

impl Desk{
    pub fn selection_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.selections.creative.as_ref().is_some_and(|s|s.captured()){
            return self.creative_contour_pointer(p,pos);
        }
        if let Some(drag)=self.selections.drag.as_ref(){
            let first=drag.first;
            let start=drag.origin;
            if (first.source,first.id)!=(p.source,p.id){
                if first.source==Device::Finger && p.phase==Phase::Down{
                    self.selection_interrupt();
                    if p.source==Device::Finger{self.gesture(first,start);self.gesture(p,pos);return true;}
                    return false;
                }
                return true;
            }
            if p.phase==Phase::Cancel{self.selection_interrupt();return true;}
            if !matches!(p.phase,Phase::Move|Phase::Up){return true;}
            let mut point=self.point(p,pos);
            let xy=pos2(point.x,point.y);
            let start=coords(drag.start());
            let next=if let Some(bounds)=drag.moving{
                let delta=xy-start;
                if delta.length()*self.view.zoom>=2.{xy+self.snap_bounds(bounds.translate(delta),true)}else{xy}
            }else if matches!(drag.code,271|328..=331|334){
                let origin=if drag.code==331{self.selections.path.as_ref().and_then(|p|p.points.last()).copied().map(coords)}else{None};
                self.snap_layout(xy,origin)
            }else{xy};
            point.x=next.x;point.y=next.y;
            self.input.last=Some(point);self.input.hover=Some(pos);
            let drag=self.selections.drag.as_mut().unwrap();
            let prev=drag.points.last().unwrap();
            let gap=delta(position(prev),position(&point));
            if matches!(drag.code,271|328..=331|334|338){
                if drag.points.len()>1{drag.points.pop();}
                drag.points.push(point);
            }else if p.phase==Phase::Up||!matches!(drag.code,272|332|337)||gap*self.view.zoom>=0.4{
                if drag.points.len()>=262144{
                    self.selection_interrupt();
                    self.message="选区手势过长，未修改原内容".into();return true;
                }
                drag.points.push(point);
            }
            if p.phase==Phase::Up{
                let drag=self.selections.drag.take().unwrap();
                self.input.last=None;
                self.submit_drag(drag,p.time_us);
            }
            return true;
        }
        if self.selections.tool.is_none()&&!self.selections.painting()&&!self.selections.busy(){return false;}
        if p.phase!=Phase::Down || !self.in_canvas(pos) || !self.input.ink_tool() || self.input.space ||
            p.buttons&4!=0 || self.input.contact.is_some() {return false;}
        if p.source==Device::Mouse&&p.buttons&2!=0{
            if self.creative_drawing(){self.close_creative_path();return true;}
            if self.selections.path.is_some(){self.close_selection_path();return true;}
            return false;
        }
        let side=p.source==Device::Pen&&p.buttons&2!=0;
        if side&&self.controls.barrel==Barrel::Pick{return false;}
        if self.selections.painting()&&self.raw.modifiers.alt{return false;}
        if self.creative_selecting()&&(self.cancel_creative_popup()||self.creative_contour_pointer(p,pos)){return true;}
        if !self.view.hit(pos)&&self.selections.path.is_none(){return false;}
        if self.selections.tool.is_none()&&!self.selections.painting(){
            self.message="正在处理选区…".into();return true;
        }
        if self.paint.busy(){self.finish_ink();}
        let mut pt=self.point(p,pos);
        let mut code=self.selections.tool.unwrap_or(0);
        let m=self.raw.modifiers;
        let sel=self.current_mask();
        let eraser=p.source==Device::Eraser||p.buttons&8!=0||side&&self.controls.barrel==Barrel::Erase;
        if eraser&&matches!(code,335|336){code=336;}
        // A later gesture can arrive while its predecessor is still a job.
        // Keep the explicit tablet operation until that predecessor resolves.
        let mode=if self.creative_selecting(){
            if code==336{Mode::Subtract}else{match (m.shift,m.alt){
                (true,true)=>Mode::Intersect,(true,false)=>Mode::Add,(false,true)=>Mode::Subtract,
                _=>self.selections.options.mode,
            }}
        }else{operation(self.selections.options.mode,code,sel.is_some(),m.shift,m.alt)};
        if self.creative_selecting()&&sel.is_none()&&!self.selections.busy()&&matches!(mode,Mode::Subtract|Mode::Intersect){
            self.message="请先建立选区".into();return true;
        }
        if !self.creative_selecting()&&mode==Mode::Replace&&matches!(code,271|272|328)&&!m.shift&&!m.alt
            && sel.is_some_and(|s|s.value(pt.x as u32,pt.y as u32)>=32768){
            code=338;
        }
        if code==338&&sel.is_none(){self.message="请先建立选区".into();return true;}
        if code==336&&sel.is_none()&&!self.selections.busy(){self.message="没有可擦除的选区".into();return true;}
        let center=sel.is_none()&&m.alt;
        let square=sel.is_none()&&m.shift;
        let moving=if code==338{
            sel.and_then(|s|s.bounds()).map(|[a,b,c,d]|egui::Rect::from_min_max(pos2(a as f32,b as f32),pos2(c as f32,d as f32)))
        }else{None};
        if matches!(code,271|328..=331|334){
            let q=self.snap_layout(pos2(pt.x,pt.y),None);
            pt.x=q.x;pt.y=q.y;
        }
        let paint=if code==0{
            match self.record_channel_paint(eraser){
                Ok(r)=>Some(r),Err(e)=>{self.message=e;return true;}
            }
        }else{None};
        self.input.last=Some(pt);self.input.hover=Some(pos);
        self.message.clear();
        self.selections.drag=Some(Drag{first:p,origin:pos,fixed:self.selections.path.as_ref().map_or(0,|p|p.points.len()),
            code,mode,points:vec![pt],center,square,paint,moving});
        true
    }
    fn submit_drag(&mut self,drag:Drag,time:u64){
        let options=self.selections.options.clone();
        let code=drag.code;
        let mode=drag.mode;
        let start=drag.start();
        let end=drag.end();
        match code{
            0=>if let Some(record)=drag.paint{self.submit_channel_paint(record,drag.points);},
            331|332=>{
                let near=8./self.view.zoom;
                let path=self.selections.path.get_or_insert_with(||Path{code,mode,points:Vec::new(),when:0});
                let previous=path.points.last().copied();
                let close=path.points.len()>=3&&(delta(path.points[0],end)<=near
                    ||time.saturating_sub(path.when)<=390000&&previous.is_some_and(|p|delta(p,end)<=near));
                if close{self.close_selection_path();return;}
                let snapped=if drag.square&&previous.is_some(){snap_axis(previous.unwrap(),end)}else{end};
                if code==332{
                    let min=(29.-options.frequency*0.265).max(2.);
                    for p in &drag.points{
                        if path.points.last().is_none_or(|a|delta(*a,position(p))>=min){path.points.push(position(p));}
                    }
                }
                if path.points.last().is_none_or(|a|delta(*a,snapped)>0.25){path.points.push(snapped);}
                if path.points.len()>262144{self.selections.path=None;self.message="套索节点过多".into();return;}
                path.when=time;
                self.message="单击添加节点，靠近起点或双击闭合，Enter 确认，Esc 取消".into();
            }
            338=>{
                let offset=[(end[0]-start[0]).round(),(end[1]-start[1]).round()];
                if offset!=[0.;2]{self.transform_selection(Transform{offset,..Default::default()});}
            }
            273|333=>{
                let points:Vec<_>=drag.points.iter().map(position).collect();
                self.select_job(if code==273{"魔棒"}else{"快速选择"},move|d,_,w|{
                    let mut opt=options.matching(d);
                    let mut seeds=Vec::with_capacity(points.len());
                    for p in points{
                        if p[0]>=0.&&p[1]>=0.&&p[0]<d.width as f32&&p[1]<d.height as f32{
                            seeds.push(p.map(|x|x as u32));
                            if code==273{break;}
                        }
                    }
                    if code==333{opt.contiguous=true;opt.sample_radius=0;}
                    let mut matched=mask::wand(d,&seeds,opt,w)?;
                    if code==333{
                        let pen=paint::selection_ink(d,&options,&drag.points,w.reserve(matched.bytes())?)?;
                        matched=mask::combine(Some(&matched),&pen,Mode::Add,w.reserve(matched.bytes()+pen.bytes())?)?;
                    }
                    area_result(d,matched,&options,mode,w)
                });
            }
            335|336=>{
                self.select_job(if code==335{"选择笔"}else{"擦除选区"},move|d,_,w|{
                    let drawn=paint::selection_ink(d,&options,&drag.points,w)?;
                    area_result(d,drawn,&options,mode,w)
                });
            }
            334|337=>{
                let simple=code==334;
                let [a,b]=drag.bounds(self.editor.doc().dimensions());
                let tap=simple&&delta(start,end)*self.view.zoom<=3.;
                let path=if simple{mask::Shape::rect(a,b)}else{mask::Shape::Polygon(drag.points.iter().map(position).collect())};
                self.select_job(super::ui::tool_name(code),move|d,_,w|{
                    let opt=options.matching(d);
                    let found=if tap{
                        mask::lab::pick_object(d,start.map(|v|v as u32),opt,w)?
                    }else{
                        let area=mask::rasterize(d.dimensions(),&path,options.aa,w)?;
                        let region=mask::lab::enclosed(d,opt.source,Some(&area),opt.tolerance,false,w.reserve(area.bytes())?)?;
                        if simple{
                            mask::objects(&region,1,1,opt.diagonal,true,w.reserve(area.bytes()+region.bytes())?)?
                                .pop().ok_or("框内未找到对象")?.mask
                        }else{region}
                    };
                    if found.bounds().is_none(){return Err("没有找到对象，请调整参照或容差".into());}
                    area_result(d,found,&options,mode,w)
                });
            }
            _=>{
                let [a,b]=drag.bounds(self.editor.doc().dimensions());
                let valid=matches!(code,329|330)||delta(start,end)*self.view.zoom>=0.5||
                    drag.points.len()>2;
                if !valid{
                    if mode==Mode::Replace{self.select_job("取消选择",|_,_,_|Ok(Answer::Selection(None)));}
                    return;
                }
                let shape=match code{
                    272=>mask::Shape::Polygon(drag.points.iter().map(position).collect()),
                    328=>mask::Shape::Ellipse{a,b},
                    _=>mask::Shape::Rect{a,b,radius:if code==271{options.radius}else{0.}},
                };
                self.select_shape(shape,mode,code);
            }
        }
    }
    pub(super) fn close_selection_path(&mut self){
        let Some(path)=self.selections.path.take()else{return;};
        if path.points.len()<3{
            self.message="套索至少需要三个节点".into();
            self.selections.path=Some(path);return;
        }
        self.select_shape(mask::Shape::Polygon(path.points),path.mode,path.code);
    }
    fn select_shape(&mut self,mut shape:mask::Shape,mode:Mode,code:u16){
        let opts=self.selections.options.clone();
        let title=super::ui::tool_name(code);
        let action=if code==332{None}else{self.action_region(title,&shape,mode,opts.aa,opts.feather)};
        self.select_recorded(title,action,move|d,_,w|{
            if code==332&&let mask::Shape::Polygon(points)=&mut shape{
                magnet(d,points,&opts,w)?;
            }
            let drawn=mask::rasterize(d.dimensions(),&shape,opts.aa,w)?;
            area_result(d,drawn,&opts,mode,w)
        });
    }
    pub(super) fn transform_selection(&mut self,t:Transform){
        let action=self.action_move_selection(t,false);
        self.select_recorded("变换选区",action,move|d,_,w|{
            let data=d.selection.as_ref().ok_or("请先建立选区")?;
            Ok(Answer::Selection(Some(mask::transform(data,t,w)?)))
        });
    }
}

pub(super) fn area_result(d:&Document,mut drawn:Selection,opts:&Options,mode:Mode,w:Work<'_>)->Result<Answer,String>{
    if opts.feather>0.{
        drawn=mask::modify(&drawn,Modify::Feather,opts.feather,false,Corner::Sharp,w.reserve(drawn.bytes())?)?;
    }
    let result=mask::combine(d.selection.as_ref(),&drawn,mode,w.reserve(drawn.bytes())?)?;
    if result.bounds().is_none()&&mode==Mode::Replace{return Ok(Answer::Selection(None));}
    Ok(Answer::Selection(Some(result)))
}

fn magnet(doc:&Document,points:&mut Vec<Point>,o:&Options,w:Work<'_>)->Result<(),String>{
    use std::collections::BTreeMap;
    let reader=mask::Reader::new(doc,o.source(doc))?;
    let mut cache=BTreeMap::new();
    let mut output=Vec::new();
    let pages=(w.budget/(2*tiles::BYTES)).clamp(1,12);
    let w=w.reserve(pages*tiles::BYTES)?;
    let max_points=(w.budget/std::mem::size_of::<Point>()).min(262144);
    let rad=o.magnet.clamp(1.,256.);
    // Keep work between cancellation checks bounded even with a very
    // wide search radius. Do not skip individual candidate pixels.
    let batch=(8192/(2*rad as usize+1)).min(64);
    let step=(29.-o.frequency*0.265).max(2.);
    for i in 0..points.len(){
        let a=coords(points[i]);
        let b=coords(points[(i+1)%points.len()]);
        let count=((b-a).length()/step).ceil().max(1.) as usize;
        for j in 0..count{
            if output.len()>=max_points{return Err("磁性套索节点过多".into());}
            if output.len()==output.capacity(){
                output.try_reserve_exact((max_points-output.len()).min(4096))
                    .map_err(|_|"磁性套索缓冲区内存不足")?;
            }
            if j.is_multiple_of(batch){w.check()?;}
            let p=a+(b-a)*(j as f32/count as f32);
            let direction=(b-a).normalized();
            let normal=vec2(-direction.y,direction.x);
            let mut best=(o.contrast*257.,p);
            let mut read=|v:Pos2|{
                let [x,y]=[v.x as u32,v.y as u32];
                if x>=doc.width||y>=doc.height{return [0.;2];}
                let key=tiles::coord(x,y);
                if cache.len()>=pages&&!cache.contains_key(&key){cache.clear();}
                let c=cache.entry(key).or_insert_with(||reader.tile(key))[tiles::offset(x,y)];
                [mask::luma(c) as f32,c[3] as f32]
            };
            for offset in -(rad as i32)..=rad as i32{
                let at=p+normal*offset as f32;
                if at.x<0.||at.y<0.||at.x>=doc.width as f32||at.y>=doc.height as f32{continue;}
                let left=read(at-normal);let right=read(at+normal);
                let edge=(left[0]-right[0]).abs().max((left[1]-right[1]).abs());
                let score=edge*(1.-0.65*(offset as f32/rad).powi(2));
                if score>best.0{best=(score,at);}
            }
            output.push([best.1.x,best.1.y]);
        }
    }
    *points=output;
    Ok(())
}

#[cfg(test)]
mod magnetic_tests {
    use super::*;

    #[test]
    fn a_wide_lasso_can_reach_a_distant_one_pixel_edge_and_obeys_its_budget() {
        let mut doc = Document::new(400, 80, Depth::Sixteen).unwrap();
        doc.paper = None;
        for y in 0..80 {
            doc.active_mut().pixels.row_mut(250, y, 251)[0] = [32770, 21, 4099, 65535];
        }
        let ctx = mousedraw_workset::Context::standalone();
        let points = vec![[120., 10.], [120., 70.]];
        for (width, expected) in [(64., 120.), (160., 249.), (256., 249.)] {
            let mut line = points.clone();
            let options = Options { magnet: width, ..Default::default() };
            magnet(&doc, &mut line, &options, Work::new(&ctx, 4 * MIB)).unwrap();
            assert!(line.len() >= 2);
            assert!(line.iter().all(|p| (p[0] - expected).abs() < 0.01), "{line:?}");
        }
        let mut line = points.clone();
        assert!(magnet(&doc, &mut line, &Options::default(), Work::new(&ctx, 0)).is_err());
        assert_eq!(line, points);
    }
}
