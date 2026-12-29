//! Small, procedurally inked exercise for testing region fills. Petals
//! overlap, so clearing the interior before inking each contour matters.
use super::*;

type Point = [f32; 2];
const W:usize = SAMPLE_SIZE[0] as usize;
const H:usize = SAMPLE_SIZE[1] as usize;
const CENTRE:Point = [212.,145.];
const OUTLINE:f32 = 4.35;

fn coverage(distance:f32, radius:f32)->u16{
    ((radius + 0.5 - distance).clamp(0.,1.)*65535.).round() as u16
}

fn cubic(path:&mut Vec<Point>,a:Point,b:Point,c:Point){
    let p=*path.last().unwrap();
    for step in 1..=28{
        let t=step as f32/28.;
        let s=1.-t;
        path.push(std::array::from_fn(|i|{
            s*s*s*p[i]+3.*s*s*t*a[i]+3.*s*t*t*b[i]+t*t*t*c[i]
        }));
    }
}

struct Ink(Vec<u16>);
impl Ink{
    fn stroke(&mut self,path:&[Point],width:f32){
        let radius=width*0.5;
        for endpoints in path.windows(2){
            let [x0,y0]=endpoints[0];
            let [x1,y1]=endpoints[1];
            let dx=x1-x0;
            let dy=y1-y0;
            let inv=1./(dx*dx+dy*dy).max(1e-8);
            let left=(x0.min(x1)-radius-1.)as usize;
            let right=((x0.max(x1)+radius+2.)as usize).min(W);
            let top=(y0.min(y1)-radius-1.)as usize;
            let bottom=((y0.max(y1)+radius+2.)as usize).min(H);
            for y in top..bottom{
                for x in left..right{
                    let u=x as f32+0.5-x0;
                    let v=y as f32+0.5-y0;
                    let t=((u*dx+v*dy)*inv).clamp(0.,1.);
                    let alpha=coverage((u-t*dx).hypot(v-t*dy),radius);
                    let pixel=&mut self.0[y*W+x];
                    *pixel=(*pixel).max(alpha);
                }
            }
        }
    }
    fn contour(&mut self,path:&[Point]){
        let mut intersections=Vec::with_capacity(6);
        for row in 0..H{
            let y=row as f32+0.5;
            intersections.clear();
            for pair in path.windows(2){
                let [x0,y0]=pair[0];
                let [x1,y1]=pair[1];
                if (y0>y)!=(y1>y){
                    intersections.push(x0+(x1-x0)*(y-y0)/(y1-y0));
                }
            }
            intersections.sort_unstable_by(f32::total_cmp);
            for interval in intersections.chunks_exact(2){
                let begin=(interval[0].round() as usize).min(W);
                let end=(interval[1].round() as usize).min(W);
                self.0[row*W+begin..row*W+end].fill(0);
            }
        }
        self.stroke(path,OUTLINE);
    }
    fn vein(&mut self,start:Point,a:Point,b:Point,end:Point,width:f32){
        let mut curve=vec![start];
        cubic(&mut curve,a,b,end);
        self.stroke(&curve,width);
    }
    fn leaf(&mut self,p:Point,q:Point,up:f32,down:f32){
        let dx=q[0]-p[0];let dy=q[1]-p[1];
        let norm=dx.hypot(dy);
        let local=|t:f32,n:f32|[p[0]+dx*t-dy*n/norm,p[1]+dy*t+dx*n/norm];
        let mut outline=vec![p];
        cubic(&mut outline,local(0.25,-up),local(0.62,-up*0.93),q);
        cubic(&mut outline,local(0.59,down),local(0.26,down*0.93),p);
        self.contour(&outline);
        if norm>110.{
            self.vein(local(0.10,0.),local(0.27,-up*0.28),local(0.62,-up*0.29),local(0.87,-2.),4.);
            for (a,b,h) in [(0.34,0.46,-0.49),(0.51,0.62,0.20),(0.63,0.74,-0.46)]{
                self.stroke(&[local(a,-up*0.20),local(b,up*h)],3.8);
            }
        }
    }
    fn foliage(&mut self){
        let mut stem=vec![[226.,198.]];
        cubic(&mut stem,[246.,249.],[288.,291.],[336.,310.]);
        stem.push([341.,305.]);
        cubic(&mut stem,[282.,279.],[253.,237.],[236.,190.]);
        stem.push(stem[0]);
        self.contour(&stem);
        self.leaf([298.,287.],[140.,310.],24.,37.);
        self.leaf([274.,255.],[417.,185.],48.,35.);
        self.leaf([108.,233.],[55.,163.],19.,18.);
        self.leaf([49.,253.],[115.,250.],21.,15.);
        self.leaf([368.,281.],[419.,236.],20.,15.);
    }
    fn petal(&mut self,i:usize){
        let (sin,cos)=(std::f32::consts::TAU*i as f32/7.).sin_cos();
        let at=|x:f32,y:f32|[CENTRE[0]+cos*x+sin*y,CENTRE[1]+sin*x-cos*y];
        let length=[120.,124.,121.,126.,120.,125.,121.][i];
        let bias=[0.,1.,-2.,0.,1.,-2.,2.][i];
        let mut curve=vec![at(-11.5,24.)];
        cubic(&mut curve,at(-39.,57.),at(-56.,length+1.),at(bias,length));
        cubic(&mut curve,at(46.,length),at(48.,65.),at(11.5,24.));
        curve.push(curve[0]);
        self.contour(&curve);
        self.vein(at(-2.,39.),at(-9.,49.),at(-12.,64.),at(-10.,72.),2.2);
        self.vein(at(4.,40.),at(7.,45.),at(12.,54.),at(11.,61.),2.15);
    }
    fn sparkle(&mut self,c:Point,r:f32,width:f32){
        let mut path=vec![[c[0],c[1]-r]];
        for ([a,b],[u,v]) in [
            ([0.,-1.],[1.,0.]),([1.,0.],[0.,1.]),
            ([0.,1.],[-1.,0.]),([-1.,0.],[0.,-1.]),
        ]{
            let at=|x:f32,y:f32|[c[0]+r*(a*x+u*y),c[1]+r*(b*x+v*y)];
            cubic(&mut path,at(0.52,0.09),at(0.12,0.43),at(0.,1.));
        }
        self.stroke(&path,width);
    }
    fn ornaments(&mut self){
        for (point,size,width) in [
            ([65.,65.],17.5,3.2),([92.,35.],9.4,1.7),([36.,107.],8.2,1.6),
            ([427.,121.],8.2,1.6),([385.,132.],18.,4.2),
        ]{self.sparkle(point,size,width);}
        // Three completely transparent columns, including the AA fringe,
        // keep the opening measurable at any display scale.
        for y in 36..=100{
            for x in 357..=421{
                if y<68 && (388..=390).contains(&x){continue;}
                let distance=(x as f32-389.).hypot(y as f32-68.);
                self.0[y*W+x]=coverage((distance-27.).abs(),OUTLINE*0.5);
            }
        }
    }
}

