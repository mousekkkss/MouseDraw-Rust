//! Tool parameters live in image coordinates. All pointer changes start at
//! the pre-drag state, so coalesced input cannot accumulate rounding drift.
use super::*;
use tx::{Matrix,Mesh,Pin,Quad,Pt,Bounds,rectangle,add,sub,scale,mix,center};
pub(super) const HANDLES:[Pt;8]=[[0.,0.],[0.5,0.],[1.,0.],[1.,0.5],[1.,1.],[0.5,1.],[0.,1.],[0.,0.5]];
pub(super) fn pt(p:Pos2)->Pt{[p.x as f64,p.y as f64]}
pub(super) fn pos([x,y]:Pt)->Pos2{pos2(x as f32,y as f32)}
pub(super) fn axis(p:Pt,angle:f64)->Pt{Matrix::rotation(angle).map(p)}
pub(super) fn len([x,y]:Pt)->f64{x.hypot(y)}
pub(super) fn angle([x,y]:Pt)->f64{y.atan2(x)}
pub(super) fn unit([x,y]:Pt,[l,t,r,b]:Bounds)->Pt{[(x-l)/(r-l),(y-t)/(b-t)]}
pub(super) fn local([u,v]:Pt,[l,t,r,b]:Bounds)->Pt{[l+u*(r-l),t+v*(b-t)]}
pub(super) fn nearest(q:impl IntoIterator<Item=Pt>,p:Pt,dist:f64)->Option<usize>{
    q.into_iter().enumerate().map(|(i,a)|(i,len(sub(p,a))))
        .filter(|(_,d)|*d<=dist).min_by(|a,b|a.1.total_cmp(&b.1)).map(|(i,_)|i)
}
fn rounded(v:f64,step:f64)->f64{(v/step).round()*step}

