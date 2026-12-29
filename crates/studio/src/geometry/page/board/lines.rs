use super::*;
use egui::Shape;
fn edge(a:Pos2,b:Pos2,p:Pos2)->f32{
    let u=b-a;
    let v=p-a;u.x*v.y-u.y*v.x
}
/// Cut the remaining viewport by one edge at a time. Painting only the
/// rejected polygon keeps the shade uniform at the corners at every angle.
pub(super) fn shade(p:&Painter,quad:[Pos2;4],strength:f32){
    let r=p.clip_rect();
    let mut kept=vec![r.left_top(),r.right_top(),r.right_bottom(),r.left_bottom()];
    let fill=C::from_black_alpha((strength.clamp(0.,1.)*255.).round() as u8);
    let orientation=edge(quad[0],quad[1],quad[2]).signum();
    for i in 0..4{
        let a=quad[i];let b=quad[(i+1)%4];
        let mut next=Vec::with_capacity(9);let mut reject=Vec::with_capacity(9);
        let Some(&mut_last)=kept.last()else{break;};
        let mut prev=mut_last;let mut d=edge(a,b,prev)*orientation;
        for v in kept{
            let t=edge(a,b,v)*orientation;
            if (d<0.)!=(t<0.){
                let q=prev.lerp(v,d/(d-t));
                next.push(q);reject.push(q);
            }
            if t<0.{reject.push(v);}else{next.push(v);}
            prev=v;d=t;
        }
        if reject.len()>=3{
            p.add(Shape::convex_polygon(reject,fill,Stroke::NONE));
        }
        kept=next;
    }
}

pub(super) fn composition(p:&Painter,quad:[Pos2;4],grid:usize,turn:u8){
    if grid==6{return;}
    let from=tx::rectangle([0.,0.,1.,1.]);
    let Ok(m)=tx::Matrix::projection(from,quad.map(pt))else{return;};
    let point=|mut v:Pt|{
        if matches!(grid,2|4){for _ in 0..turn%4{v=[1.-v[1],v[0]];}}
        pos(m.map(v))
    };
    let line=|a,b|overlay::guide(p,[point(a),point(b)],false);
    let cross=|v|{line([v,0.],[v,1.]);line([0.,v],[1.,v]);};
    match grid{
        0=>{cross(1./3.);cross(2./3.);}
        1=>{cross(0.38196601125);cross(0.61803398875);}
        2=>{
            let a=point([0.,0.]);let b=point([1.,1.]);
            overlay::guide(p,[a,b],false);
            for corner in [point([0.,1.]),point([1.,0.])]{
                let t=(corner-a).dot(b-a)/(b-a).length_sq().max(0.001);
                overlay::guide(p,[corner,a.lerp(b,t.clamp(0.,1.))],false);
            }
        }
        3=>{line([0.,0.],[1.,1.]);line([0.,1.],[1.,0.]);}
        4=>{
            let mut hi=[1.,1.];let mut lo=[0.,0.];
            let mut curve=vec![];
            for i in 0..9{
                let n=i%4;let axis=i%2;
                let r=(hi[axis]-lo[axis])*0.61803398875;
                let border=if n<2{lo[axis]+r}else{hi[axis]-r};
                let mut a=lo;let mut b=hi;
                a[axis]=border;b[axis]=border;
                line(a,b);
                let mut corner=if n==0||n==3{hi}else{lo};
                corner[axis]=border;
                let mut radius=[hi[0]-lo[0],hi[1]-lo[1]];radius[axis]=r;
                for j in 0..=24{
                    let angle=(n as f64+2.+j as f64/24.)*std::f64::consts::FRAC_PI_2;
                    let (s,c)=angle.sin_cos();
                    curve.push(point(add(corner,[radius[0]*c,radius[1]*s])));
                }
                if n<2{lo[axis]=border;}else{hi[axis]=border;}
            }
            p.add(Shape::line(curve.clone(),Stroke::new(2.,C::from_black_alpha(110))));
            p.add(Shape::line(curve,Stroke::new(1.,C::WHITE)));
        }
        5=>for i in 1..10{cross(f64::from(i)/10.);},
        _=>{}
    }
}
