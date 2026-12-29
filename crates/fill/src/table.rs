//! A one-dimensional filter for gradients. Stops retain independent left
//! and right limits. Integrate straight RGB times opacity across an interval
//! to avoid invisible colours bleeding through transparent pixels.
use super::*;
type V=[f64;4];
const N:usize=65536;
#[derive(Clone,Copy)]
struct Node{pos:f64,value:V,integral:V}
struct Profile{
    sampler:Sampler,nodes:Vec<Node>,bins:Vec<u32>,edges:Vec<f64>,rough:bool,
}
fn product(a:V,b:V,t:f64)->V{
    let da=b[3]-a[3];
    let mean=a[3]+da*t*0.5;
    let slope=t*(a[3]*0.5+da*t/3.);
    let mut out=[0.;4];
    for i in 0..3{out[i]=a[i]*mean+(b[i]-a[i])*slope;}
    out[3]=mean;out
}
fn add(mut a:V,k:f64,b:V)->V{
    for i in 0..4{a[i]+=k*b[i];}
    a
}
impl Profile{
    fn build(model:&Ramp,w:&mut Work<'_>)->Result<Self>{
        let sampler=model.sampler()?;
        let ramp=sampler.ramp();
        let rough=ramp.style==Type::Noise&&ramp.noise.roughness>0.35;
        let mut nonlinear=ramp.style==Type::Noise||ramp.smoothness>0.||ramp.method!=Method::Classic;
        let mut positions=vec![(0.,false),(1.,false)];
        let mut edges=Vec::new();
        for stops in [
            ramp.colors.iter().map(|s|&s.stop).collect::<Vec<_>>(),
            ramp.opacity.iter().map(|s|&s.stop).collect::<Vec<_>>()
        ]{
            for (i,stop) in stops.iter().enumerate(){
                let t=stop.at;
                positions.push((t,false));
                nonlinear|=!stop.curve.is_empty();
                let Some(next)=stops.get(i+1)else{continue;};
                let dx=next.at-t;
                if dx<1./2048.{
                    edges.extend([t,next.at]);
                    if dx==0.&&t>0.{positions.push((t,true));}
                }
                if stop.mid!=0.5{positions.push((t+dx*stop.mid,false));}
                for p in &stop.curve{
                    let x=if p.x<0.5{p.x*2.*stop.mid}else{1.-2.*(1.-p.x)*(1.-stop.mid)};
                    positions.push((t+dx*x,false));
                }
            }
        }
        let extra=if nonlinear{N-1}else{0};
        w.reserve((positions.len()+extra)*100+(N+1)*4+192*1024)?;
        if nonlinear{positions.extend((1..N).map(|i|(i as f64/N as f64,false)));}
        positions.sort_unstable_by(|(a,la),(b,lb)|a.total_cmp(b).then_with(||lb.cmp(la)));
        positions.dedup();
        edges.sort_by(f64::total_cmp);
        edges.dedup();
        let mut nodes:Vec<Node>=Vec::with_capacity(positions.len());
        for (t,left) in positions{
            if nodes.len()%1024==0{w.checkpoint()?;}
            let value=sampler.sample(if left{t.next_down()}else{t});
            let integral=match nodes.last(){
                Some(n)=>add(n.integral,t-n.pos,product(n.value,value,1.)),
                None=>[0.;4],
            };
            nodes.push(Node{pos:t,value,integral});
        }
        let mut bins=Vec::new();
        if nodes.len()>12{
            bins.reserve_exact(N+1);
            let mut index=0;
            for i in 0..=N{
                let t=i as f64/N as f64;
                while index+2<nodes.len()&&nodes[index+1].pos<=t{index+=1;}
                bins.push(index as u32);
            }
        }
        Ok(Self{sampler,nodes,bins,edges,rough})
    }
    #[inline]
    fn range(&self,t:f64)->(Node,Node,f64){
        let mut index=if self.bins.is_empty(){0}else{self.bins[((t*N as f64)as usize).min(N)]as usize};
        while index+2<self.nodes.len()&&self.nodes[index+1].pos<=t{index+=1;}
        let a=self.nodes[index];let b=self.nodes[index+1];
        let k=if a.pos==b.pos{1.}else{(t-a.pos)/(b.pos-a.pos)};
        (a,b,k)
    }
    #[inline]
    fn at(&self,t:f64)->V{
        let (a,b,u)=self.range(t);
        if self.sampler.ramp().style==Type::Solid&&!self.bins.is_empty()&&(0..4).any(|c|{
            let (x,y)=(a.value[c],b.value[c]);
            (x-y).abs()>80./65535.||((x-y).abs()>0.8/65535.&&(x.min(y)<=0.||x.max(y)>=1.))
        }){
            return self.sampler.sample(t);
        }
        std::array::from_fn(|c|a.value[c]+(b.value[c]-a.value[c])*u)
    }
    fn integral(&self,t:f64,spread:Spread)->V{
        let last=*self.nodes.last().unwrap();
        let mut x=t;
        let mut periods=0.;
        let mut sign=1.;
        if !(0.0..1.0).contains(&x){
            match spread{
                Spread::Clamp=>{
                    let end=if x<0.{self.nodes[0]}else{last};
                    return add(end.integral,x-end.pos,product(end.value,end.value,0.))
                }
                Spread::Transparent=>return if x<0.{[0.;4]}else{last.integral},
                Spread::Repeat|Spread::Reflect=>{
                    periods=x.floor();x-=periods;
                    if spread==Spread::Reflect&&periods.rem_euclid(2.)!=0.{sign=-1.;periods+=1.;x=1.-x;}
                }
            }
        }
        let (a,b,u)=self.range(x);
        let v=add(a.integral,x-a.pos,product(a.value,b.value,u));
        std::array::from_fn(|c|last.integral[c]*periods+v[c]*sign)
    }
    fn read(&self,t:f64,width:f64,spread:Spread)->V{
        let x=match spread{
            Spread::Repeat=>t.rem_euclid(1.).min(1.),
            Spread::Reflect=>1.-(1.-t.rem_euclid(2.)).abs(),
            Spread::Transparent|Spread::Clamp=>t.clamp(0.,1.),
        };
        let half=width*0.5;
        let boundary=matches!(spread,Spread::Transparent|Spread::Repeat)&&x.min(1.-x)<=half;
        let crosses=if self.edges.is_empty(){false}else{
            let j=self.edges.partition_point(|&p|p<x-half);
            self.edges.get(j).is_some_and(|&p|p<=x+half)
        };
        if spread==Spread::Transparent&&(t+half<=0.||t-half>=1.){return [0.;4];}
        if width>1e-10&&(self.rough||boundary||crosses||width>=0.5){
            let l=self.integral(t-half,spread);let r=self.integral(t+half,spread);
            let a=r[3]-l[3];
            if a>1e-15{
                return [(r[0]-l[0])/a,(r[1]-l[1])/a,(r[2]-l[2])/a,a/width];
            }
            if spread==Spread::Transparent&&(t<0.||t>1.){return [0.;4];}
        }
        self.at(x)
    }
}

