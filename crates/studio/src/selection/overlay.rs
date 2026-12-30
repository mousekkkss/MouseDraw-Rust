use super::*;
use egui::{ColorImage,Mesh,TextureHandle,TextureOptions,epaint::Vertex};
use mousedraw_canvas::{Coord,rgba8,blend};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Overlay{
    cache:Option<Cache>,pending:Option<(Key,Ticket<Image>)>,retry:f64,
}
struct Key{
    selection:Option<SelectionToken>,generation:Option<u64>,hidden:bool,
    region:Grid,
}
impl Key{
    fn valid(&self,selection:Option<&Selection>,revision:Option<u64>,hidden:bool,grid:Grid)->bool{
        self.generation==revision&&self.hidden==hidden&&matches_selection(&self.selection,selection)&&self.region.contains(grid)
    }
}
#[derive(Clone,Copy,PartialEq)]
struct Grid{lo:Coord,hi:Coord,step:u32}
impl Grid{
    fn new(view:View,size:Coord,ppp:f32)->Option<Self>{
        let rect=view.rect;
        if !rect.is_positive(){return None;}
        let whole=Rect::from_min_size(Pos2::ZERO,vec2(size[0] as f32,size[1] as f32));
        let points=[rect.left_top(),rect.right_top(),rect.right_bottom(),rect.left_bottom()].map(|p|view.document(p));
        let visible=Rect::from_points(&points).intersect(whole);
        if !visible.is_positive(){return None;}
        let target=(1./(view.zoom*ppp)).floor().max((visible.width().max(visible.height())/1408.).ceil()).max(1.) as u32;
        let step=target.next_power_of_two().min(65536);
        let down=|x:f32|x as u32/step*step;
        let up=|x:f32|(x.ceil() as u32).div_ceil(step)*step;
        let lo=[down(visible.left()),down(visible.top())];
        let hi=[up(visible.right()).min(size[0]),up(visible.bottom()).min(size[1])];
        Some(Self{lo,hi,step})
    }
    fn expanded(self,size:Coord)->Self{
        let pad=64*self.step;
        Self{
            lo:self.lo.map(|v|v.saturating_sub(pad)),
            hi:[(self.hi[0]+pad).min(size[0]),(self.hi[1]+pad).min(size[1])],
            ..self
        }
    }
    fn contains(self,v:Self)->bool{
        self.step==v.step&&(0..2).all(|i|self.lo[i]<=v.lo[i]&&self.hi[i]>=v.hi[i])
    }
    fn point(self,x:usize,y:usize)->Point{
        [(self.lo[0]+self.step*x as u32).min(self.hi[0]) as f32,(self.lo[1]+self.step*y as u32).min(self.hi[1]) as f32]
    }
}
struct Image{
    pixels:Option<ColorImage>,edges:Vec<[Point;2]>,bounds:Option<[u32;4]>,
}
struct Cache{key:Key,texture:Option<TextureHandle>,edges:Vec<[Point;2]>,bounds:Option<[u32;4]>}
enum Tint{
    None,
    Outside,
    Quick([u8;3],f32,bool),
    Planes(Document,u8,bool,Vec<Channel>),
}

