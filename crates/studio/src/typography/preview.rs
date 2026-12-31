use super::*;
use canvas::{Color,EDGE,tiles};
use egui::{TextureHandle,TextureOptions};
use serde_json::Value;

fn resize_plane(input:&Tiles,background:Color,size:Coord,scale:f32,free:&mut usize,ctx:&Work)->Result<Tiles>{
    if scale==1.{return Ok(input.clone());}
    let mut dst=Tiles::default();
    let inverse=1./scale;
    let mut cache=None;
    for (at,source) in input.iter(){
        ctx.checkpoint()?;
        let [x,y]=at.map(|i|i*EDGE);
        let [x0,y0]=[x,y].map(|n|(n as f32*scale-0.5).floor().max(0.) as u32);
        let [x1,y1]=[x,y].map(|n|((n+EDGE) as f32*scale+0.5).ceil() as u32);
        for b in y0..y1.min(size[1]){
            let sy=((b as f32+0.5)*inverse) as u32;
            if sy<y||sy>=y+EDGE{continue;}
            for a in x0..x1.min(size[0]){
                let sx=((a as f32+0.5)*inverse) as u32;
                if sx<x||sx>=x+EDGE{continue;}
                let pixel=source.span(tiles::offset(sx,sy),1)[0];
                if pixel==background{continue;}
                let tile=tiles::coord(a,b);
                if cache!=Some(tile){
                    if dst.tile(tile).is_none(){*free=free.checked_sub(tiles::BYTES+512).ok_or("文字预览图层过多")?;}
                    cache=Some(tile);
                }
                dst.row_mut_with(a,b,size[0],background)[0]=pixel;
            }
        }
    }
    Ok(dst)
}
fn bitmap(d:&Document,ink:Option<&Tiles>,ctx:&Work)->Result<egui::ColorImage>{
    let [w,h]=d.dimensions();
    let mut pixels=Vec::with_capacity((w*h) as usize);
    let mut row=vec![canvas::CLEAR;w as usize];
    for y in 0..h{
        if y%8==0{ctx.checkpoint()?;}
        if let Some(layer)=ink{
            let mut x=0;
            while x<w{
                let samples=layer.row(x,y,w);
                row[x as usize..x as usize+samples.len()].copy_from_slice(samples);
                x+=samples.len() as u32;
            }
        }else{canvas::sample_span(d,0,y,true,&mut row);}
        pixels.extend(row.iter().map(|&p|{
            let [r,g,b,a]=canvas::rgba8(p);
            C::from_rgba_unmultiplied(r,g,b,a)
        }));
    }
    Ok(egui::ColorImage{size:[w as usize,h as usize],pixels})
}
fn texture(ctx:&Context,key:&str,image:egui::ColorImage)->TextureHandle{
    ctx.load_texture(key,image,TextureOptions::LINEAR)
}

