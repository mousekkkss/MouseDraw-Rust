//! Temporary 16 bit UV surfaces. Brush coordinates pass through the same
//! stroke integrator (including the release event) as the main canvas.
use super::*;
use mousedraw_ink::{Stroke,Surface,Tool,Symmetry};

pub(super) fn size(p:&Plane,preview:bool,mobile:bool,budget:usize)->Result<Coord,String>{
    let [a,b,c,d]=p.points;
    let x=(a-b).len().max((d-c).len())/p.width;
    let y=(a-d).len().max((b-c).len())/p.height;
    let (side,area):(f64,f64)=if preview{(1152.,820_000.)}else if mobile{(4096.,5_500_000.)}else{(8192.,14_700_000.)};
    let area=area.min(budget as f64/24.);
    let scale=(x.max(y).max(1.)*if preview{1.}else{1.2}).min(side/p.width.max(p.height)).min((area/(p.width*p.height)).sqrt());
    let dim=[p.width,p.height].map(|n|(n*scale).ceil().max(1.)as u32);
    let bytes=dim[0].div_ceil(EDGE)as usize*dim[1].div_ceil(EDGE)as usize*tiles::BYTES;
    if bytes.saturating_mul(2)>budget||(!preview&&area<4096.){return Err(MEMORY.into())}
    Ok(dim)
}
pub(super) struct Atlas{pub pixels:Tiles,pub size:Coord}
impl Surface for Atlas{
    fn size(&self)->Coord{self.size}
    fn row(&self,x:u32,y:u32)->&[Color]{self.pixels.row(x,y,self.size[0])}
    fn row_mut(&mut self,x:u32,y:u32)->&mut[Color]{self.pixels.row_mut(x,y,self.size[0])}
    fn has_baseline(&self)->bool{true}
    fn reset_to_baseline(&mut self){self.pixels=Tiles::default()}
}
fn uv(x:u32,y:u32,[w,h]:Coord)->Point{Point::new((x as f64+0.5)/w as f64,(y as f64+0.5)/h as f64)}
impl Atlas{
    pub fn render(doc:&Document,p:&Plane,art:&[Arc<Art>],size:Coord,preview:bool,ctx:&Context)->Result<Self,String>{
        let mut out=Self{size,pixels:Tiles::default()};
        for item in art.iter().filter(|a|a.plane==p.id){
            ctx.checkpoint()?;
            match &item.item{
                Item::Paste(paste)=>out.stamp(p,paste,preview,ctx)?,
                Item::Paint(trace)=>out.ink(doc,p,trace,preview,ctx)?,
            }
        }
        Ok(out)
    }
    fn stamp(&mut self,p:&Plane,t:&Paste,preview:bool,ctx:&Context)->Result<(),String>{
        let opacity=word(t.opacity.clamp(0.,1.)*MAX);
        if opacity==0{return Ok(())}
        if !t.angle.is_finite()||t.extent.x<=0.||t.extent.y<=0.||!t.center.finite(){return Err("贴图比例或位置无效".into())}
        let [w,h]=self.size;
        let mut src=t.texture.reader(preview)?;
        let [a,b,c]=[CORNERS[0],CORNERS[1],CORNERS[3]].map(|v|t.local(p,v));
        let step=(b-a)*(1./w as f64);
        let down=(c-a)*(1./h as f64);
        let mut start=a+(step+down)*0.5;
        for y in 0..h{
            if y%8==0{ctx.checkpoint()?}
            let mut at=start;start=start+down;
            let mut x=0;
            while x<w{
                let n=tiles::span(x,w);
                let mut pending=[None;SIDE];
                for i in 0..n{
                    let q=at;at=at+step;
                    if !t.repeat&&!q.inside(){continue}
                    let local=if t.repeat{Point::new(q.x.rem_euclid(1.),q.y.rem_euclid(1.))}else{q.clamp()};
                    let fg=src.read(local,t.repeat);
                    if fg[3]==0{continue}
                    pending[i]=Some(fg);
                }
                if pending[..n].iter().any(Option::is_some){
                    let dst=self.pixels.row_mut(x,y,w);
                    for i in 0..n{if let Some(fg)=pending[i]{dst[i]=blend_at(dst[i],fg,opacity,Blend::Normal,x+i as u32,y);}}
                }
                x+=n as u32;
            }
        }
        Ok(())
    }
    fn ink(&mut self,doc:&Document,p:&Plane,t:&Trace,preview:bool,ctx:&Context)->Result<(),String>{
        if t.samples.is_empty(){return Ok(())}
        if t.samples.len()>300_000||!t.brush.size.is_finite(){return Err("透视笔迹过长或参数无效".into())}
        let [w,h]=self.size;
        let mut brush=t.brush.clone();
        let scale=((w as f64*h as f64)/(p.width*p.height)).sqrt()as f32;
        brush.size=(brush.size*scale).clamp(0.3,1600.);
        brush.stabilization=0.;brush.wetness=0.;brush.symmetry=Symmetry::None;
        let opacity=word(brush.opacity as f64*MAX);
        brush.opacity=1.;
        let radius=brush.size as f64*0.5;
        let mut ink=Self{pixels:Tiles::default(),size:self.size};
        let mut pen=Stroke::new(brush,Tool::Brush,t.color,t.seed);
        let mut scratch=vec![];
        let scale=|mut sample:InkPoint|{sample.x*=w as f32;sample.y*=h as f32;sample};
        for &sample in t.samples.iter(){
            ctx.checkpoint()?;
            if !sample.x.is_finite()||!sample.y.is_finite()||sample.x.abs()>32.||sample.y.abs()>32.{return Err("透视笔迹超出平面范围".into())}
            pen.push_into(scale(sample),&mut ink,&mut scratch);
            scratch.clear();
        }
        pen.finish_at(scale(t.up),&mut ink);
        if let Ink::Clone{texture,offset}=&t.ink{
            let mut source=texture.reader(preview)?;
            let keys=ink.pixels.iter().map(|(key,_)|key).collect::<Vec<_>>();
            for [i,j] in keys{
                ctx.checkpoint()?;
                for y in j*EDGE..((j+1)*EDGE).min(h){
                    for (k,col) in ink.pixels.row_mut(i*EDGE,y,w).iter_mut().enumerate(){
                        if col[3]==0{continue}
                        let q=uv(i*EDGE+k as u32,y,self.size)+*offset;
                        if !q.inside(){*col=CLEAR;continue}
                        let mut v=source.read(q,false);
                        v[3]=mul(v[3],col[3]);*col=v;
                    }
                }
            }
        }
        let erase=matches!(t.ink,Ink::Erase);
        let heal=if !erase&&t.healing!=Healing::Off{
            Some(Correction::estimate(doc,p,&ink,self,radius,ctx)?)
        }else{None};
        for ([i,j],tile) in ink.pixels.iter(){
            ctx.checkpoint()?;
            for y in j*EDGE..((j+1)*EDGE).min(h){
                let start=(y%EDGE)as usize*SIDE;
                let row=&tile.pixels()[start..start+tiles::span(i*EDGE,w)];
                if !row.iter().any(|c|c[3]!=0){continue}
                let dest=self.pixels.row_mut(i*EDGE,y,w);
                for (k,&color) in row.iter().enumerate(){
                    let x=i*EDGE+k as u32;
                    if color[3]==0||t.clip.is_some_and(|a|!a.inside(uv(x,y,self.size))){continue}
                    let bg=&mut dest[k];
                    if erase{
                        bg[3]=mul(bg[3],65535-mul(color[3],opacity));
                        if bg[3]==0{*bg=CLEAR}
                    }else{
                        let fg=heal.as_ref().map_or(color,|c|c.adjust(color,x,y,t.healing));
                        *bg=blend_at(*bg,fg,opacity,Blend::Normal,x,y);
                    }
                }
            }
        }
        Ok(())
    }
}
/// Local alpha-weighted residuals over a bounded grid. Neighbouring bins
/// overlap through a tent filter, avoiding hard borders on repaired strokes.
struct Correction{cell:u32,nx:usize,ny:usize,data:Vec<[f64;4]>}
impl Correction{
    fn estimate(doc:&Document,p:&Plane,ink:&Atlas,base:&Atlas,radius:f64,ctx:&Context)->Result<Self,String>{
        let [w,h]=ink.size;
        let cell=(radius*0.5).max((w as f64*h as f64/90_000.).sqrt()).ceil().max(2.)as u32;
        let [nx,ny]=[w,h].map(|n|n.div_ceil(cell)as usize);
        let mut data=vec![[0.;4];nx*ny];
        let map=p.transform()?;
        let r=Reference::from_doc(doc,doc.active,false,Range::All,false)?;
        let mut sampler=Sampler::new(r,Map::default(),true)?;
        for ([i,j],tile) in ink.pixels.iter(){
            ctx.checkpoint()?;
            for y in j*EDGE..((j+1)*EDGE).min(h){
                let from=(y%EDGE)as usize*SIDE;
                let row=&tile.pixels()[from..from+tiles::span(i*EDGE,w)];
                for (k,fg) in row.iter().enumerate(){
                    if fg[3]==0{continue}
                    let x=i*EDGE+k as u32;
                    let Some(q)=map.map(uv(x,y,ink.size))else{continue};
                    let bg=blend_at(sampler.get(q.x-0.5,q.y-0.5),base.pixels.pixel(x,y),65535,Blend::Normal,x,y);
                    let weight=fg[3]as f64*bg[3]as f64;
                    let v=&mut data[(y/cell)as usize*nx+(x/cell)as usize];
                    for c in 0..3{v[c]+=(bg[c]as f64-fg[c]as f64)*weight}
                    v[3]+=weight;
                }
            }
        }
        Ok(Self{cell,nx,ny,data})
    }
    fn adjust(&self,mut color:Color,x:u32,y:u32,kind:Healing)->Color{
        let [u,v]=[x,y].map(|n|(n as f64+0.5)/self.cell as f64);
        let mut sum=[0f64;4];
        for j in (v as usize).saturating_sub(2)..(v as usize+3).min(self.ny){
            let sy=(2.-(v-j as f64-0.5).abs()).max(0.);
            for i in (u as usize).saturating_sub(2)..(u as usize+3).min(self.nx){
                let sx=(2.-(u-i as f64-0.5).abs()).max(0.);
                let d=self.data[j*self.nx+i];
                for k in 0..4{sum[k]+=d[k]*sx*sy;}
            }
        }
        if sum[3]>0.{
            let l=0.299*sum[0]+0.587*sum[1]+0.114*sum[2];
            for k in 0..3{
                let delta=if kind==Healing::Full{sum[k]}else{l};
                color[k]=word(color[k]as f64+delta/sum[3]);
            }
        }
        color
    }
}