fn view_color(c:Color,bits:u8,colored:bool)->Color{
    if !colored&&matches!(bits,1|2|4){
        let a=c[bits.trailing_zeros() as usize];return [a,a,a,65535];
    }
    let mut out=c;
    for (i,v) in out[..3].iter_mut().enumerate(){if bits&(1<<i)==0{*v=0;}}
    out[3]=65535;out
}
fn render(grid:Grid,sel:Option<&Selection>,tint:Tint,edges:bool,w:Work<'_>)->Result<Image,String>{
    let width=(grid.hi[0]-grid.lo[0]).div_ceil(grid.step) as usize;
    let height=(grid.hi[1]-grid.lo[1]).div_ceil(grid.step) as usize;
    let mut image=(!matches!(tint,Tint::None)).then(||ColorImage::new([width,height],C::TRANSPARENT));
    let mut active=if edges{vec![false;width*height]}else{Vec::new()};
    let mut max=0;
    let mut values=if edges{vec![0;width*height]}else{Vec::new()};
    let mut samples=BTreeMap::new();
    let bounds=if let Some(m)=sel{w.check()?;m.bounds()}else{None};
    let mut planes=Vec::new();
    if let Tint::Planes(d,_,_,rows)=&tint{
        for row in rows{if let Some(p)=d.planes.get(&row.key()){planes.push((row,p));}}
    }
    for j in 0..height{
        if j%16==0{w.check()?;}
        let y=(grid.lo[1]+j as u32*grid.step+grid.step/2).min(grid.hi[1]-1);
        for i in 0..width{
            let x=(grid.lo[0]+i as u32*grid.step+grid.step/2).min(grid.hi[0]-1);
            let k=j*width+i;
            let a=sel.map_or(0,|m|m.value(x,y));
            if edges{max=max.max(a);values[k]=a;}
            let Some(out)=image.as_mut()else{continue;};
            out.pixels[k]=match &tint{
                Tint::Outside=>C::from_white_alpha(((u32::from(!a)+128)/257)as u8),
                Tint::Quick([r,g,b],opacity,selected)=>{
                    let v=if *selected{a}else{!a};
                    C::from_rgba_unmultiplied(*r,*g,*b,(f32::from(v)*opacity/257.).round() as u8)
                }
                Tint::Planes(doc,bits,colored,_)=>{
                    if *bits==0&&planes.len()==1{
                        C::from_gray(((u32::from(planes[0].1.pixel(x,y)[3])+128)/257) as u8)
                    }else{
                        let mut base=match *bits{
                            0=>[0,0,0,65535],7=>[0;4],
                            _=>{
                                let key=tiles::coord(x,y);
                                if samples.len()>=72&&!samples.contains_key(&key){samples.clear();}
                                let page=samples.entry(key).or_insert_with(||mousedraw_canvas::flatten_tile(doc,key,true));
                                view_color(page[tiles::offset(x,y)],*bits,*colored)
                            }
                        };
                        for (row,plane) in &planes{
                            let val=plane.pixel(x,y)[3];
                            let coverage=if row.display==Display::Selected{val}else{!val};
                            if coverage==0{continue;}
                            let [r,g,b]=row.color.map(|v|u16::from(v)*257);
                            base=blend(base,[r,g,b,coverage],(row.opacity*65535.).round() as u16,Blend::Normal);
                        }
                        let [r,g,b,a]=rgba8(base);C::from_rgba_unmultiplied(r,g,b,a)
                    }
                }
                Tint::None=>C::TRANSPARENT,
            };
        }
    }
    let mut lines=Vec::new();
    if edges&&max>0{
        let cut=if max>=32768{32768}else{1};
        for (dst,v) in active.iter_mut().zip(values){*dst=v>=cut;}
        for vertical in [false,true]{
            let (count,len,stride,step)=if vertical{(width,height,1,width)}else{(height,width,width,1)};
            for outer in 0..=count{
                if outer%64==0{w.check()?;}
                let axis=usize::from(!vertical);
                if outer==0&&grid.lo[axis]>0||outer==count&&sel.is_some_and(|m|grid.hi[axis]<m.size()[axis]){continue;}
                let mut start=None;
                for inner in 0..=len{
                    let k=outer*stride+inner*step;
                    let boundary=inner<len&&((outer>0&&active[k-stride])^(outer<count&&active[k]));
                    if boundary{
                        if start.is_none(){start=Some(inner);}
                    }else if let Some(from)=start.take(){
                        if lines.len()>=65536{
                            let out=image.get_or_insert_with(||ColorImage::new([width,height],C::TRANSPARENT));
                            let idx=(outer.min(count-1))*stride+from*step;
                            for offset in 0..inner-from{out.pixels[idx+offset*step]=if (outer+from+offset)%8<4{C::WHITE}else{C::BLACK};}
                        }else{
                            let point=|i|if vertical{grid.point(outer,i)}else{grid.point(i,outer)};
                            lines.push([point(from),point(inner)]);
                        }
                    }
                }
            }
        }
    }
    Ok(Image{pixels:image,edges:lines,bounds})
}
impl Overlay{
    #[cfg(test)]
    pub(super) fn ready(&self)->bool{self.cache.is_some()&&self.pending.is_none()}
    pub fn invalidate(&mut self){self.cache=None;self.pending=None;self.retry=0.;}
    pub fn bounds(&self)->Option<[u32;4]>{self.cache.as_ref().and_then(|c|c.bounds)}
}
fn project(view:View,p:Point)->Pos2{view.screen(pos2(p[0],p[1]))}
fn stripe(p:&egui::Painter,a:Pos2,b:Pos2,phase:f32){
    let d=b-a;
    let len=d.length();
    if len<0.1{return;}
    p.line_segment([a,b],Stroke::new(1.5,C::BLACK));
    let unit=d/len;
    let mut x=-phase;
    while x<len {
        let end=(x+4.).min(len);
        if end>0.{p.line_segment([a+unit*x.max(0.),a+unit*end],Stroke::new(1.,C::WHITE));}
        x+=8.;
    }
}
impl Desk{
    pub fn selection_overlay(&mut self,ui:&Ui){
        self.mask_overlay(ui);
        let view=self.view;
        let painter=ui.painter_at(view.rect);
        let sel=self.current_mask().cloned();
        let quick=self.selections.quick.is_some();
        let outside=self.creative_selecting()&&!quick;
        let hidden=self.selections.hidden||quick;
        let mask_visible=sel.is_some()&&!hidden;
        let channels=self.selections.channels.overlay()&&!quick&&!outside;
        if quick||channels||mask_visible{
            if let Some(grid)=Grid::new(view,self.editor.doc().dimensions(),self.ppp){
                let revision=channels.then(||self.editor.revision());
                let valid=|key:&Key|key.valid(sel.as_ref(),revision,hidden,grid);
                let overlay=&mut self.selections.overlay;
                if overlay.pending.as_ref().is_some_and(|(k,_)|!valid(k)){overlay.pending=None;}
                if overlay.cache.as_ref().is_some_and(|c|!valid(&c.key)){overlay.cache=None;}
                if let Some(result)=overlay.pending.as_mut().and_then(|(_,t)|t.try_take()){
                    let (key,_)=overlay.pending.take().unwrap();
                    match result{
                        Ok(image)=>{
                            let texture=image.pixels.map(|c|ui.ctx().load_texture("selection-overlay",c,TextureOptions::NEAREST));
                            overlay.cache=Some(Cache{key,texture,edges:image.edges,bounds:image.bounds});
                        }
                        Err(e)=>{self.message=e;overlay.retry=self.now+1.;}
                    }
                }
                if overlay.cache.is_none()&&overlay.pending.is_none()&&self.now>=overlay.retry{
                    let region=grid.expanded(self.editor.doc().dimensions());
                    let tint=if quick{
                        let s=&self.selections.settings;
                        Tint::Quick(s.quick_color,s.quick_opacity,s.quick_selected)
                    }else if outside{
                        Tint::Outside
                    }else if channels{
                        let c=&self.selections.channels;
                        let shown=c.rows.iter().filter(|r|c.shown.contains(&r.plane)).cloned().collect();
                        Tint::Planes(self.editor.doc().clone(),c.visible,c.colored,shown)
                    }else{Tint::None};
                    let key=Key{region,selection:sel.as_ref().map(Selection::token),generation:revision,hidden};
                    let task=self.resources.queue().and_then(|pool|pool.submit(Priority::Background,36*MIB,move|ctx|{
                        render(region,sel.as_ref(),tint,mask_visible,Work::new(ctx,36*MIB))
                    }));
                    if let Ok(ticket)=task{overlay.pending=Some((key,ticket));}
                    else{overlay.retry=self.now+0.2;ui.ctx().request_repaint_after(Duration::from_millis(220));}
                }
                if let Some(c)=&overlay.cache{
                    if let Some(texture)=&c.texture{
                        let grid=c.key.region;
                        let [a,b]=grid.lo;let [x,y]=grid.hi;
                        let corners=view.corners(pos2(a as f32,b as f32),pos2(x as f32,y as f32));
                        let mut mesh=Mesh::with_texture(texture.id());
                        let color=if outside{C::from_rgba_unmultiplied(36,37,40,76)}else{C::WHITE};
                        for (pos,uv) in corners.into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)]){
                            mesh.vertices.push(Vertex{pos,uv,color});
                        }
                        mesh.indices.extend([0,1,2,0,2,3]);
                        if outside{hatch(&mut mesh,corners,view.rect);}
                        painter.add(mesh);
                    }
                    let offset=self.selections.drag.as_ref().filter(|d|d.code==338).map_or(Vec2::ZERO,|d|project(view,d.end())-project(view,d.start()));
                    let phase=((self.now*10.)%8.) as f32;
                    for (i,&[a,b]) in c.edges.iter().enumerate(){
                        let a=project(view,a)+offset;let b=project(view,b)+offset;
                        if !Rect::from_two_pos(a,b).expand(1.).intersects(view.rect){continue;}
                        if c.edges.len()>5000{painter.line_segment([a,b],Stroke::new(1.,if (i+phase as usize)%8<4{C::WHITE}else{C::BLACK}));}
                        else{stripe(&painter,a,b,phase);}
                    }
                    if !c.edges.is_empty()&&self.input.contact.is_none()&&self.selections.drag.is_none(){
                        ui.ctx().request_repaint_after(Duration::from_millis(100));
                    }
                }
            }
        }else{self.selections.overlay.invalidate();}
        self.selection_drag_overlay(&painter);
        if outside{self.creative_contour(&painter);}
    }
    fn selection_drag_overlay(&self,painter:&egui::Painter){
        let view=self.view;
        let o=&self.selections.options;
        let blue=C::from_rgb(38,150,255);
        let red=C::from_rgb(237,56,82);
        if let Some(path)=&self.selections.path{
            let mut pts:Vec<_>=path.points.iter().copied().map(|p|project(view,p)).collect();
            if let Some(hover)=self.input.hover{pts.push(hover);}
            if let Some(&first)=pts.first(){painter.circle_filled(first,4.,C::WHITE);painter.circle_filled(first,2.,blue);}
            if pts.len()>1{painter.add(egui::Shape::line(pts,Stroke::new(1.5,blue)));}
        }
        let Some(d)=&self.selections.drag else{return;};
        let color=if d.mode==Mode::Subtract{red}else{blue};
        if matches!(d.code,271|328..=330|334){
            let [[x0,y0],[x1,y1]]=d.bounds(self.editor.doc().dimensions());
            let pts=if d.code==328{
                let center=pos2((x0+x1)*0.5,(y0+y1)*0.5);
                let radius=vec2((x1-x0)*0.5,(y1-y0)*0.5);
                (0..128).map(|n|view.screen(center+radius*Vec2::angled(std::f32::consts::TAU*n as f32/128.))).collect()
            }else{view.corners(pos2(x0,y0),pos2(x1,y1)).to_vec()};
            painter.add(egui::Shape::closed_line(pts,Stroke::new(1.4,color)));
            let text=format!("{} × {} px",(x1-x0) as u32,(y1-y0) as u32);
            let at=project(view,d.end())+vec2(10.,10.);
            let galley=painter.layout_no_wrap(text,FontId::proportional(12.),C::WHITE);
            painter.rect_filled(Rect::from_min_size(at,galley.size()).expand(4.),4.,C::from_black_alpha(180));
            painter.galley(at,galley,C::WHITE);
        }else if matches!(d.code,0|333|335|336){
            let diameter=d.paint.as_ref().map_or(o.diameter,paint::Recording::diameter);
            let c=if let Some(r)=&d.paint{if r.increasing(){blue}else{red}}else{color};
            let tint=C::from_rgba_unmultiplied(c.r(),c.g(),c.b(),115);
            let point=|p:&InkPoint|view.screen(pos2(p.x,p.y));
            let mut last=&d.points[0];
            let step=d.points.len().div_ceil(2048);
            for p in d.points.iter().step_by(step){
                let width=(diameter*view.zoom*if o.pressure{p.pressure.max(0.05)}else{1.}).max(1.);
                painter.line_segment([point(last),point(p)],Stroke::new(width,tint));last=p;
            }
            painter.circle_stroke(project(view,d.end()),(diameter*view.zoom*0.5).max(1.),Stroke::new(1.,C::WHITE));
        }else if matches!(d.code,272|331|332|337){
            let points=d.points.iter().step_by(d.points.len().div_ceil(4096)).map(|p|view.screen(pos2(p.x,p.y))).collect();
            painter.add(egui::Shape::line(points,Stroke::new(1.5,color)));
        }
    }
}

