use super::*;

#[derive(Clone,Copy,Default,PartialEq,Eq,Debug)]
pub enum Tool{#[default] Warp,Rebuild,Smooth,Cw,Ccw,Pucker,Bloat,Left,Right,Freeze,Thaw,Hand,Zoom}
impl Tool{
    pub fn name(self)->&'static str{
        match self{
            Self::Warp=>"向前变形",Self::Rebuild=>"重建",Self::Smooth=>"平滑",Self::Cw=>"顺时针旋转",
            Self::Ccw=>"逆时针旋转",Self::Pucker=>"收缩",Self::Bloat=>"膨胀",Self::Left=>"向左推",
            Self::Right=>"向右推",Self::Freeze=>"冻结蒙版",Self::Thaw=>"解冻蒙版",Self::Hand=>"抓手",Self::Zoom=>"缩放",
        }
    }
    pub fn steady(self)->bool{matches!(self,Self::Cw|Self::Ccw|Self::Smooth|Self::Rebuild|Self::Bloat|Self::Pucker)}
    pub fn mask(self)->bool{matches!(self,Self::Freeze|Self::Thaw)}
    fn reverse(self)->Self{
        match self{
            Self::Cw=>Self::Ccw,Self::Ccw=>Self::Cw,Self::Freeze=>Self::Thaw,Self::Thaw=>Self::Freeze,
            Self::Pucker=>Self::Bloat,Self::Bloat=>Self::Pucker,Self::Left=>Self::Right,Self::Right=>Self::Left,
            Self::Smooth=>Self::Rebuild,v=>v,
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Brush{
    pub size:f32,pub strength:f32,pub density:f32,pub rate:f32,
    pub pressure:bool,pub pressure_size:bool,pub pin:bool,pub mirror:[bool;2],
}
impl Default for Brush{
    fn default()->Self{
        Self{size:170.,strength:0.76,density:0.45,rate:0.52,pressure:true,pressure_size:false,pin:false,mirror:[false;2]}
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Point{pub xy:[f32;2],pub pressure:f32}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Motion{
    pub from:Point,pub to:Point,pub seconds:f32,pub reverse:bool,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum MaskOp{All,Clear,Invert,Replace,Add,Subtract,Intersect}
#[derive(Clone)]
pub enum Operation{
    Brush(Tool,Brush,Vec<Motion>,Option<Mask>),
    Mask(MaskOp,Option<Mask>),
    Rebuild(f32,Option<Mask>),
    Smooth(f32,Option<Mask>),
    Load(Grid),
    Clear,
}
struct Stroke<'a>{
    brush:Brush,scope:Option<&'a Mask>,size:Coord,scratch:Vec<Node>,ctx:&'a Context,
}
fn active(n:Node,scope:Option<&Mask>,pt:[f64;2],size:Coord)->f64{
    if let Some(mask)=scope{
        let [x,y]=[0,1].map(|k|((pt[k]*size[k]as f64).round()as u32).min(size[k]-1));
        if mask.value(x,y)==0{return 0.}
    }
    1.-n.frozen as f64/255.
}
fn ease(t:f64)->f64{let u=t.clamp(0.,1.);u*u*(3.-2.*u)}
impl Grid{
    fn relax(&self,x:usize,y:usize,reach:usize)->[f64;2]{
        let mut sum=[0.;2];
        let l=x.saturating_sub(reach);let r=(x+reach).min(self.cols-1);
        let t=y.saturating_sub(reach);let b=(y+reach).min(self.rows-1);
        for (i,j,w)in [(l,y,2.),(r,y,2.),(x,t,2.),(x,b,2.),(l,t,1.),(r,t,1.),(l,b,1.),(r,b,1.)]{
            let p=self.node(i,j);
            for k in 0..2{sum[k]+=p.uv[k]as f64*w;}
        }
        sum.map(|v|v/12.)
    }
    fn spacing(&self,size:Coord)->[f64;2]{[size[0]as f64/(self.cols-1)as f64,size[1]as f64/(self.rows-1)as f64]}
    pub fn radius(&self,size:Coord,brush:Brush,pressure:f32)->f64{
        let [x,y]=self.spacing(size);
        let radius=brush.size.clamp(1.,4096.)as f64*0.5;
        let f=if brush.pressure_size{0.23+0.77*pressure.clamp(0.,1.)as f64}else{1.};
        (radius*f).max(x.max(y)*1.55)
    }
    pub fn apply(&mut self,size:Coord,operation:Operation,ctx:&Context)->Result<(),String>{
        if size.contains(&0){return Err(INVALID.into())}
        ctx.checkpoint()?;
        match operation{
            Operation::Brush(tool,brush,events,scope)=>{
                if [brush.size,brush.density,brush.strength,brush.rate].iter().any(|v|!v.is_finite()){
                    return Err("液化画笔参数无效".into())
                }
                if matches!(tool,Tool::Hand|Tool::Zoom){return Ok(())}
                let mut stroke=Stroke{brush,scope:scope.as_ref(),size,scratch:Vec::new(),ctx};
                for event in events{self.move_brush(&mut stroke,tool,event)?;}
            }
            Operation::Mask(op,source)=>{
                if !matches!(op,MaskOp::Clear|MaskOp::Invert|MaskOp::All)&&source.is_none(){return Err("请先选择蒙版来源".into())}
                for y in 0..self.rows{
                    ctx.checkpoint()?;
                    for x in 0..self.cols{
                        let mut p=self.node(x,y);
                        let src=source.as_ref().map_or(0,|v|{
                            let pt=self.normalized(x,y);
                            let [u,z]=[0,1].map(|k|((pt[k]*size[k]as f64).round()as u32).min(size[k]-1));
                            ((v.value(u,z)as u32+128)/257)as u8
                        });
                        p.frozen=match op{
                            MaskOp::All=>255,MaskOp::Clear=>0,MaskOp::Invert=>!p.frozen,
                            MaskOp::Replace=>src,MaskOp::Add=>p.frozen.max(src),MaskOp::Subtract=>p.frozen.saturating_sub(src),
                            MaskOp::Intersect=>p.frozen.min(src),
                        };
                        self.set(x,y,p);
                    }
                }
            }
            Operation::Load(grid)=>*self=self.fit(&grid,ctx)?,
            Operation::Clear=>self.adjust(size,1.,None,None,true,ctx)?,
            Operation::Rebuild(amount,scope)=>self.adjust(size,amount,scope.as_ref(),None,false,ctx)?,
            Operation::Smooth(amount,scope)=>{
                for radius in [4,2,1]{self.adjust(size,amount,scope.as_ref(),Some(radius),false,ctx)?;}
            }
        }
        ctx.checkpoint()
    }
    fn adjust(&mut self,size:Coord,amount:f32,scope:Option<&Mask>,radius:Option<usize>,reset:bool,ctx:&Context)->Result<(),String>{
        if !amount.is_finite(){return Err(INVALID.into())}
        let original=self.clone();
        for y in 0..self.rows{
            ctx.checkpoint()?;
            for x in 0..self.cols{
                let mut p=original.node(x,y);
                let gain=if reset{1.}else{active(p,scope,self.normalized(x,y),size)*amount.clamp(0.,1.)as f64};
                if gain==0.{continue}
                let target=radius.map_or([0.;2],|r|original.relax(x,y,r));
                for (u,t) in p.uv.iter_mut().zip(target){*u=(*u as f64*(1.-gain)+t*gain)as f32;}
                self.set(x,y,p);
            }
        }
        Ok(())
    }
    fn move_brush(&mut self,s:&mut Stroke<'_>,tool:Tool,motion:Motion)->Result<(),String>{
        let from=motion.from;let to=motion.to;
        if [from.xy[0],from.xy[1],to.xy[0],to.xy[1],from.pressure,to.pressure,motion.seconds].iter().any(|v|!v.is_finite()||v.abs()>1e7){return Err(INVALID.into())}
        let b=s.brush;
        let action=if motion.reverse{tool.reverse()}else{tool};
        let pitch=self.radius(s.size,b,to.pressure)*((1.-b.density.clamp(0.,1.)as f64*0.96)*0.49).clamp(0.024,0.19);
        let delta=[0,1].map(|k|to.xy[k]as f64-from.xy[k]as f64);
        let count=((delta[0].hypot(delta[1])/pitch).ceil()as usize).clamp(1,240);
        let [dx,dy]=delta.map(|v|v/count as f64);
        let sign=if tool==Tool::Warp&&motion.reverse{-1.}else{1.};
        for j in 1..=count{
            let t=j as f64/count as f64;
            let pressure=(from.pressure+(to.pressure-from.pressure)*t as f32).clamp(0.,1.);
            let radius=self.radius(s.size,b,pressure);
            let power=b.strength.clamp(0.,1.)as f64*if b.pressure{pressure as f64}else{1.};
            let elapsed=(motion.seconds.max(0.)as f64/count as f64*b.rate.clamp(0.,1.)as f64+dx.hypot(dy)/radius*0.044).min(0.085);
            let center=[0,1].map(|k|from.xy[k]as f64+delta[k]*t);
            for x in 0..=usize::from(b.mirror[0]){for y in 0..=usize::from(b.mirror[1]){
                let flags=[x!=0,y!=0];
                let p=[0,1].map(|k|if flags[k]{s.size[k]as f64-center[k]}else{center[k]});
                let travel=[dx*sign*if x!=0{-1.}else{1.},dy*sign*if y!=0{-1.}else{1.}];
                self.dab(s,action,p,travel,radius,power,elapsed,x!=y)?;
            }}
        }
        Ok(())
    }
    fn dab(&mut self,s:&mut Stroke<'_>,tool:Tool,[cx,cy]:[f64;2],[mut dx,mut dy]:[f64;2],r:f64,gain:f64,dt:f64,mirror:bool)->Result<(),String>{
        if gain<=0.||(!tool.mask()&&!tool.steady()&&dx==0.&&dy==0.){return Ok(())}
        let [w,h]=s.size.map(f64::from);
        let [sx,sy]=self.spacing(s.size);
        let left=((cx-r)/sx).ceil()as usize;let top=((cy-r)/sy).ceil()as usize;
        let right=((((cx+r)/sx).floor()+1.)as usize).min(self.cols);
        let bottom=((((cy+r)/sy).floor()+1.)as usize).min(self.rows);
        if left>=right||top>=bottom{return Ok(())}
        let reflected=if mirror{-1.}else{1.};
        if matches!(tool,Tool::Left|Tool::Right){
            let sign=if tool==Tool::Left{-reflected}else{reflected};
            (dx,dy)=(-dy*sign,dx*sign);
        }
        let spin=dt*6.8*reflected*if tool==Tool::Cw{-1.}else{1.};
        let radial=dt*4.1*if tool==Tool::Bloat{-1.}else{1.};
        let strength=1.-(-dt*if tool==Tool::Smooth{42.}else{20.}).exp();
        let reach=((0.055*r/sx.max(sy)).round()as usize).max(1);
        let fade=1./(1.-s.brush.density.clamp(0.,1.)as f64*0.96);
        let area=(right-left)*(bottom-top);s.scratch.clear();
        if s.scratch.capacity()<area{s.scratch.reserve_exact(area);}
        for y in top..bottom{
            if (y-top)%16==0{s.ctx.checkpoint()?}
            let py=y as f64*sy;let ry=py-cy;
            for x in left..right{
                let px=x as f64*sx;let rx=px-cx;
                let mut p=self.node(x,y);
                let distance=rx*rx+ry*ry;
                if distance<r*r{
                    let weight=ease((1.-distance.sqrt()/r)*fade);
                    if tool.mask(){
                        let a=weight*(gain*1.45).min(1.);
                        let value=if tool==Tool::Freeze{255.}else{0.};
                        p.frozen=(p.frozen as f64*(1.-a)+value*a).round()as u8;
                    }else{
                        let mut amount=gain*weight*active(p,s.scope,[px/w,py/h],s.size);
                        if s.brush.pin{amount*=(px.min(py).min(w-px).min(h-py)/(0.16*r)).clamp(0.,1.);}
                        if amount>0.{
                            if matches!(tool,Tool::Rebuild|Tool::Smooth){
                                let dest=if tool==Tool::Smooth{self.relax(x,y,reach)}else{[0.;2]};
                                let mix=amount*strength;
                                for (a,b)in p.uv.iter_mut().zip(dest){*a=(*a as f64*(1.-mix)+b*mix)as f32;}
                            }else{
                                let (u,v)=match tool{
                                    Tool::Cw|Tool::Ccw=>{
                                        let (sn,cs)=(spin*amount).sin_cos();
                                        (cx+rx*cs-ry*sn,cy+rx*sn+ry*cs)
                                    }
                                    Tool::Pucker|Tool::Bloat=>{
                                        let f=(radial*amount).exp();(cx+rx*f,cy+ry*f)
                                    }
                                    _=>(px-dx*amount,py-dy*amount),
                                };
                                let [a,b,_]=self.sample([u/w,v/h]);
                                p.uv=[((u-px)/w+a).clamp(-2.,2.)as f32,((v-py)/h+b).clamp(-2.,2.)as f32];
                            }
                        }
                    }
                }
                s.scratch.push(p);
            }
        }
        for (row,items)in s.scratch.chunks_exact(right-left).enumerate(){
            for (offset,&node)in items.iter().enumerate(){self.set(left+offset,top+row,node);}
        }
        Ok(())
    }
}
