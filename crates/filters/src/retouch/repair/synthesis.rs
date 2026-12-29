//! Grow patches inward from the boundary. Every entry of the match field
//! names an original, permitted donor. No candidate can learn a blemish from
//! its own previous writes.
use super::*;
#[derive(Clone,Copy)]
struct Candidate{
    x:i32,y:i32,a:f32,b:f32,c:f32,d:f32,
}
impl Candidate{
    fn at([x,y]:[i32;2])->Self{Self{x,y,a:1.,b:0.,c:0.,d:1.}}
    fn transform(&self,w:&Window,x:i32,y:i32)->Option<usize>{
        let u=self.x+(self.a*x as f32+self.b*y as f32).round()as i32;
        let v=self.y+(self.c*x as f32+self.d*y as f32).round()as i32;
        w.index(u,v).filter(|&i|w.valid[i]>0)
    }
}
struct Random(u64);
impl Random{
    fn next(&mut self)->u32{
        self.0=self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0>>32)as u32
    }
    fn shift(&mut self,n:i32)->i32{(self.next()%(2*n as u32+1))as i32-n}
    fn orientation(&mut self,o:Repair,xy:[i32;2])->Candidate{
        let mut p=Candidate::at(xy);
        let rotation=[0,15,45,90,180][o.rotation.min(4)as usize];
        let angle=if rotation>0{self.shift(rotation)as f32}else{0.};
        let zoom=if o.scale{1.+0.01*self.shift(28)as f32}else{1.};
        let flip=if o.mirror&&self.next()&1!=0{-1.}else{1.};
        let (s,c)=angle.to_radians().sin_cos();
        p.a=c*zoom*flip;p.b=-s*zoom;p.c=s*zoom*flip;p.d=c*zoom;p
    }
}
fn difference(p:Color,q:Color,structure:f32)->f32{
    let [r,g,b,a]=[0,1,2,3].map(|k|(p[k]as f32-q[k]as f32)/65535.);
    let l=r*0.2126+g*0.7152+b*0.0722;
    (r*r+g*g+b*b)*0.25+l*l*structure+a*a*0.25
}
#[derive(Clone,Copy,Default)]
struct Probe{x:i32,y:i32,sample:Color}
struct Search<'a>{
    w:&'a Window,o:Repair,donors:&'a[u32],nearest:&'a[u32],radius:i32,
}
impl Search<'_>{
    fn choose(&self,i:usize,field:&[u32],rng:&mut Random)->Candidate{
        let w=self.w;
        let [x,y]=w.xy(i);
        let o=self.o;
        let mut probes=[Probe::default();24];
        let mut n=0;
        let mut proposed=[[0;2];8];let mut count=0;
        for ring in [1,self.radius,self.radius+1]{
            for (u,v) in [(-1,0),(1,0),(0,-1),(0,1),(-1,-1),(1,-1),(-1,1),(1,1)]{
                let (dx,dy)=(u*ring,v*ring);
                let Some(k)=w.index(x+dx,y+dy)else{continue};
                let sample=if w.coverage[k]==0{w.image[k]}else if field[k]!=UNSET{
                    if ring==1{
                        let [sx,sy]=w.xy(field[k]as usize);
                        proposed[count]=[sx-dx,sy-dy];count+=1;
                    }
                    w.image[field[k]as usize]
                }else{continue};
                if sample[3]==0{continue}
                probes[n]=Probe{x:dx,y:dy,sample};n+=1;
            }
        }
        let nearest=w.xy(self.nearest[i]as usize);
        let guide=if o.method==Method::Guided{
            o.map.at([w.x as f64+x as f64+0.5,w.y as f64+y as f64+0.5]).map(|[u,v]|[
                (u-w.x as f64).floor().clamp(-1e6,1e6)as i32,(v-w.y as f64).floor().clamp(-1e6,1e6)as i32])
        }else{None};
        let [gx,gy]=guide.unwrap_or([x,y]);
        let strength=o.structure.min(7)as f32/7.;
        let distance=match o.method{
            Method::Nearby=>0.018,Method::Texture=>0.,Method::Guided=>0.045+0.075*strength,_=>0.001,
        };
        let mut best=Candidate::at(nearest);
        let mut minimum=f32::INFINITY;
        let test=|c:Candidate,min:&mut f32,best:&mut Candidate|{
            if c.transform(w,0,0).is_none(){return}
            let mut score=((c.x-gx).abs()+(c.y-gy).abs())as f32*distance;
            if o.method==Method::Texture{score*=0.02}
            if score>=*min{return}
            for p in &probes[..n]{
                score+=match c.transform(w,p.x,p.y){
                    Some(k)=>difference(p.sample,w.image[k],strength),
                    None=>0.032+strength*0.06,
                };
                if score>=*min{return}
            }
            *min=score;*best=c;
        };
        if let Some(p)=guide{test(Candidate::at(p),&mut minimum,&mut best);}
        for &p in &proposed[..count]{test(Candidate::at(p),&mut minimum,&mut best);}
        test(Candidate::at(nearest),&mut minimum,&mut best);
        let trials=[8,17,34][o.quality.min(2)as usize];
        for step in 0..trials{
            let position=if step%3==0||o.method==Method::Texture{
                w.xy(self.donors[rng.next()as usize%self.donors.len()]as usize)
            }else{
                let base=guide.unwrap_or(nearest);
                let distance=if step%2==0{self.radius+3}else{32};
                [base[0]+rng.shift(distance),base[1]+rng.shift(distance)]
            };
            let candidate=if step%2==1{rng.orientation(o,position)}else{Candidate::at(position)};
            test(candidate,&mut minimum,&mut best);
        }
        for span in [4,2,1]{
            let start=best;
            for (dx,dy) in [(0,-span),(0,span),(-span,0),(span,0)]{
                test(Candidate{x:start.x+dx,y:start.y+dy,..start},&mut minimum,&mut best);
            }
        }
        best
    }
}
pub(super) fn search(window:&Window,o:Repair,patches:&mut usize,ctx:&Context)->Result<Vec<u32>,String>{
    let len=window.valid.len();
    let mut nearest=vec![UNSET;len];
    let mut order=Vec::with_capacity(len);
    for (i,&v) in window.valid.iter().enumerate(){
        if v>0{nearest[i]=i as u32;order.push(i as u32);}
    }
    let initial=order.len();
    if initial==0{return Err(MISSING.into())}
    let mut index=0;
    while index<order.len(){
        if index&8191==0{ctx.checkpoint()?}
        let i=order[index]as usize;index+=1;
        for neighbor in window.neighbors(i){
            if nearest[neighbor]==UNSET{nearest[neighbor]=nearest[i];order.push(neighbor as u32);}
        }
    }
    let mut field=vec![UNSET;len];
    let mut rng=Random(o.seed^0x5bdf_813c_cd2a_aeb1);
    let radius=if o.method==Method::Nearby{2}else{2+(o.structure.min(7)as i32+1)/3};
    let search=Search{w:window,nearest:&nearest,o,donors:&order[..initial],radius};
    for &k in &order[initial..]{
        let i=k as usize;
        if window.coverage[i]==0||field[i]!=UNSET{continue}
        if *patches&127==0{ctx.checkpoint()?}
        let [x,y]=window.xy(i);
        let c=search.choose(i,&field,&mut rng);
        *patches+=1;
        for v in -radius..=radius{
            for u in -radius..=radius{
                if u*u+v*v>radius*radius+1{continue}
                let Some(j)=window.index(x+u,y+v)else{continue};
                if field[j]!=UNSET||window.coverage[j]==0{continue}
                if let Some(donor)=c.transform(window,u,v){field[j]=donor as u32;}
            }
        }
    }
    Ok(field)
}
