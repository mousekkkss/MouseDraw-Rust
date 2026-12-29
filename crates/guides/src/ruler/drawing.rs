use super::*;
#[derive(Default)]
pub struct Drawing{
    pub strokes:Vec<Vec<Point>>,
    pub grid:Vec<[Point;2]>,
}
fn sample(track:Track,b:Bounds)->Vec<Vec<Point>>{
    let mut lines=Vec::new();
    let mut run=Vec::new();
    let max=b.size().norm()*0.36;
    for i in 0..=144{
        let q=track.at(i as f64/144.);
        if !q.valid()||run.last().is_some_and(|p:&Point|(*p-q).norm()>max){
            if run.len()>=2{lines.push(std::mem::take(&mut run));}else{run.clear();}
        }
        if q.valid(){run.push(q);}
    }
    if run.len()>=2{lines.push(run);}
    lines
}
impl Ruler{
    pub fn drawing(&self,b:Bounds,pixel:f64)->Drawing{
        let mut out=Drawing::default();
        if !self.valid()||!self.visible||pixel<=0.||!pixel.is_finite(){return out;}
        let p=&self.points;
        let line=|a:Point,u:Point,out:&mut Drawing|{
            if let Some(v)=clip(a,u,b){out.strokes.push(v.to_vec());}
        };
        let center=p[0];
        let u=(p[1]-center).unit();
        match self.kind{
            Kind::Line=>if self.extend{line(center,u,&mut out);}else{out.strokes.push(vec![center,p[1]]);},
            Kind::Parallel|Kind::Grid=>{
                let step=self.spacing/self.divisions as f64;
                let step=step*(5.*pixel/step).ceil().max(1.);
                for (i,dir) in [u,u.perp()].into_iter().enumerate(){
                    if !self.axes[i]||(self.kind==Kind::Parallel&&i>0){continue;}
                    line(center,dir,&mut out);
                    let normal=dir.perp();let mid=((b.center()-center).dot(normal)/step).round();
                    let half=(b.size().norm()*0.5/step).ceil().min(256.)as i32;
                    for j in -half..=half{
                        let n=mid+j as f64;
                        if n!=0.&&let Some(v)=clip(center+normal*(n*step),dir,b){out.grid.push(v);}
                    }
                }
            }
            Kind::Radial=>{
                for i in 0..self.rays{line(center,Point::from_angle(u.y.atan2(u.x)+PI*i as f64/self.rays as f64),&mut out);}
            }
            Kind::Isometric=>{
                for (i,v) in self.directions(center).into_iter().enumerate(){
                    if let Some(v)=v{
                        for pt in [center,p[4+i*2],p[5+i*2]]{line(pt,v,&mut out);}
                    }
                }
                self.draw_planes(b,pixel,&mut out);
            }
            Kind::Perspective1|Kind::Perspective2|Kind::Perspective3=>{
                line(center,u,&mut out);
                let origin=self.grid_origin();
                for dir in self.directions(origin).into_iter().flatten(){line(origin,dir,&mut out);}
                self.draw_planes(b,pixel,&mut out);
            }
            Kind::Fisheye=>{
                let origin=self.grid_origin();
                for track in self.tracks(origin){out.strokes.extend(sample(track,b));}
                let radius=(p[1]-p[0]).norm();
                for j in 1..=self.rays.min(12){
                    let q=p[0]+Point::from_angle(TAU*j as f64/self.rays.min(12)as f64)*(radius*0.4);
                    for track in self.tracks(q){
                        for points in sample(track,b){
                            out.grid.extend(points.windows(2).map(|v|[v[0],v[1]]));
                        }
                    }
                }
            }
            _=>{
                if let Some(track)=self.basic_track(){out.strokes.extend(sample(track,b));}
            }
        }
        out
    }
    fn draw_planes(&self,b:Bounds,pixel:f64,out:&mut Drawing){
        let origin=self.grid_origin();
        let directions=self.directions(origin);
        let pitch=self.spacing/self.divisions as f64;
        let step=pitch*(4.*pixel/pitch).ceil().max(1.);
        let half=if self.kind==Kind::Isometric{(b.size().norm()/step).ceil().min(128.)as i32}else{self.rays as i32};
        for (i,(a,c)) in [(0,1),(1,2),(0,2)].into_iter().enumerate(){
            if !self.planes[i]{continue;}
            for (axis,along) in [(a,c),(c,a)]{
                let (Some(direction),Some(offset))=(directions[axis],directions[along])else{continue;};
                for j in -half..=half{
                    if j==0{continue;}
                    let mut delta=step*j as f64;
                    if self.kind.perspective(){
                        let far=match (self.kind,along){
                            (Kind::Perspective1,2)|(Kind::Perspective2|Kind::Perspective3,0)=>Some(self.points[0]),
                            (Kind::Perspective2|Kind::Perspective3,2)=>Some(self.points[1]),
                            (Kind::Perspective3,1)=>Some(self.points[2]),
                            _=>None,
                        };
                        if let Some(vp)=far{
                            let distance=(vp-origin).norm();
                            if distance+delta<1e-5{continue;}
                            delta=delta*distance/(distance+delta);
                        }
                    }
                    let pt=origin+offset*delta;
                    let ray=if self.kind.perspective(){self.directions(pt)[axis].unwrap_or(direction)}else{direction};
                    if let Some(segment)=clip(pt,ray,b){out.grid.push(segment);}
                }
            }
        }
    }
}