/// Project stripes in screen space and interpolate the A16 coverage UVs
/// at clipped vertices. The texture stays valid while panning, rotating and
/// zooming within a cached grid, without regenerating a screen-sized image.
fn hatch(mesh:&mut Mesh,corners:[Pos2;4],bounds:Rect){
    type Pair=(Pos2,Pos2);
    let initial=corners.into_iter().zip([pos2(0.,0.),pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)])
        .collect::<Vec<Pair>>();
    let dot=|p:Pos2|(p.x+p.y)*std::f32::consts::FRAC_1_SQRT_2;
    let clip=|input:&[Pair],output:&mut Vec<Pair>,cut:f32,high:bool|{
        output.clear();
        let Some(&mut_prev)=input.last()else{return;};
        let mut prior=mut_prev;
        for &now in input{
            let a=dot(prior.0)-cut;
            let b=dot(now.0)-cut;
            if (a>=0.)!=(b>=0.){
                let t=a/(a-b);
                output.push((prior.0.lerp(now.0,t),prior.1.lerp(now.1,t)));
            }
            if (b>=0.)==high{output.push(now);}
            prior=now;
        }
    };
    let step=12.;
    let mut left=Vec::with_capacity(8);
    let mut strip=Vec::with_capacity(8);
    let mut s=(dot(bounds.min)/step).floor()*step;
    let end=dot(bounds.max)+step;
    let color=C::from_rgba_unmultiplied(12,14,19,98);
    for _ in 0..4096{
        if s>end{break;}
        clip(&initial,&mut left,s-0.72,true);
        clip(&left,&mut strip,s+0.72,false);
        s+=step;
        if strip.len()<3{continue;}
        let base=mesh.vertices.len()as u32;
        for &(pos,uv) in &strip{mesh.vertices.push(Vertex{pos,uv,color});}
        for j in 2..strip.len()as u32{mesh.indices.extend([base,base+j-1,base+j]);}
    }
}

#[cfg(test)]
#[test]
fn diagonal_outside_mask_preserves_uv_after_rotation_and_mirroring(){
    let mut v=View::new([260,148]);
    v.layout(Rect::from_min_size(Pos2::ZERO,vec2(700.,474.)));
    v.radians=0.615;
    v.mirror=true;
    let mut mesh=Mesh::default();
    hatch(&mut mesh,v.corners(Pos2::ZERO,v.size.to_pos2()),v.rect);
    assert!(mesh.indices.len()>48);
    for vertex in &mesh.vertices{
        let p=(vertex.uv.to_vec2()*v.size).to_pos2();
        assert!(v.screen(p).distance(vertex.pos)<0.001);
        let d=(vertex.pos.x+vertex.pos.y)*std::f32::consts::FRAC_1_SQRT_2;
        assert!((d-(d/12.).round()*12.).abs()<0.73);
    }
}
