use super::*;

pub(super) struct Line{
    pub face:String,pub samples:Vec<InkPoint>,up:InkPoint,
}
pub(super) struct Stroke{
    pub lines:Vec<Line>,pub mode:Tool,open:bool,count:usize,previous:Point,
    source:Option<CloneSource>,pressure:f32,
}
fn inside_edge(map:&vp::Transform,a:Point,b:Point)->Option<Point>{
    let mut inside=a;let mut outside=b;
    let mut uv=map.hit(a)?;
    for _ in 0..16{
        let mid=(inside+outside)*0.5;
        if let Some(q)=map.hit(mid){inside=mid;uv=q}else{outside=mid}
    }
    Some(uv)
}
fn same(mode:Tool,ink:&Ink)->bool{
    matches!((mode,ink),(Tool::Paint,Ink::Color)|(Tool::Erase,Ink::Erase)|(Tool::Clone,Ink::Clone{..}))
}
fn sample(uv:Point,p:Pointer,pressure:f32)->InkPoint{
    InkPoint{x:uv.x as f32,y:uv.y as f32,pressure,tilt_x:p.tilt_x,tilt_y:p.tilt_y,azimuth:p.azimuth,time_us:p.time_us}
}
impl Stroke{
    pub(super) fn begin(mode:Tool,panel:&Panel,working:&Edit,at:Point,p:Pointer,shift:bool,d:&Desk)->Result<Self,String>{
        let plane=working.editable()?;
        if working.area.is_some()&&working.show_area().is_none(){return Err("绘制已限定在其他平面的选框，按 Ctrl+D 可取消".into())}
        let uv=plane.transform()?.hit(at).ok_or("请在平面内起笔")?;
        let mut source=None;
        if mode==Tool::Clone{
            let mut s=panel.pen.source.clone().ok_or("请先选定仿制源")?;
            if !panel.pen.aligned||s.to.is_none(){s.to=Some(uv)}
            source=Some(s);
        }
        let mut stroke=Self{source,mode,open:false,count:0,previous:at,pressure:1.,lines:vec![]};
        if shift&&let Some(tail)=working.scene.art.iter().rev().find_map(|a|{
            if a.plane==plane.id&&let Item::Paint(t)=&a.item&&same(mode,&t.ink){Some(t.up)}else{None}
        }){
            let uv=Point::new(tail.x as f64,tail.y as f64);
            stroke.add(plane,uv,p,d,false);
        }
        stroke.add(plane,uv,p,d,false);Ok(stroke)
    }
    fn add(&mut self,plane:&Plane,mut q:Point,p:Pointer,d:&Desk,shift:bool){
        if matches!(p.source,Source::Finger|Source::Mouse){self.pressure=1.}
        else if p.pressure.is_finite()&&p.pressure>0.{self.pressure=d.controls.pressure(p.pressure).clamp(0.01,1.)}
        else if p.phase==Phase::Down{self.pressure=0.03}
        if !self.open{
            self.lines.push(Line{face:plane.id.clone(),samples:vec![],up:sample(q,p,self.pressure)});self.open=true;
        }
        let line=self.lines.last_mut().unwrap();
        if shift&&let Some(first)=line.samples.first().copied(){
            q=axis(plane,Point::new(first.x as f64,first.y as f64),q);
            line.samples.truncate(1)
        }
        let mut value=sample(q,p,self.pressure);
        if p.phase==Phase::Up&&p.pressure==0.&&matches!(p.source,Source::Pen|Source::Eraser){value.pressure=0.}
        line.up=value;
        if p.phase==Phase::Up&&!line.samples.is_empty(){return}
        if line.samples.last().is_none_or(|v|v.x!=value.x||v.y!=value.y||v.pressure!=value.pressure||v.tilt_x!=value.tilt_x||v.tilt_y!=value.tilt_y){
            if value.pressure==0.{value.pressure=self.pressure;}
            line.samples.push(value);self.count+=1;
        }
    }
    pub(super) fn drag(&mut self,working:&Edit,q:Point,p:Pointer,d:&Desk,shift:bool)->Result<(),String>{
        if self.count>=17_000{return Err("单笔最多约 17000 个采样点，请分段绘制".into())}
        let book=&working.scene.book;
        let base=working.plane()?;
        let previous=self.previous;
        let prior=self.lines.last().filter(|_|self.open).and_then(|l|book.items.iter().find(|v|v.id==l.face));
        let next=if book.multi&&working.area.is_none(){
            prior.and_then(|face|Some((face,face.transform().ok()?.hit(q)?))).or_else(||book.hit(q))
        }else{base.transform()?.hit(q).map(|uv|(base,uv))}.filter(|(v,_)|!v.locked);
        if let Some(face)=prior&&next.is_none_or(|(v,_)|v.id!=face.id){
            if let Some(uv)=inside_edge(&face.transform()?,previous,q){self.add(face,uv,p,d,false)}
            self.open=false;
        }
        if let Some((face,uv))=next{
            if !self.open&&let Some(edge)=inside_edge(&face.transform()?,q,previous){self.add(face,edge,p,d,false)}
            self.add(face,uv,p,d,shift)
        }
        self.previous=q;
        if working.scene.art.len()+self.lines.len()>512{return Err("绘制项目已达上限，请先应用".into())}
        Ok(())
    }
    pub(super) fn finish(self,panel:&mut Panel,d:&Desk,edit:&mut Edit)->Result<(),String>{
        let [r,g,b]=panel.pen.color;
        let brush=panel.pen.brush(d);
        for (i,l) in self.lines.into_iter().enumerate(){
            let ink=match self.mode{
                Tool::Erase=>Ink::Erase,
                Tool::Clone=>{
                    let src=self.source.as_ref().ok_or("仿制源不可用")?;
                    Ink::Clone{texture:src.texture.clone(),offset:src.from-src.to.unwrap_or(src.from)}
                }
                _=>Ink::Color,
            };
            let color=if self.mode==Tool::Paint{rgba16([r,g,b,255])}else{[65535;4]};
            let clip=edit.area.as_ref().filter(|(id,_)|id==&l.face).map(|(_,a)|*a);
            let trace=Trace{ink,color,clip,brush:brush.clone(),seed:l.up.time_us.wrapping_add(i as u64),
                healing:panel.pen.heal,samples:Arc::new(l.samples),up:l.up};
            edit.scene.push(l.face,Item::Paint(Box::new(trace)))?;
        }
        if let Some(mut source)=self.source{
            if !panel.pen.aligned{source.to=None}
            panel.pen.source=Some(source);
        }
        Ok(())
    }
    pub(in crate::retouch::perspective) fn preview(&self)->impl Iterator<Item=(&str,&[InkPoint])>{
        self.lines.iter().map(|l|(l.face.as_str(),l.samples.as_slice()))
    }
}
