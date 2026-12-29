use super::*;
mod indices;

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Snap{
    pub enabled:bool,pub grid:bool,pub guides:bool,pub canvas:bool,pub layers:bool,pub selection:bool,
    pub centers:bool,pub angles:bool,pub sizes:bool,pub spacing:bool,pub nodes:bool,pub text:bool,pub shapes:bool,
    pub artboards:bool,pub slices:bool,
    pub radius:f64,pub strength:f64,
}
impl Default for Snap{
    fn default()->Self{
        Self{enabled:true,grid:false,guides:true,canvas:true,layers:true,selection:true,centers:true,
            angles:true,sizes:true,spacing:true,nodes:true,text:true,shapes:true,artboards:false,slices:false,radius:8.,strength:65.}
    }
}
impl Snap{
    pub fn reach(&self,pixel:f64)->f64{pixel*self.radius.clamp(1.,64.)*(0.35+self.strength.clamp(0.,100.)*0.01)}
    pub fn active(&self)->bool{self.enabled||self.grid}
}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Anchor{Canvas,Layer,Selection,Guide,Grid,Text,Baseline,Shape,Node,Size,Space,Angle,Artboard,Slice}
impl Anchor{
    pub fn title(self)->&'static str{
        match self{
            Self::Canvas=>"画布",Self::Layer=>"图层",Self::Selection=>"选区",Self::Guide=>"参考线",Self::Grid=>"网格",
            Self::Text=>"文字",Self::Shape=>"形状",Self::Node=>"节点",Self::Size=>"等尺寸",Self::Space=>"等间距",Self::Angle=>"角度",
            Self::Artboard=>"画板",Self::Slice=>"切片",Self::Baseline=>"文字基线",
        }
    }
    fn allowed(self,s:&Snap)->bool{
        match self{
            Self::Canvas=>s.canvas,Self::Layer=>s.layers,Self::Selection=>s.selection,Self::Guide=>s.guides,
            Self::Grid=>s.grid,Self::Text|Self::Baseline=>s.text,Self::Shape=>s.shapes,Self::Node=>s.nodes,
            Self::Artboard=>s.artboards,Self::Slice=>s.slices,
            Self::Size=>s.sizes,Self::Space=>s.spacing,Self::Angle=>s.angles,
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Hint{
    pub axis:Axis,pub at:f64,pub lo:f64,pub hi:f64,pub kind:Anchor,pub measure:Option<f64>,
}
#[derive(Clone,Debug,Default)]
pub struct Hit{
    pub point:Point,pub rails:[Option<Hint>;2],pub diagonal:Option<[Point;2]>,
}
impl Hit{
    pub fn active(&self)->bool{self.diagonal.is_some()||self.rails.iter().any(Option::is_some)}
}
#[derive(Clone,Copy)]
struct Item{owner:u64,kind:Anchor,b:Bounds}
#[derive(Clone,Copy)]
struct Stop{at:f64,item:Item,center:bool}
#[derive(Default)]
pub struct AxisTargets{stops:Vec<Stop>}
#[derive(Default)]
pub struct Targets{
    axes:[AxisTargets;2],items:Vec<Item>,
}
fn layer_bounds(d:&Document,l:&mousedraw_canvas::Layer,ctx:&Context)->Result<Option<Bounds>>{
    let mut x0=d.width;let mut y0=d.height;let mut x1=0;let mut y1=0;
    for (key,tile) in l.pixels.iter(){
        ctx.checkpoint()?;
        let x=key[0]*tiles::EDGE;let y=key[1]*tiles::EDGE;
        if x>=d.width||y>=d.height||x>=x0&&y>=y0&&x+tiles::EDGE<=x1&&y+tiles::EDGE<=y1{continue;}
        for (j,row) in tile.pixels().chunks_exact(tiles::SIDE).take((d.height-y)as usize).enumerate(){
            let row=&row[..((d.width-x)as usize).min(tiles::SIDE)];
            let Some(a)=row.iter().position(|p|p[3]!=0)else{continue;};
            let b=row.iter().rposition(|p|p[3]!=0).unwrap();
            x0=x0.min(x+a as u32);x1=x1.max(x+b as u32+1);
            y0=y0.min(y+j as u32);y1=y1.max(y+j as u32+1);
        }
    }
    Ok((x1>x0&&y1>y0).then(||Bounds::new(Point::new(x0 as f64,y0 as f64),Point::new(x1 as f64,y1 as f64))))
}
impl Targets{
    pub fn add(&mut self,b:Bounds,kind:Anchor,owner:u64){
        if !b.min.valid()||!b.max.valid()||self.items.len()>8192{return;}
        let item=Item{owner,kind,b};self.items.push(item);
        for axis in [Axis::X,Axis::Y]{
            let list=&mut self.axes[axis.index()].stops;
            list.push(Stop{at:axis.coord(b.min),item,center:false});
            if axis.coord(b.min)!=axis.coord(b.max){
                list.push(Stop{at:axis.coord(b.max),item,center:false});
                list.push(Stop{at:axis.coord(b.center()),item,center:true});
            }
        }
    }
    pub fn sort(&mut self){
        for a in &mut self.axes{a.stops.sort_unstable_by(|x,y|x.at.total_cmp(&y.at));}
    }
    pub fn canvas(size:[u32;2])->Self{
        let mut t=Self::default();
        t.add(Bounds::new(Point::ZERO,Point::new(size[0]as f64,size[1]as f64)),Anchor::Canvas,0);t.sort();t
    }
    pub fn collect(d:&Document,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        let mut t=Self::canvas(d.dimensions());
        t.pages(d);
        if let Some([a,b,c,e])=d.selection.as_ref().and_then(|s|s.bounds()){
            t.add(Bounds::new(Point::new(a as f64,b as f64),Point::new(c as f64,e as f64)),Anchor::Selection,0);
        }
        for l in d.layers.iter().rev().filter(|l|!l.group&&l.opacity>0&&d.effective_visible(l.id)){
            ctx.checkpoint()?;
            if mousedraw_canvas::effect::text(l)&&t.text_targets(l).is_some(){continue;}
            if let Some(bounds)=layer_bounds(d,l,ctx)?{
                let anchor=if mousedraw_canvas::effect::text(l){Anchor::Text}
                    else if mousedraw_canvas::effect::vector(l){Anchor::Shape}else{Anchor::Layer};
                t.add(bounds,anchor,l.id);
                if anchor==Anchor::Shape&&let Ok(Some(v))=mousedraw_paths::layer_vector(l){
                    for c in &v.items{
                        for n in &c.nodes{
                            if t.items.len()>8192{break;}
                            t.add(Bounds::new(n.at,n.at),Anchor::Node,l.id);
                        }
                    }
                }
            }
        }
        t.sort();Ok(t)
    }
    pub fn snap_point(&self,p:Point,origin:Option<Point>,book:&Book,s:&Snap,pixel:f64)->Hit{
        self.solve(Bounds::new(p,p),origin,book,s,pixel,0)
    }
    pub fn align(&self,b:Bounds,owner:u64,book:&Book,s:&Snap,pixel:f64)->Hit{
        self.solve(b,None,book,s,pixel,owner)
    }
    fn solve(&self,b:Bounds,origin:Option<Point>,book:&Book,s:&Snap,pixel:f64,owner:u64)->Hit{
        let mut hit=Hit{point:b.min,..Default::default()};
        if !s.active()||!b.min.valid()||!b.max.valid()||!pixel.is_finite()||pixel<=0.{return hit;}
        let radius=s.reach(pixel);
        let mut best=[radius+1e-7;2];
        let mut delta=[0.;2];
        let mut diagonal=None;
        let mut diagonal_distance=f64::INFINITY;
        let is_point=b.min==b.max;
        for axis in [Axis::X,Axis::Y]{
            let i=axis.index();let other=axis.other();
            let at=axis.coord(b.min);let size=axis.coord(b.size());
            let mut submit=|source:f64,target:f64,kind:Anchor,ref_box:Bounds,measure:Option<f64>|{
                let offset=target-source;
                if offset.abs()>=best[i]{return;}
                best[i]=offset.abs();delta[i]=offset;
                hit.rails[i]=Some(Hint{axis,at:target,lo:other.coord(ref_box.min).min(other.coord(b.min)),
                    hi:other.coord(ref_box.max).max(other.coord(b.max)),kind,measure});
            };
            let mut before=None;let mut after=None;
            if s.enabled&&s.text&&owner!=0&&!is_point&&let Some(frame)=self.items.iter().find(|v|v.owner==owner&&v.kind==Anchor::Text){
                let movement=at-axis.coord(frame.b.min);
                let list=&self.axes[i].stops;
                let mut references=list.iter().filter(|s|s.item.kind==Anchor::Baseline&&s.item.owner!=owner).peekable();
                let mut previous=None;
                for own in list.iter().filter(|s|s.item.kind==Anchor::Baseline&&s.item.owner==owner){
                    let from=own.at+movement;
                    while references.peek().is_some_and(|s|s.at<from){previous=references.next();}
                    for candidate in [previous,references.peek().copied()].into_iter().flatten(){
                        submit(from,candidate.at,Anchor::Baseline,candidate.item.b,None);
                    }
                }
            }
            if s.enabled&&(s.sizes&&origin.is_some()||s.spacing&&!is_point){
                for item in self.items.iter().filter(|v|v.kind!=Anchor::Node&&v.kind!=Anchor::Canvas&&v.kind.allowed(s)&&(owner==0||v.owner!=owner)){
                    let a=axis.coord(item.b.min);let z=axis.coord(item.b.max);
                    if let Some(o)=origin&&s.sizes{
                        let length=z-a;let desired=axis.coord(o)+(at-axis.coord(o)).signum()*length;
                        if length>0.&&at!=axis.coord(o){submit(at,desired,Anchor::Size,item.b,Some(length));}
                    }
                    if other.coord(item.b.min)>other.coord(b.max)||other.coord(item.b.max)<other.coord(b.min){continue;}
                    if z<=at&&before.is_none_or(|v:f64|z>v){before=Some(z);}
                    if a>=at+size&&after.is_none_or(|v:f64|a<v){after=Some(a);}
                }
                if let (Some(a),Some(z))=(before,after)&&s.spacing&&!is_point{
                    let gap=(z-a-size)*0.5;
                    if gap>0.{submit(at,a+gap,Anchor::Space,b,Some(gap));}
                }
            }
            let probes=[b.min,b.max,b.center()];
            for point in probes.iter().copied().take(if is_point{1}else if s.centers{3}else{2}){
                let v=axis.coord(point);
                if s.grid{
                    let origin=axis.coord(book.origin);let step=book.grid.as_ref().map_or(64.,|g|g.pitch(axis));
                    if step>0.{
                        let q=origin+((v-origin)/step).round()*step;
                        submit(v,q,Anchor::Grid,b,None);
                    }
                }
                if !s.enabled{continue;}
                if s.guides{
                    for line in &book.items{
                        if line.angle.abs()<1e-8{
                            if line.axis==axis{submit(v,line.at,Anchor::Guide,b,None);}
                        }else if i==0{
                            let q=line.project(point);
                            let dist=(q-point).norm();
                            if dist<=radius&&dist<diagonal_distance{
                                diagonal_distance=dist;diagonal=Some((q-point,q,line.normal().perp()));
                            }
                        }
                    }
                }
                let list=&self.axes[i].stops;
                let first=list.partition_point(|a|a.at<v-radius);
                for stop in list[first..].iter().take_while(|n|n.at<=v+radius){
                    let item=stop.item;
                    if owner!=0&&item.owner==owner||!item.kind.allowed(s)||stop.center&&!s.centers||!is_point&&item.kind==Anchor::Baseline{continue;}
                    submit(v,stop.at,item.kind,item.b,None);
                }
            }
        }
        if s.enabled&&s.angles&&let Some(o)=origin{
            let d=b.min-o;let length=d.norm();
            if length>radius*4.{
                let step=PI/12.;let u=Point::from_angle((d.y.atan2(d.x)/step).round()*step);
                let q=o+u*d.dot(u);let dist=(q-b.min).norm();
                if dist<diagonal_distance&&dist<radius*0.55{diagonal_distance=dist;diagonal=Some((q-b.min,o,u));}
            }
        }
        if let Some((adjustment,base,dir))=diagonal&&diagonal_distance<best[0].min(best[1]){
            hit.point=b.min+adjustment;hit.rails=[None,None];hit.diagonal=Some([base,base+dir]);
        }else{hit.point=b.min+Point::from(delta);}
        hit
    }
}