#[derive(Debug,Clone,Copy,PartialEq,Serialize,Deserialize)]
pub struct Affine{pub shift:Pt,pub size:Pt,pub turn:f64,pub shear:f64,pub pivot:Pt}
impl Default for Affine{
    fn default()->Self{Self{shift:[0.;2],size:[1.;2],turn:0.,shear:0.,pivot:[0.5;2]}}
}
impl Affine{
    pub fn matrix(self,b:Bounds)->Matrix{
        let shear=Matrix([1.,self.shear.to_radians().tan(),0.,0.,1.,0.,0.,0.,1.]);
        Matrix::scale(self.size).then(shear).then(Matrix::rotation(self.turn.to_radians()))
            .about(local(self.pivot,b)).then(Matrix::translation(self.shift))
    }
    pub fn normalize(&mut self){
        self.shift=self.shift.map(|x|x.clamp(-262144.,262144.));
        self.turn%=360.;
        self.shear=self.shear.clamp(-89.5,89.5);
        self.size=self.size.map(|x|x.signum()*x.abs().clamp(0.0001,320.));
    }
    fn anchor(&mut self,b:Bounds,p:Pt,world:Pt){
        self.normalize();
        self.shift=add(self.shift,sub(world,self.matrix(b).map(p)));
    }
    pub fn pivot_to(&mut self,b:Bounds,p:Pt){
        let at=local(p,b);
        let old=self.matrix(b).map(at);
        self.pivot=p;
        self.anchor(b,at,old);
    }
    pub fn turn_about(&mut self,b:Bounds,radians:f64,anchor:Pt){
        let world=self.matrix(b).map(anchor);
        self.turn+=radians.to_degrees();
        self.anchor(b,anchor,world);
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Mode{Free,Corner,Distort,Grid,Puppet,Planes}
impl Mode{
    pub const MODES:[Self;6]=[Self::Free,Self::Corner,Self::Distort,Self::Grid,Self::Puppet,Self::Planes];
    pub fn code(self)->u16{match self{Self::Free=>45,Self::Corner=>47,Self::Distort=>48,Self::Grid=>49,Self::Puppet=>50,Self::Planes=>51}}
    pub fn from_code(id:u16)->Self{Self::MODES.into_iter().find(|m|m.code()==id).unwrap_or(Self::Free)}
    pub fn title(self)->&'static str{match self{
        Self::Free=>"自由变换",Self::Corner=>"四角透视",Self::Distort=>"扭曲",
        Self::Grid=>"网格变形",Self::Puppet=>"操控变形",Self::Planes=>"透视变形",
    }}
}
// Only the last composed coordinate field is kept by a frame. An input
// gesture and its local undo entries share it without retaining pixel copies.
#[derive(Clone,Debug)]
struct Prior(std::sync::Arc<Mesh>);
impl PartialEq for Prior{
    fn eq(&self,other:&Self)->bool{
        std::sync::Arc::ptr_eq(&self.0,&other.0)||self.0==other.0
    }
}
#[derive(Clone,Debug,PartialEq)]
pub struct Frame{
    pub mode:Mode,pub rect:Bounds,pub affine:Affine,pub corners:Quad,
    pub grid:Mesh,pub pins:Vec<Pin>,pub stiffness:f64,pub smooth:bool,
    // Coordinates before applying the moving least-squares displacement.
    // The similarity solver itself cannot represent a reflection.
    pub basis:Matrix,
    prior:Option<Prior>,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Handle{Translate,Scale(usize),Rotate,Pivot,Corner(usize),Edge(usize),Node(usize),Pin(usize)}
#[derive(Clone,Copy,Default)]
pub struct Modifiers{
    pub lock:bool,pub center:bool,pub constrain:bool,pub skew:bool,pub show_pivot:bool,
    pub compact:bool,
}
impl Frame{
    pub fn new(mode:Mode,rect:Bounds)->Self{
        let steps=if mode==Mode::Planes{2}else{3};
        Self{mode,rect,affine:Default::default(),corners:rectangle(rect),
            grid:Mesh::uniform(rect,steps,steps).expect("valid grid"),pins:vec![],stiffness:0.5,smooth:true,basis:Matrix::IDENTITY,prior:None}
    }
    pub fn modified(&self)->bool{
        self.carried()||self.local_modified()
    }
    pub fn carried(&self)->bool{self.prior.is_some()}
    pub fn source_rect(&self)->Bounds{
        let Some(Prior(g))=&self.prior else{return self.rect;};
        let [l,t]=g.source[0];
        let [r,b]=g.source[g.source.len()-1];
        [l,t,r,b]
    }
    fn local_modified(&self)->bool{
        match self.mode{
            Mode::Free=>self.quad().into_iter().zip(rectangle(self.rect)).any(|(a,b)|len(sub(a,b))>1e-7),
            Mode::Corner|Mode::Distort=>self.corners!=rectangle(self.rect),
            Mode::Grid|Mode::Planes=>self.grid.destination!=self.grid.source,
            Mode::Puppet=>self.basis!=Matrix::IDENTITY||self.pins.iter().any(|v|v.target!=v.origin),
        }
    }
    pub fn quad(&self)->Quad{
        match self.mode{
            Mode::Free=>rectangle(self.rect).map(|p|self.affine.matrix(self.rect).map(p)),
            Mode::Corner|Mode::Distort=>self.corners,
            Mode::Puppet=>rectangle(self.rect).map(|p|tx::deform(self.basis.map(p),&self.pins,self.stiffness)),
            Mode::Grid|Mode::Planes=>{
                let g=&self.grid;let n=g.source.len()-1;[0,g.columns,n,n-g.columns].map(|i|g.destination[i])
            }
        }
    }
    /// A mode switch must not silently replace an interior warp by its
    /// four corners. Keep affine shapes on the exact matrix path so that
    /// switching controls alone does not force editable content to rasterize.
    pub fn switch_creative(&mut self,mode:Mode)->Result<()>{
        if self.mode==mode{return Ok(());}
        if !self.local_modified(){
            let prior=self.prior.clone();
            *self=Self::new(mode,self.rect);
            self.prior=prior;
            return Ok(());
        }
        if !self.carried()&&self.affine_outline(){
            self.switch(mode);
            return Ok(());
        }
        let grid=self.mesh()?;
        if !grid.destination.iter().copied().all(tx::valid){
            return Err("变形范围超出限制，请先调整控制点".into());
        }
        let rect=tx::bbox(grid.destination.iter().copied());
        if !tx::convex(rectangle(rect)){
            return Err("变形已折叠，请先调整控制点".into());
        }
        *self=Self::new(mode,rect);
        self.prior=Some(Prior(std::sync::Arc::new(grid)));
        Ok(())
    }
    fn affine_outline(&self)->bool{
        if self.mode==Mode::Free{return true;}
        let q=self.quad();
        if !tx::convex(q)||len(sub(add(q[0],q[2]),add(q[1],q[3])))>1e-7{return false;}
        match self.mode{
            Mode::Puppet=>self.pins.len()<=2,
            Mode::Grid|Mode::Planes=>self.grid.source.iter().zip(&self.grid.destination)
                .all(|(&p,&v)|len(sub(tx::bilinear(q,unit(p,self.rect)),v))<=1e-7),
            _=>true,
        }
    }
    pub fn switch(&mut self,mode:Mode){
        if mode==self.mode{return;}
        let q=self.quad();
        let previous=self.mode;
        self.mode=mode;
        self.corners=q;
        if mode==Mode::Free&&previous!=Mode::Free{
            // Preserve a parallelogram exactly. For a projective outline,
            // decompose its first two axes around the current frame centre.
            let [x,y,r,b]=self.rect;
            let a=scale(sub(q[1],q[0]),1./(r-x));
            let v=scale(sub(q[3],q[0]),1./(b-y));
            let t=angle(a);
            let [u,h]=axis(v,-t);
            let mut f=Affine{size:[len(a),h],shear:(u/h).atan().to_degrees(),turn:t.to_degrees(),..Default::default()};
            if h.abs()<1e-7{f.shear=0.;}
            f.anchor(self.rect,center(self.rect),tx::bilinear(q,[0.5;2]));
            self.affine=f;
        }else if matches!(mode,Mode::Grid|Mode::Planes){
            let steps=if mode==Mode::Planes{2}else{3};
            if let Ok(g)=Mesh::distort(self.rect,q,steps){self.grid=g;}
        }else if mode==Mode::Puppet{
            self.basis=if q==rectangle(self.rect){Matrix::IDENTITY}
                else{Matrix::projection(rectangle(self.rect),q).unwrap_or_default()};
            self.pins.clear();
        }
    }
    /// Interpolate a coarse draggable control lattice with cubic Hermite
    /// curves. Linear extrapolation at the boundary preserves a straight grid.
    fn grid_point(&self,uv:Pt)->Pt{
        let g=&self.grid;
        let x=(uv[0]*g.columns as f64).clamp(0.,g.columns as f64);
        let y=(uv[1]*g.rows as f64).clamp(0.,g.rows as f64);
        let ix=(x as usize).min(g.columns-1);
        let iy=(y as usize).min(g.rows-1);
        let at=|x:usize,y:usize|g.destination[y*(g.columns+1)+x];
        let u=x-ix as f64;let v=y-iy as f64;
        if self.mode==Mode::Planes||!self.smooth{
            let q=[at(ix,iy),at(ix+1,iy),at(ix+1,iy+1),at(ix,iy+1)];
            return tx::bilinear(q,[u,v]);
        }
        fn spline(i:usize,n:usize,t:f64,at:impl Fn(usize)->Pt)->Pt{
            let a=at(i);let b=at(i+1);let d=sub(b,a);
            let m=if i==0{d}else{scale(sub(b,at(i-1)),0.5)};
            let v=if i+1>=n{d}else{scale(sub(at(i+2),a),0.5)};
            let t2=t*t;
            let t3=t*t2;
            add(mix(a,b,3.*t2-2.*t3),add(scale(m,t3-2.*t2+t),scale(v,t3-t2)))
        }
        spline(iy,g.rows,v,|j|spline(ix,g.columns,u,|i|at(i,j)))
    }
    pub fn change_grid(&mut self,cols:usize,rows:usize){
        let Ok(mut grid)=Mesh::uniform(self.rect,cols,rows)else{return;};
        for p in &mut grid.destination{*p=self.grid_point(unit(*p,self.rect));}
        self.grid=grid;
    }
    /// Compose on the original uniform source lattice. The temporary
    /// handles use the previous output bounds, while preview, commit and
    /// action capture all address the same unmodified source pixels.
    pub fn mesh(&self)->Result<Mesh>{
        let Some(Prior(previous))=&self.prior else{return self.control_mesh();};
        let mut out=previous.as_ref().clone();
        if !self.local_modified(){return Ok(out);}
        let dest=&mut out.destination;
        match self.mode{
            Mode::Free|Mode::Corner=>{
                let m=if self.mode==Mode::Free{self.affine.matrix(self.rect)}
                    else{Matrix::projection(rectangle(self.rect),self.corners)?};
                for p in dest{*p=m.map(*p);}
            }
            Mode::Grid=>for p in dest{*p=self.grid_point(unit(*p,self.rect));},
            Mode::Puppet=>for p in dest{*p=tx::deform(self.basis.map(*p),&self.pins,self.stiffness);},
            Mode::Distort=>for p in dest{*p=tx::bilinear(self.corners,unit(*p,self.rect));},
            Mode::Planes=>{
                let local=self.control_field()?;
                for p in dest{*p=local.map_point(*p);}
            }
        }
        Ok(out)
    }
    pub(super) fn control_mesh(&self)->Result<Mesh>{
        let q=self.quad();
        match self.mode{
            Mode::Free=>Mesh::distort(self.rect,q,1),
            Mode::Corner=>{
                let matrix=Matrix::projection(rectangle(self.rect),q)?;
                let mut g=Mesh::uniform(self.rect,32,32)?;
                for p in &mut g.destination{*p=matrix.map(*p);}
                Ok(g)
            }
            Mode::Distort=>Mesh::distort(self.rect,q,32),
            Mode::Puppet if self.basis!=Matrix::IDENTITY=>{
                let mut g=Mesh::uniform(self.rect,32,32)?;
                for p in &mut g.destination{*p=tx::deform(self.basis.map(*p),&self.pins,self.stiffness);}
                Ok(g)
            }
            Mode::Puppet if self.pins.is_empty()=>Mesh::uniform(self.rect,1,1),
            Mode::Puppet=>Mesh::puppetry(self.rect,&self.pins,32,self.stiffness),
            Mode::Grid|Mode::Planes=>{
                let g=&self.grid;
                let div=(36/g.columns.max(g.rows)).clamp(3,16);
                let mut out=Mesh::uniform(self.rect,g.columns*div,g.rows*div)?;
                if self.mode==Mode::Planes{
                    // Share edge samples between adjacent perspective planes.
                    // Projective interior is relaxed onto a common seam.
                    for indices in g.cells(){
                        let src=indices.map(|i|g.source[i]);let dst=indices.map(|i|g.destination[i]);
                        let matrix=Matrix::projection(src,dst)?;
                        let [a,b,c,d]=src;
                        let x0=(indices[0]%(g.columns+1))*div;let y0=(indices[0]/(g.columns+1))*div;
                        for j in 0..=div{for i in 0..=div{
                            let uv=[i as f64/div as f64,j as f64/div as f64];
                            let p=tx::bilinear([a,b,c,d],uv);
                            let delta=|u,v|sub(tx::bilinear(dst,[u,v]),matrix.map(tx::bilinear(src,[u,v])));
                            let [u,v]=uv;
                            let horizontal=mix(delta(u,0.),delta(u,1.),v);
                            let vertical=mix(delta(0.,v),delta(1.,v),u);
                            let k=(y0+j)*(out.columns+1)+x0+i;
                            out.destination[k]=add(matrix.map(p),add(horizontal,vertical));
                        }}
                    }
                }else{
                    for p in &mut out.destination{*p=self.grid_point(unit(*p,self.rect));}
                }
                Ok(out)
            }
        }
    }
    pub fn field(&self)->Result<tx::Field>{
        if self.carried(){return tx::Field::mesh(&self.mesh()?);}
        self.control_field()
    }
    fn control_field(&self)->Result<tx::Field>{
        match self.mode{
            Mode::Free=>tx::Field::mapped(self.rect,self.affine.matrix(self.rect)),
            Mode::Corner=>tx::Field::projection(rectangle(self.rect),self.corners),
            _=>tx::Field::mesh(&self.control_mesh()?),
        }
    }
    pub fn hit(&mut self,p:Pt,radius:f64,mods:Modifiers)->Handle{
        match self.mode{
            Mode::Free=>{
                let b=self.rect;let m=self.affine.matrix(b);
                if mods.show_pivot&&len(sub(p,m.map(local(self.affine.pivot,b))))<=radius{return Handle::Pivot;}
                if mods.compact{
                    if let Some(i)=nearest(self.quad(),p,radius){return Handle::Scale(2*i);}
                }else if let Some(i)=nearest(HANDLES.map(|uv|m.map(local(uv,b))),p,radius){return Handle::Scale(i);}
                if let Ok(inv)=m.inverse(){
                    let [x,y]=unit(inv.map(p),b);
                    if (0.0..=1.0).contains(&x)&&(0.0..=1.0).contains(&y){return Handle::Translate;}
                }
                Handle::Rotate
            }
            Mode::Puppet=>{
                if let Some(i)=nearest(self.pins.iter().map(|v|v.target),p,radius){return Handle::Pin(i);}
                if self.pins.len()>=256||mods.compact&&mods.lock{return Handle::Translate;}
                let q=self.control_field().ok().and_then(|f|f.source_at(p)).map_or(p,|at|self.basis.map(at));
                self.pins.push(Pin{origin:q,target:p});
                Handle::Pin(self.pins.len()-1)
            }
            Mode::Grid|Mode::Planes=>nearest(self.grid.destination.iter().copied(),p,radius).map_or(Handle::Translate,Handle::Node),
            Mode::Distort if mods.compact=>{
                let q=self.corners;
                let points=HANDLES.map(|uv|tx::bilinear(q,uv));
                nearest(points,p,radius).map_or(Handle::Translate,|i|{
                    if i%2==0{Handle::Corner(i/2)}else{Handle::Edge(i/2)}
                })
            }
            _=>nearest(self.corners,p,radius).map_or(Handle::Translate,Handle::Corner),
        }
    }
    pub fn translate(&mut self,offset:Pt){
        match self.mode{
            Mode::Free=>self.affine.shift=add(self.affine.shift,offset),
            Mode::Puppet=>{
                if self.pins.is_empty(){
                    self.basis=self.basis.then(Matrix::translation(offset));
                    return;
                }
                for p in &mut self.pins{p.target=add(p.target,offset);}
            }
            Mode::Grid|Mode::Planes=>for p in &mut self.grid.destination{*p=add(*p,offset);},
            Mode::Corner|Mode::Distort=>self.corners=self.corners.map(|p|add(p,offset)),
        }
    }
    pub fn drag(&self,handle:Handle,from:Pt,to:Pt,mods:Modifiers)->Self{
        let mut next=self.clone();
        let mut delta=sub(to,from);
        let b=self.rect;
        let m=self.affine.matrix(b);
        if mods.constrain&&!matches!(handle,Handle::Rotate|Handle::Scale(_)|Handle::Pivot){
            let a=rounded(angle(delta),std::f64::consts::FRAC_PI_4);
            delta=axis([len(delta),0.],a);
        }
        let f=&mut next.affine;
        match handle{
            Handle::Translate=>next.translate(delta),
            Handle::Rotate=>{
                let pivot=local(f.pivot,b);let at=m.map(pivot);
                let d=angle(sub(to,at))-angle(sub(from,at));
                f.turn_about(b,d,pivot);
                if mods.constrain{f.turn=rounded(f.turn,15.);}
            }
            Handle::Pivot=>{
                if let Ok(inv)=m.inverse(){
                    let at=add(m.map(local(f.pivot,b)),delta);
                    let uv=unit(inv.map(at),b).map(|v|{
                        let s=rounded(v,0.5);
                        if (s-v).abs()<0.04{s}else{v.clamp(-16.,16.)}
                    });
                    f.pivot_to(b,uv);
                }
            }
            Handle::Scale(i)=>{
                let Ok(inv)=m.inverse()else{return self.clone();};
                let uv=HANDLES[i];
                let anchor=if mods.center{local(f.pivot,b)}else{local(uv.map(|x|1.-x),b)};
                let fixed=m.map(anchor);
                let q=local(uv,b);
                let dest=add(m.map(q),delta);
                let reference=sub(q,anchor);
                let displacement=sub(inv.map(dest),anchor);
                let mut factors=[1.;2];
                for n in 0..2{
                    if uv[n]!=0.5&&reference[n].abs()>1e-8{factors[n]=displacement[n]/reference[n];}
                }
                if mods.skew&&i%2==1{
                    if i==1||i==5{
                        let v=axis(sub(dest,fixed),-f.turn.to_radians());
                        f.shear=(v[0]/v[1]).atan().to_degrees();
                        if !f.shear.is_finite(){return self.clone();}
                    }else{
                        let line=sub(dest,fixed);
                        let initial=sub(m.map(q),fixed);
                        f.turn+=(angle(line)-angle(initial)).to_degrees();
                        factors[0]=len(line)/len(initial).max(1e-7);
                    }
                }else if mods.lock ^ mods.constrain{
                    let i=usize::from((factors[1]-1.).abs()>(factors[0]-1.).abs());
                    factors[1-i]=factors[1-i].signum()*factors[i].abs();
                }
                for (a,v) in f.size.iter_mut().zip(factors){*a*=v;}
                f.anchor(b,anchor,fixed);
            }
            Handle::Corner(i)=>{
                next.corners[i]=add(self.corners[i],delta);
                if mods.center{next.corners[(i+2)%4]=sub(self.corners[(i+2)%4],delta);}
                if !tx::convex(next.corners){return self.clone();}
            }
            Handle::Edge(i)=>{
                for k in [i,(i+1)%4]{
                    next.corners[k]=add(self.corners[k],delta);
                    if mods.center{next.corners[(k+2)%4]=sub(self.corners[(k+2)%4],delta);}
                }
                if !tx::convex(next.corners){return self.clone();}
            }
            Handle::Node(i)=>{
                let g=&mut next.grid;
                let stride=g.columns+1;
                let [x,y]=[i%stride,i/stride];
                for (k,p) in g.destination.iter_mut().enumerate(){
                    if k==i{*p=add(*p,delta);}
                    else if mods.center{
                        if k%stride==x{p[0]+=delta[0];}
                        if k/stride==y{p[1]+=delta[1];}
                    }
                }
                if self.mode==Mode::Planes&&g.cells().any(|cell|!tx::convex(cell.map(|k|g.destination[k]))){return self.clone();}
            }
            Handle::Pin(i)=>next.pins[i].target=add(self.pins[i].target,delta),
        }
        next
    }
}