pub(super) struct Curve{pub name:String,nodes:Vec<text::Node>,closed:bool}
impl Curve{
    pub fn snapshot(&self,t:&Spec)->Result<text::TextPath>{
        let nodes=self.nodes.iter().map(|n|n.map(|p|t.local(p))).collect();
        let path=text::TextPath{mode:text::PathMode::Snapshot,name:self.name.clone(),closed:self.closed,nodes,..Default::default()};
        text::Route::new(&path)?;
        Ok(path)
    }
}
fn curves(d:&Document,ctx:&Work)->Result<Vec<Curve>>{
    let mut records=Vec::new();
    let mut available=46000usize;
    let mut add=|label:&str,v:&Value|{
        let Some(list)=v["items"].as_array()else{return;};
        for (i,item) in list.iter().enumerate(){
            if records.len()>=512{break;}
            let Some(data)=item["nodes"].as_array()else{continue;};
            if data.len()<2||data.len()>13500||data.len()>available{continue;}
            let Ok(nodes)=serde_json::from_value::<Vec<text::Node>>(item["nodes"].clone())else{continue;};
            let name:String=label.chars().take(96).collect();
            let name=if list.len()==1{name}else{format!("{name} · {}",i+1)};
            available-=nodes.len();
            records.push(Curve{name,nodes,closed:item["closed"].as_bool().unwrap_or_default()});
        }
    };
    let parse=|raw:&Arc<str>|if raw.len()<=8*MIB{serde_json::from_str::<Value>(raw).ok()}else{None};
    if let Some(root)=d.metadata.get("mds1.root").and_then(parse){
        let extra=&root["extra"];
        add("工作路径",&extra["workPath"]);
        if let Some(rows)=extra["paths"]["items"].as_array(){
            for p in rows{
                ctx.checkpoint()?;
                add(p["name"].as_str().unwrap_or("保存路径"),&p["vector"]);
            }
        }
    }
    for l in &d.layers{
        ctx.checkpoint()?;
        let Some(o)=l.metadata.get("mds1.row").and_then(parse)else{continue;};
        add(&format!("{} · 矢量蒙版",l.name),&o["vectorMask"]);
        add(&format!("{} · 形状",l.name),&o["vector"]);
    }
    Ok(records)
}
struct Scene{
    doc:Document,
    target:u64,
    scale:f32,
    paths:Vec<Curve>,
}
struct Loaded{
    model:Arc<Scene>,
    background:egui::ColorImage,
    original:Option<egui::ColorImage>,
}
fn reduce(mut doc:Document,id:Option<u64>,edge:u32,cap:usize,ctx:&Work)->Result<Loaded>{
    let paths=curves(&doc,ctx)?;
    let side=doc.width.max(doc.height);
    let planes=doc.layers.iter().map(|l|usize::from(!l.pixels.is_empty())+usize::from(l.mask.is_some())+
        usize::from(canvas::vector_mask::for_layer(&doc,l).is_some())).sum::<usize>().max(1);
    let bound=((cap as f64*0.7/(planes as f64*8.+20.)).sqrt() as u32).max(128);
    let scale=edge.min(bound).min(side) as f32/side as f32;
    let size=doc.dimensions().map(|v|((v as f32*scale).round() as u32).max(1));
    let mut free=cap.checked_sub((size[0]*size[1]) as usize*14+4*MIB).ok_or("文字预览内存不足")?;
    doc.width=size[0];doc.height=size[1];doc.selection=None;doc.assets.clear();doc.metadata.clear();
    let mut vectors=std::collections::BTreeMap::new();
    for i in 0..doc.layers.len(){
        let l=&doc.layers[i];
        if let Some((mask,base))=canvas::vector_mask::for_layer(&doc,l){
            let plane=resize_plane(mask,[0,0,0,base],size,scale,&mut free,ctx)?;
            vectors.insert(canvas::vector_mask::key(l.id),plane);
        }
        let l=&mut doc.layers[i];
        l.pixels=resize_plane(&l.pixels,canvas::CLEAR,size,scale,&mut free,ctx)?;
        if let Some(mask)=&mut l.mask{*mask=resize_plane(mask,[0,0,0,l.mask_default],size,scale,&mut free,ctx)?;}
    }
    doc.planes=vectors;
    let original=if id.is_some(){Some(bitmap(&doc,None,ctx)?)}else{None};
    let target=if let Some(id)=id{
        doc.layer_mut(id).ok_or(CHANGED)?.pixels=Tiles::default();
        id
    }else{
        let id=doc.next_id();
        let mut l=Layer::empty(id,"文字预览");
        let row=doc.active_layer();
        l.parent=if row.group{Some(row.id)}else{row.parent};
        let i=doc.active_index().ok_or(CHANGED)?+usize::from(!row.group);
        doc.layers.insert(i,l);
        doc.canonicalize()?;
        id
    };
    let background=bitmap(&doc,None,ctx)?;
    Ok(Loaded{model:Arc::new(Scene{doc,target,scale,paths}),background,original})
}
struct Base{
    model:Arc<Scene>,
    background:TextureHandle,
    original:Option<TextureHandle>,
}
struct Draft{
    ink:egui::ColorImage,
    complete:egui::ColorImage,
    spec:Spec,
    metrics:Metrics,
}
fn render(model:&Scene,spec:Spec,fonts:library::Bundle,budget:usize,ctx:&Work)->Result<Draft>{
    let view=Viewport{size:model.doc.dimensions(),origin:Point::ZERO,scale:model.scale,depth:Depth::Eight};
    let bytes=(view.size[0]*view.size[1]) as usize*10;
    let cap=budget.checked_sub(bytes).ok_or("请提高文字预览内存上限")?;
    let output=fonts.use_faces(cap,ctx,|faces,max|text::render(&spec,faces,view,max,ctx))?;
    let mut doc=model.doc.clone();
    let ink=bitmap(&doc,Some(&output.pixels),ctx)?;
    doc.layer_mut(model.target).ok_or(CHANGED)?.pixels=output.pixels;
    let complete=bitmap(&doc,None,ctx)?;
    Ok(Draft{ink,complete,spec,metrics:output.metrics})
}
struct Shown{
    ink:TextureHandle,
    complete:TextureHandle,
    spec:Spec,
    metrics:Metrics,
    serial:u64,
}
#[derive(Default)]
pub(super) struct Preview{
    loading:Option<Ticket<Loaded>>,
    base:Option<Base>,
    render:Option<Ticket<Draft>>,
    shown:Option<Shown>,
    head:Option<(u64,u64)>,
    due:Option<Instant>,
    pub problem:String,
    unavailable:bool,
    camera:Camera,
    surface:Option<Rect>,
    fingers:Vec<(u64,Pos2)>,
    pinch:bool,
    drag:Option<Drag>,
    hand:bool,
    isolate:bool,
    no_guides:bool,
    no_snap:bool,
    rails:[Option<f32>;2],
    checker:Option<TextureHandle>,
}
impl Preview{
    #[cfg(test)]
    pub fn example(&mut self,d:&Desk,spec:&Spec,serial:u64,library:&library::Library){
        let ctx=Work::standalone();
        let (_,doc)=d.editor.snapshot();
        let model=reduce(doc,None,if d.android{800}else{1100},128*MIB,&ctx).unwrap();
        let draft=render(&model.model,spec.clone(),library.bundle(d,spec),160*MIB,&ctx).unwrap();
        self.base=Some(Base{model:model.model,background:texture(&d.context,"example-background",model.background),original:None});
        self.shown=Some(Shown{ink:texture(&d.context,"example-ink",draft.ink),complete:texture(&d.context,"example-proof",draft.complete),
            spec:draft.spec,metrics:draft.metrics,serial});
        self.head=Some((serial,library.epoch));
    }
    pub fn paths(&self)->&[Curve]{self.base.as_ref().map_or(&[],|v|v.model.paths.as_slice())}
    pub fn reset_graphics(&mut self){
        self.base=None;self.loading=None;self.shown=None;self.checker=None;
        self.pause();self.fingers.clear();self.drag=None;self.pinch=false;
        self.unavailable=false;self.problem.clear();
    }
    pub fn pause(&mut self){self.render=None;self.head=None;self.due=None;}
    pub fn tick(&mut self,d:&Desk,id:Option<u64>,spec:&Spec,serial:u64,library:&library::Library){
        if self.unavailable{return;}
        if let Some(result)=self.loading.as_mut().and_then(Ticket::try_take){
            self.loading=None;
            match result{
                Ok(r)=>self.base=Some(Base{model:r.model,background:texture(&d.context,"type-context",r.background),
                    original:r.original.map(|img|texture(&d.context,"type-original",img))}),
                Err(e)=>{self.problem=e;self.unavailable=true;return;}
            }
        }
        if self.base.is_none()&&self.loading.is_none(){
            let (_,doc)=d.editor.snapshot();
            let edge=(if d.android{800}else{1100}).min(d.max_texture as u32);
            let t=d.resources.queue().and_then(|pool|{
                let cap=pool.stats().memory_limit.min(if d.android{72*MIB}else{152*MIB});
                pool.submit(Priority::Background,cap,move|ctx|reduce(doc,id,edge,cap,ctx))
            });
            match t{Ok(t)=>self.loading=Some(t),Err(e)=>{self.problem=e;self.unavailable=true;}}
            return;
        }
        let Some(base)=&self.base else{return;};
        let stamp=(serial,library.epoch);
        if self.head!=Some(stamp){
            self.head=Some(stamp);
            self.render=None;
            self.problem.clear();
            let wait=if self.shown.is_none(){0}else if self.drag.is_some(){90}else{34};
            self.due=Some(Instant::now()+Duration::from_millis(wait));
        }
        if let Some(result)=self.render.as_mut().and_then(Ticket::try_take){
            self.render=None;
            match result{
                Ok(r)=>{
                    self.shown=Some(Shown{metrics:r.metrics,ink:texture(&d.context,"type-ink",r.ink),
                        complete:texture(&d.context,"type-composite",r.complete),spec:r.spec,serial});
                }
                Err(e)=>self.problem=e,
            }
        }
        let Some(due)=self.due else{return;};
        if let Some(delay)=due.checked_duration_since(Instant::now()){d.context.request_repaint_after(delay);return;}
        self.due=None;
        let model=base.model.clone();
        let fonts=library.bundle(d,spec);
        let draft=spec.clone();
        let result=d.resources.queue().and_then(|pool|{
            let cap=pool.stats().memory_limit.min(if d.android{160*MIB}else{320*MIB});
            pool.submit(Priority::Interactive,cap,move|ctx|render(&model,draft,fonts,cap,ctx))
        });
        match result{Ok(t)=>self.render=Some(t),Err(e)=>self.problem=e}
    }
}