pub(super)struct Field{profile:Profile,map:Basis,kind:Kind,spread:Spread,flip:bool,dither:bool,du:f64,dv:f64}
impl Field{
    pub(super)fn new(spec:&Spec,w:&mut Work<'_>)->Result<Self>{
        let map=spec.basis()?;
        let profile=Profile::build(&spec.ramp,w)?;
        let spread=if spec.kind==Kind::Angle{Spread::Repeat}else{spec.spread};
        Ok(Self{profile,map,kind:spec.kind,spread,flip:spec.reverse,dither:spec.dither,
            du:map.du[0].hypot(map.du[1]),dv:map.dv[0].hypot(map.dv[1])})
    }
    pub(super)fn sample(&self,p:Point,depth:Depth,pixel:f64)->Color{
        let ([u,v],map)=self.map.local(p);
        let [sx,sy]=map.du;let [tx,ty]=map.dv;
        let (du,dv)=if map.weights==[1.;2]{(self.du,self.dv)}else{(sx.hypot(sy),tx.hypot(ty))};
        let (coord,width)=match self.kind{
            Kind::Linear=>(u,du),
            Kind::Reflected=>(u.abs(),du),
            Kind::Diamond=>{
                let s=if u*v<0.{-1.}else{1.};
                (u.abs()+v.abs(),(sx+s*tx).hypot(sy+s*ty))
            }
            Kind::Radial=>{
                let r=(u*u+v*v).sqrt();
                let footprint=if r>1e-9{(u*sx+v*tx).hypot(u*sy+v*ty)/r}else{du.max(dv)};
                (r,footprint)
            }
            Kind::Angle=>{
                let tau=std::f64::consts::TAU;
                let width=(du.max(dv)/(tau*(u*u+v*v).sqrt())).min(1.);
                ((-v).atan2(u)/tau,width)
            }
        };
        let t=if self.flip{1.-coord}else{coord};
        let span=if self.kind==Kind::Angle{(width*pixel).min(1.)}else{width*pixel};
        let result=self.profile.read(t,span,self.spread);
        let error=if self.dither{
            let (x,y)=((p.x.floor()as i64&127)as u32,(p.y.floor()as i64&127)as u32);
            hash(x+y*128,0)*if depth==Depth::Eight{257.}else{1.}
        }else{0.};
        std::array::from_fn(|i|{
            let add=if i==3{0.}else{error};
            (result[i]*65535.+add+1e-8).round().clamp(0.,65535.)as u16
        })
    }
}
