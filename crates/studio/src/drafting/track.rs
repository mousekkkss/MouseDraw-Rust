//! Projection in local arclength coordinates. After the first hit a crossing
//! cannot pull the nib onto a remote part of a loop. A fast report still
//! traverses all intervening control points in the correct direction.
use super::*;

struct Segment{
    start:Pos2,
    end:Pos2,
    s:f64,
    length:f64,
}
impl Segment{
    fn position(&self,offset:f64)->Pos2{
        self.start.lerp(self.end,((offset-self.s)/self.length).clamp(0.,1.)as f32)
    }
}

pub(super) struct Track{
    spans:Vec<Segment>,
    length:f64,
    closed:bool,
    pixel:f64,
    s:f64,
    offset:Vec2,
    previous:InkPoint,
}

fn at(p:InkPoint)->Pos2{pos2(p.x,p.y)}
fn position(raw:InkPoint,p:Pos2)->InkPoint{InkPoint{x:p.x,y:p.y,..raw}}
pub(super) fn interpolate(a:InkPoint,b:InkPoint,p:Pos2,t:f64)->InkPoint{
    if t>=1.{return position(b,p);}
    let f=t as f32;
    let lerp=|a:f32,b:f32|a+(b-a)*f;
    let angle=(b.azimuth-a.azimuth+std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI;
    let dt=b.time_us.saturating_sub(a.time_us);
    InkPoint{x:p.x,y:p.y,pressure:lerp(a.pressure,b.pressure),
        tilt_x:lerp(a.tilt_x,b.tilt_x),tilt_y:lerp(a.tilt_y,b.tilt_y),azimuth:a.azimuth+angle*f,
        time_us:a.time_us.saturating_add((dt as f64*t).round()as u64)}
}

impl Track{
    pub fn start(points:&[Pos2],closed:bool,raw:InkPoint,pixel:f32)->Option<(Self,InkPoint)>{
        let mut spans=Vec::new();
        let mut length=0.;
        for pair in points.windows(2){
            let len=f64::from(pair[0].distance(pair[1]));
            if !len.is_finite(){return None;}
            if len<1e-5{continue;}
            spans.push(Segment{start:pair[0],end:pair[1],s:length,length:len});
            length+=len;
        }
        if spans.is_empty(){return None;}
        let mut track=Self{spans,length,closed,pixel:f64::from(pixel),s:0.,offset:Vec2::ZERO,previous:raw};
        let (s,q)=track.closest(at(raw),0.,length,true);
        track.s=s;
        track.offset=at(raw)-q;
        Some((track,position(raw,q)))
    }
    fn periods(&self,lo:f64,hi:f64)->std::ops::RangeInclusive<i32>{
        if self.closed{(lo/self.length).floor()as i32..=(hi/self.length).floor()as i32}
        else{0..=0}
    }
    fn closest(&self,target:Pos2,lo:f64,hi:f64,initial:bool)->(f64,Pos2){
        let mut best=(self.s,at(self.previous)-self.offset);
        let mut score=f64::INFINITY;
        for lap in self.periods(lo,hi){
            let k=lap as f64*self.length;
            let start=self.spans.partition_point(|e|e.s+e.length<lo-k);
            for segment in &self.spans[start..]{
                if segment.s>hi-k{break;}
                let a=segment.s.max(lo-k);
                let b=(segment.s+segment.length).min(hi-k);
                if a>b{continue;}
                let d=segment.end-segment.start;
                let u=f64::from((target-segment.start).dot(d))/segment.length;
                let s=(segment.s+u).clamp(a,b);
                let point=segment.position(s);
                let penalty=if initial{0.}else{(k+s-self.s).powi(2)*0.00005};
                let cost=f64::from(target.distance_sq(point))+penalty;
                if cost<score{
                    score=cost;
                    best=(k+s,point);
                }
            }
        }
        best
    }

    pub fn update(&mut self,raw:InkPoint,mut intermediate:impl FnMut(InkPoint))->InkPoint{
        let from=self.s;
        let reach=f64::from(at(raw).distance(at(self.previous)))*1.8+self.pixel*2.;
        let reach=reach.min(if self.closed{self.length*0.5}else{self.length});
        let (end,q)=self.closest(at(raw)-self.offset,from-reach,from+reach,false);
        let lo=from.min(end);
        let hi=from.max(end);
        let laps=self.periods(lo,hi);
        let visit=|lap:i32,intermediate:&mut dyn FnMut(InkPoint)|{
            let offset=lap as f64*self.length;
            let start=self.spans.partition_point(|e|e.s<=lo-offset);
            let stop=self.spans.partition_point(|e|e.s<hi-offset);
            if start>=stop{return;}
            for i in 0..stop-start{
                let span=&self.spans[if end>from{start+i}else{stop-1-i}];
                let t=(offset+span.s-from)/(end-from);
                if t>0.&&t<1.{intermediate(interpolate(self.previous,raw,span.start,t));}
            }
        };
        if end>from{
            for lap in laps{visit(lap,&mut intermediate);}
        }else if end<from{
            for lap in laps.rev(){visit(lap,&mut intermediate);}
        }
        self.s=if self.closed{end.rem_euclid(self.length)}else{end};
        self.previous=raw;
        position(raw,q)
    }
}