#[derive(Clone,Copy)]
struct Camera{shift:Vec2,zoom:f32,fit:f32}
impl Default for Camera{fn default()->Self{Self{shift:Vec2::ZERO,zoom:1.,fit:1.}}}
impl Camera{
    fn scale(self)->f32{self.fit*self.zoom}
    fn image(self,area:Rect,size:Vec2)->Rect{Rect::from_center_size(area.center()+self.shift,size*self.scale())}
    fn adjust(&mut self,area:Rect,from:Pos2,ratio:f32,pan:Vec2){
        let next=(self.zoom*ratio).clamp(0.1,(4./self.fit).max(12.));
        let offset=from-area.center();
        self.shift=(self.shift-offset)*(next/self.zoom)+offset+pan;
        self.zoom=next;
    }
    fn reset(&mut self){self.zoom=1.;self.shift=Vec2::ZERO;}
}

enum Part{Pan,Move,Size,Rotate,Width,Height,Route}
struct Drag{
    part:Part,initial:Spec,first:Pos2,camera:Camera,anchor:Point,
    center:Pos2,image:Rect,frame:[f32;4],route:Option<text::Route>,
}
fn point(p:Point)->Vec2{vec2(p.x,p.y)}
fn vector(p:Vec2)->Point{Point::new(p.x,p.y)}
fn screen(p:Point,image:Rect,scale:f32)->Pos2{image.min+point(p)*scale}
fn world(p:Pos2,image:Rect,scale:f32)->Point{vector((p-image.min)/scale)}
struct Handles{corners:[Pos2;4],turn:Pos2,anchor:Point,center:Pos2,top:Pos2,width:Option<Pos2>,height:Option<Pos2>,path:Option<Pos2>}
impl Handles{
    fn new(spec:&Spec,frame:[f32;4],route:Option<Point>,image:Rect,scale:f32)->Self{
        let [x,y,w,h]=frame;
        let map=|p|screen(spec.world(p),image,scale);
        let corners=[Point::new(x,y),Point::new(x+w,y),Point::new(x+w,y+h),Point::new(x,y+h)].map(map);
        let anchor=Point::new(x+w*0.5,y+h*0.5);
        let center=map(anchor);
        let top=corners[0].lerp(corners[1],0.5);
        let turn=top+(top-center).normalized()*26.;
        let width=(route.is_none()&&corners[1].distance(corners[2])>31.).then(||corners[1].lerp(corners[2],0.5));
        let height=(route.is_none()&&corners[0].distance(corners[1])>31.).then(||corners[2].lerp(corners[3],0.5));
        Self{corners,turn,anchor,center,top,width,height,path:route.map(map)}
    }
    fn part(&self,at:Pos2,threshold:f32)->Part{
        let near=|p:Pos2|p.distance(at)<=threshold;
        if self.path.is_some_and(near){Part::Route}
        else if near(self.turn){Part::Rotate}
        else if self.width.is_some_and(near){Part::Width}
        else if self.height.is_some_and(near){Part::Height}
        else if self.corners.iter().copied().any(near){Part::Size}
        else{Part::Move}
    }
    fn draw(&self,p:&egui::Painter,active:bool){
        let blue=C::from_rgb(36,134,219);
        let line=Stroke::new(1.35,blue);
        for i in 0..4{
            let a=self.corners[i];let b=self.corners[(i+1)%4];
            let length=a.distance(b);
            if length>2400.{p.line_segment([a,b],line);continue;}
            for j in (0..length.ceil() as usize).step_by(8){
                p.line_segment([a.lerp(b,j as f32/length),a.lerp(b,((j+5) as f32/length).min(1.))],line);
            }
        }
        if !active{return;}
        p.line_segment([self.top,self.turn],line);
        for at in self.corners.into_iter().chain(self.width).chain(self.height){
            p.circle(at,4.,C::WHITE,Stroke::new(1.5,C::from_rgb(20,100,176)));
        }
        p.circle(self.turn,5.,blue,Stroke::new(1.5,C::WHITE));
        if let Some(at)=self.path{p.circle(at,5.,C::from_rgb(6,153,113),Stroke::new(1.5,C::WHITE));}
    }
}
fn live_ink(p:&egui::Painter,image:Rect,scale:f32,spec:&Spec,rendered:&Shown){
    let mut mesh=egui::Mesh::with_texture(rendered.ink.id());
    let size=image.size()/scale;
    for uv in [pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]{
        let old=Point::new(size.x*uv.x,size.y*uv.y);
        let pos=screen(spec.world(rendered.spec.local(old)),image,scale);
        mesh.vertices.push(egui::epaint::Vertex{pos,uv,color:C::WHITE});
    }
    mesh.indices.extend([0,1,2,0,2,3]);
    p.add(egui::Shape::mesh(mesh));
}
impl Preview{
    pub fn pointer(&mut self,p:Pointer,ppp:f32){
        if p.source!=Source::Finger{return;}
        let Some(surface)=self.surface else{return;};
        let at=pos2(p.x/ppp.max(0.1),p.y/ppp.max(0.1));
        match p.phase{
            Phase::Down if surface.contains(at)&&self.fingers.len()<2=>{
                self.fingers.push((p.id,at));
                if self.fingers.len()==2{self.pinch=true;self.drag=None;self.rails=[None;2];}
            }
            Phase::Cancel|Phase::Leave=>{self.fingers.clear();self.pinch=false;self.drag=None;}
            Phase::Up=>{self.fingers.retain(|v|v.0!=p.id);if self.fingers.is_empty(){self.pinch=false;}}
            Phase::Move=>{
                let Some(i)=self.fingers.iter().position(|v|v.0==p.id)else{return;};
                let before=self.fingers[i].1;
                self.fingers[i].1=at;
                if self.fingers.len()==2{
                    let other=self.fingers[1-i].1;
                    let ratio=at.distance(other)/before.distance(other).max(2.);
                    self.camera.adjust(surface,before.lerp(other,0.5),ratio,(at-before)*0.5);
                }
            }
            _=>{}
        }
    }
    fn frame(&self,t:&Spec)->[f32;4]{
        self.shown.as_ref().map_or([0.,0.,t.box_width.max(t.character.size),t.box_height.max(t.character.size)],|v|v.metrics.frame)
    }
    pub(super) fn creative_frame(&self,t:&Spec)->[f32;4]{
        let [x,y,w,h]=self.frame(t);
        let scale=if let Some(shot)=&self.shown{
            t.character.size/shot.spec.character.size.max(1.)
        }else{1.};
        let w=if t.box_width>0.{t.box_width}else{(w*scale).max(t.character.size*0.4)};
        let h=if t.box_height>0.{t.box_height}else{(h*scale).max(t.character.size*0.4)};
        [x,y,w,h]
    }
    pub(super) fn creative_paint(&mut self,p:&egui::Painter,v:&crate::View,t:&Spec,editing:bool,serial:u64){
        self.surface=None;
        let Some(base)=&self.base else{return};
        let show_complete=editing&&self.shown.as_ref().is_some_and(|s|s.serial==serial);
        if editing&&self.problem.is_empty(){
            let id=if let Some(s)=&self.shown&&show_complete{s.complete.id()}else{base.background.id()};
            let corners=v.corners(Pos2::ZERO,v.size.to_pos2());
            p.add(egui::Shape::convex_polygon(corners.to_vec(),C::from_gray(222),Stroke::NONE));
            creative::sheet(p,v,id,|q|q);
        }
        if !show_complete&&self.problem.is_empty()&&!t.value.trim().is_empty()&&let Some(shot)=&self.shown{
            let ratio=t.character.size/shot.spec.character.size.max(1.);
            creative::sheet(p,v,shot.ink.id(),|q|{
                let local=shot.spec.local(q);
                t.world(Point::new(local.x*ratio,local.y*ratio))
            });
        }
    }
    fn handles(&self,t:&Spec,image:Rect)->Handles{
        Handles::new(t,self.frame(t),self.shown.as_ref().and_then(|v|v.metrics.start),image,self.camera.scale())
    }
    fn drag_start(&mut self,point:Pos2,image:Rect,spec:&Spec,pan:bool){
        let handles=self.handles(spec,image);
        let part=if pan||self.hand{Part::Pan}else if self.no_guides{Part::Move}
            else{handles.part(point,if self.fingers.is_empty(){9.}else{15.})};
        let route=if matches!(part,Part::Route){spec.path.as_ref().and_then(|s|text::Route::new(s).ok())}else{None};
        self.drag=Some(Drag{part,initial:spec.clone(),first:point,camera:self.camera,anchor:handles.anchor,
            center:handles.center,image,frame:self.frame(spec),route});
    }
    fn drag_to(&mut self,t:&mut Spec,p:Pos2,size:Vec2,m:Modifiers){
        let Some(d)=&self.drag else{return;};
        let delta=p-d.first;
        let scale=d.camera.scale();
        self.rails=[None;2];
        match d.part{
            Part::Pan=>self.camera.shift=d.camera.shift+delta,
            Part::Move=>{
                t.x=d.initial.x+delta.x/scale;t.y=d.initial.y+delta.y/scale;
                if !self.no_snap&&!m.ctrl&&!m.command{
                    let [x,y,w,h]=d.frame;
                    let corners=[Point::new(x,y),Point::new(x+w,y),Point::new(x+w,y+h),Point::new(x,y+h)].map(|p|t.world(p));
                    let min=corners.iter().fold(Vec2::splat(f32::INFINITY),|v,&p|v.min(point(p)));
                    let max=corners.iter().fold(Vec2::splat(f32::NEG_INFINITY),|v,&p|v.max(point(p)));
                    let mid=(min+max)*0.5;
                    let mut adjustment=Vec2::ZERO;
                    for k in 0..2{
                        let mut tolerance=5./scale;
                        for edge in [min,mid,max]{
                            for at in [0.,size[k]*0.5,size[k]]{
                                let gap=at-edge[k];
                                if gap.abs()<tolerance{self.rails[k]=Some(at);adjustment[k]=gap;tolerance=gap.abs();}
                            }
                        }
                    }
                    t.x+=adjustment.x;t.y+=adjustment.y;
                }
                t.x=t.x.clamp(-1e7,1e7);t.y=t.y.clamp(-1e7,1e7);
            }
            Part::Rotate|Part::Size=>{
                let mut pose=d.initial.pose();
                let start=d.first-d.center;
                let end=p-d.center;
                if matches!(d.part,Part::Rotate){
                    pose.angle+=(end.angle()-start.angle()).to_degrees();
                    if m.shift{pose.angle=(pose.angle/15.).round()*15.;}
                }else{
                    let amount=(end.length()/start.length().max(0.5)).clamp(0.01,100.);
                    pose.sx=(pose.sx*amount).clamp(0.01,64.);
                    pose.sy=(pose.sy.abs()*amount).clamp(0.01,64.)*pose.sy.signum();
                }
                let fixed=d.initial.world(d.anchor);t.matrix=pose.matrix();
                let moved=fixed-d.anchor.matrix(t.matrix);t.x=moved.x;t.y=moved.y;
            }
            Part::Width|Part::Height=>{
                let local=d.initial.local(world(p,d.image,scale))-d.initial.local(world(d.first,d.image,scale));
                if matches!(d.part,Part::Width){t.box_width=(d.frame[2]+local.x).clamp(1.,65536.);}
                else{t.box_height=(d.frame[3]+local.y).clamp(1.,65536.);}
            }
            Part::Route=>{
                if let (Some(route),Some(path))=(&d.route,&mut t.path){
                    path.start=route.nearest(d.initial.local(world(p,d.image,scale)));
                }
            }
        }
    }
    fn center(&mut self,t:&mut Spec,size:Vec2,shrink:bool){
        let Some(shown)=&self.shown else{return;};
        let Some([x,y,w,h])=shown.metrics.ink else{return;};
        let k=if shrink{((size.x-2.).max(1.)/w).min((size.y-2.).max(1.)/h).min(1.)}else{1.};
        t.x=size.x*0.5+(t.x-x-w*0.5)*k;t.y=size.y*0.5+(t.y-y-h*0.5)*k;
        t.matrix=t.matrix.map(|n|n*k);
        self.camera.reset();
    }
    pub fn show(&mut self,ui:&mut Ui,t:&mut Spec,serial:u64,doc:Coord,fixed:bool){
        let outer=ui.max_rect();
        let compact=outer.width()<430.||outer.height()<270.;
        let top=if compact{35.}else{50.};
        let bottom=if outer.height()<240.{0.}else{29.};
        let area=Rect::from_min_max(outer.min+vec2(0.,top),outer.max-vec2(0.,bottom));
        if !area.is_positive(){return;}
        self.surface=Some(area);
        let size=vec2(doc[0] as f32,doc[1] as f32);
        self.camera.fit=((area.width()-22.)/size.x).min((area.height()-22.)/size.y).max(0.0001);
        let bar=Rect::from_min_size(outer.min,vec2(outer.width(),top));
        let mut toolbar=panel::child(ui,"type-preview-tools",bar);
        toolbar.spacing_mut().item_spacing.x=2.;
        let side=(outer.width()/11.2).clamp(21.,33.);
        toolbar.horizontal_centered(|ui|{
            if widgets::icon(ui,Icon::Move,"拖动文字图层",!self.hand,side).clicked(){self.hand=false;}
            if widgets::icon(ui,Icon::Hand,"平移画布",self.hand,side).clicked(){self.hand=true;}
            if widgets::icon(ui,Icon::Eye,"显示边框与路径",!self.no_guides,side).clicked(){self.no_guides=!self.no_guides;}
            if widgets::icon(ui,Icon::Layers,"显示其他图层",!self.isolate,side).clicked(){self.isolate=!self.isolate;}
            if !compact&&ui.selectable_label(!self.no_snap,"吸附").on_hover_text("吸附画布边缘和中心，按 Ctrl 暂停").clicked(){self.no_snap=!self.no_snap;}
            if !fixed&&widgets::icon(ui,Icon::Scan,"文字居中",false,side).clicked(){self.center(t,size,false);}
            ui.add_space((ui.available_width()-3.*side-78.).max(0.));
            if widgets::icon(ui,Icon::ZoomOut,"缩小预览",false,side).clicked(){self.camera.adjust(area,area.center(),0.8,Vec2::ZERO);}
            let scale=self.camera.scale();
            if ui.small_button(format!("{:.0}%",scale*100.)).on_hover_text("实际像素").clicked(){self.camera.adjust(area,area.center(),1./scale,Vec2::ZERO);}
            if widgets::icon(ui,Icon::ZoomIn,"放大预览",false,side).clicked(){self.camera.adjust(area,area.center(),1.25,Vec2::ZERO);}
            if widgets::icon(ui,Icon::Maximize,"适应预览",false,side).clicked(){self.camera.reset();}
        });
        let response=ui.interact(area,ui.id().with("type-grab"),Sense::click_and_drag());
        if crate::widgets::double(&response){self.camera.reset();}
        if response.hovered()&&!self.pinch{
            let (scroll,p)=ui.input(|i|(i.smooth_scroll_delta.y,i.pointer.hover_pos()));
            if scroll!=0.{self.camera.adjust(area,p.unwrap_or(area.center()),(scroll*0.0025).clamp(-1.,1.).exp(),Vec2::ZERO);}
            ui.ctx().set_cursor_icon(if self.hand||fixed{egui::CursorIcon::Grab}else{egui::CursorIcon::Move});
        }
        if response.drag_started()&&!self.pinch&&let Some(p)=ui.input(|i|i.pointer.press_origin()){
            let hand=response.drag_started_by(egui::PointerButton::Middle)||fixed;
            self.drag_start(p,self.camera.image(area,size),t,hand);
        }
        if (response.dragged()||response.drag_stopped())&&!self.pinch&&let Some(p)=response.interact_pointer_pos(){
            self.drag_to(t,p,size,ui.input(|i|i.modifiers));
        }
        if response.drag_stopped()||!ui.input(|i|i.pointer.any_down()){self.drag=None;self.rails=[None;2];}
        let image=self.camera.image(area,size);
        let scale=self.camera.scale();
        let painter=ui.painter().with_clip_rect(ui.clip_rect().intersect(area));
        painter.rect_filled(area,5.,C::from_rgb(47,47,55));
        let uv=Rect::from_min_max(Pos2::ZERO,pos2(1.,1.));
        let checker=self.checker.get_or_insert_with(||{
            let bytes=(0..400).flat_map(|i|{
                let v=if (i/200+i%20/10)%2==0{225}else{250};[v,v,v,255]
            }).collect::<Vec<_>>();
            let mut opts=TextureOptions::NEAREST;opts.wrap_mode=egui::TextureWrapMode::Repeat;
            ui.ctx().load_texture("type-paper",egui::ColorImage::from_rgba_unmultiplied([20,20],&bytes),opts)
        });
        let surface=painter.with_clip_rect(painter.clip_rect().intersect(image));
        surface.image(checker.id(),image,Rect::from_min_size(Pos2::ZERO,image.size()/20.),C::WHITE);
        if let Some(base)=&self.base{
            if !self.problem.is_empty()&&base.original.is_some(){
                if let Some(orig)=&base.original{surface.image(orig.id(),image,uv,C::WHITE);}
            }else if let Some(shot)=&self.shown{
                if !self.isolate&&shot.serial==serial&&self.drag.is_none(){
                    surface.image(shot.complete.id(),image,uv,C::WHITE);
                }else{
                    if !self.isolate{surface.image(base.background.id(),image,uv,C::WHITE);}
                    if !t.value.trim().is_empty(){live_ink(&surface,image,scale,t,shot);}
                }
            }else if !self.isolate{surface.image(base.background.id(),image,uv,C::WHITE);}
        }
        let visible=!self.no_guides&&self.problem.is_empty()&&(!t.value.is_empty()||t.box_width>0.||t.box_height>0.);
        if visible{
            let handles=self.handles(t,image);
            if let Some(ready)=&self.shown&&t.path.is_some(){
                let path=ready.metrics.guide.iter().map(|&q|screen(t.world(q),image,scale)).collect::<Vec<_>>();
                if path.len()>=2{painter.add(egui::Shape::line(path,Stroke::new(1.2,C::from_rgb(6,153,113))));}
            }
            handles.draw(&painter,!fixed&&!self.hand);
        }
        let guide=Stroke::new(1.,C::from_rgb(246,92,172));
        if let Some(x)=self.rails[0]{painter.vline(image.left()+x*scale,image.y_range(),guide);}
        if let Some(y)=self.rails[1]{painter.hline(image.x_range(),image.top()+y*scale,guide);}
        let metrics=self.shown.as_ref().map(|r|&r.metrics);
        let frame=self.frame(t);
        if bottom>0.{
            let font=FontId::proportional(12.);
            let c=widgets::color(ui).sub;
            let info=format!("{} {}　{:.0} × {:.0} px",metrics.map_or(1,|m|m.rows),if t.vertical{"列"}else{"行"},frame[2],frame[3]);
            let y=area.bottom()+bottom*0.5;
            ui.painter().text(pos2(area.left(),y),Align2::LEFT_CENTER,info,font.clone(),c);
            if area.width()>350.{
                let label=if self.hand{"双指缩放视图"}else if t.path.is_some(){"拖动绿色圆点移动起点"}else{"拖动文字移动 · 拉角缩放"};
                ui.painter().text(pos2(area.right(),y),Align2::RIGHT_CENTER,label,font,c);
            }
        }
        if self.unavailable{
            let retry=Rect::from_center_size(area.center(),vec2(105.,32.));
            if ui.put(retry,egui::Button::new("重试预览")).clicked(){self.reset_graphics();}
        }else if let Some(metrics)=metrics{
            let outside=metrics.ink.is_some_and(|[x,y,w,h]|x<0.||y<0.||x+w>size.x||y+h>size.y);
            if outside&&!fixed{
                let rect=Rect::from_min_size(area.right_bottom()-vec2(124.,39.),vec2(116.,31.));
                if ui.put(rect,egui::Button::new("完整放入画布")).clicked(){self.center(t,size,true);}
            }else if metrics.overflow||metrics.missing>0{
                let hint=if metrics.missing>0{"部分字形缺失，请更换字体"}else if t.path.is_some(){"文字超出路径，可启用伸缩填满"}
                    else if t.clip_box{"超出文字框的内容已裁切"}else{"文字超出边框"};
                let rect=Rect::from_min_size(area.right_bottom()-vec2(218.,36.),vec2(210.,28.));
                painter.rect_filled(rect,4.,C::from_black_alpha(180));
                painter.text(rect.center(),Align2::CENTER_CENTER,hint,FontId::proportional(12.),C::WHITE);
            }
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn same_position_is_preserved_at_a_zoom_pivot(){
        let mut camera=Camera{fit:0.35,..Default::default()};
        let area=Rect::from_min_max(pos2(38.,45.),pos2(438.,245.));
        let size=vec2(1000.,300.);
        let at=pos2(80.,102.);
        let before=world(at,camera.image(area,size),camera.scale());
        camera.adjust(area,at,1.45,vec2(4.,8.));
        let after=world(at+vec2(4.,8.),camera.image(area,size),camera.scale());
        assert!((before-after).length()<0.01);
    }
    #[test]
    fn contextual_preview_does_not_bake_the_mask_or_overwrite_a_draft(){
        let mut doc=Document::new(256,128,Depth::Sixteen).unwrap();
        doc.paper=None;
        doc.active_mut().pixels.row_mut(10,10,256)[0]=[123,456,789,65535];
        let mask=canvas::Selection::new(doc.dimensions(),0);
        canvas::vector_mask::set(&mut doc,1,Some(&mask)).unwrap();
        let d=Desk::new(PathBuf::new(),false,None);
        let spec=Spec{value:"ABC".into(),x:10.,y:14.,..Default::default()};
        let ctx=Work::standalone();
        let base=reduce(doc.clone(),Some(1),128,64*MIB,&ctx).unwrap();
        let shot=render(&base.model,spec.clone(),d.typography.library.bundle(&d,&spec),64*MIB,&ctx).unwrap();
        assert!(shot.ink.pixels.iter().any(|p|p.a()>0));
        assert!(shot.complete.pixels.iter().all(|p|p.a()==0));
        assert_eq!(doc.active_layer().pixels.pixel(10,10),[123,456,789,65535]);
    }
    #[test]
    fn imported_routes_become_layer_relative_snapshots(){
        let mut doc=Document::new(341,105,Depth::Eight).unwrap();
        let nodes=[(10.,20.),(120.,20.)].map(|(x,y)|{
            let p=Point::new(x,y);text::Node{x,y,enter:p,exit:p}
        });
        let value=serde_json::json!({"extra":{"workPath":{"items":[{"nodes":nodes}]}}});
        doc.metadata.insert("mds1.root".into(),value.to_string().into());
        let spec=Spec{x:10.,y:20.,..Default::default()};
        let path=curves(&doc,&Work::standalone()).unwrap().remove(0).snapshot(&spec).unwrap();
        assert_eq!(path.nodes[0].x,0.);assert_eq!(path.nodes[1].x,110.);
        doc.metadata.clear();
        assert_eq!(text::Route::new(&path).unwrap().total,110.);
    }
}