pub(super) fn draw(d:&mut Document,w:&mut Work<'_>)->Result<()>{
    w.reserve(W*H*2)?;
    let mut plate=Ink(vec![0;W*H]);
    plate.foliage();
    for i in 0..7{
        w.checkpoint()?;
        plate.petal(i);
    }
    plate.ornaments();
    let dots:[Point;10]=std::array::from_fn(|n|{
        let (s,c)=(std::f32::consts::TAU*n as f32/10.).sin_cos();
        [19.*c,19.*s]
    });
    let dark=rgb([64,51,53]);
    let gold=rgb([245,191,93]);
    let brown=rgb([112,69,41]);
    let pixels=&mut d.active_mut().pixels;
    for y in 0..H{
        w.checkpoint()?;
        for x in 0..W{
            let u=x as f32+0.5-CENTRE[0];
            let v=y as f32+0.5-CENTRE[1];
            let radius=u.hypot(v);
            let mut alpha=plate.0[y*W+x];
            let mut color=if radius<31.{
                alpha=0;
                let mut marks=coverage(radius,5.9);
                for [a,b] in dots{
                    marks=marks.max(coverage((u-a).hypot(v-b),2.35));
                }
                blend_at(gold,brown,marks,Blend::Normal,x as u32,y as u32)
            }else{CLEAR};
            alpha=alpha.max(coverage((radius-31.).abs(),OUTLINE*0.5));
            if alpha!=0{color=blend_at(color,dark,alpha,Blend::Normal,x as u32,y as u32);}
            if color[3]!=0{pixels.row_mut(x as u32,y as u32,W as u32)[0]=color;}
        }
    }
    Ok(())
}
