//! Both the canvas handles and the gradient editor use the same stop
//! operations. Equal positions retain ordering to represent hard edges.
use super::*;
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub(super)enum Track{#[default]Color,Alpha}
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub(super)struct Node{pub track:Track,pub i:usize,pub mid:bool}
impl Track{
    pub fn enabled(self,r:&Ramp)->bool{match self{Self::Color=>r.style==Type::Solid,Self::Alpha=>r.transparency}}
    pub fn len(self,r:&Ramp)->usize{match self{Self::Color=>r.colors.len(),Self::Alpha=>r.opacity.len()}}
    pub fn node(self,i:usize)->Node{Node{track:self,i,mid:false}}
    pub fn label(self)->&'static str{match self{Self::Color=>"色标",Self::Alpha=>"透明度"}}
    pub fn insert(self,r:&mut Ramp,at:f64,copy:Option<usize>,d:&Desk)->Result<Node>{
        if self.len(r)>=256{return Err("每组最多容纳 256 个色标".into());}
        let at=at.clamp(0.,1.);
        let c=resolve(d,r.clone()).sampler()?.color(at);
        let i=match self{
            Self::Color=>{
                let i=r.colors.partition_point(|v|v.stop.at<=at);
                let mut ink=copy.and_then(|i|r.colors.get(i).cloned()).unwrap_or_else(||Ink::new(at,[c[0],c[1],c[2]]));
                ink.stop.at=at;r.colors.insert(i,ink);i
            }
            Self::Alpha=>{
                let i=r.opacity.partition_point(|v|v.stop.at<=at);
                let mut a=copy.and_then(|i|r.opacity.get(i).cloned()).unwrap_or_else(||Opacity::new(at,c[3]as f64/65535.));
                a.stop.at=at;r.opacity.insert(i,a);i
            }
        };
        Ok(self.node(i))
    }
}
impl Node{
    pub fn valid(&mut self,r:&Ramp){
        if !self.track.enabled(r){self.track=if r.style==Type::Solid{Track::Color}else{Track::Alpha};}
        self.i=self.i.min(self.track.len(r).saturating_sub(1));
        self.mid&=self.i+1<self.track.len(r);
    }
    pub fn stop(self,r:&Ramp)->&Stop{
        match self.track{Track::Color=>&r.colors[self.i].stop,Track::Alpha=>&r.opacity[self.i].stop}
    }
    pub fn stop_mut(self,r:&mut Ramp)->&mut Stop{
        match self.track{Track::Color=>&mut r.colors[self.i].stop,Track::Alpha=>&mut r.opacity[self.i].stop}
    }
    pub fn next(self,r:&Ramp)->Option<f64>{
        (self.i+1<self.track.len(r)).then(||self.track.node(self.i+1).stop(r).at)
    }
    pub fn at(self,r:&Ramp)->f64{
        let s=self.stop(r);
        if self.mid&&let Some(b)=self.next(r){s.at+(b-s.at)*s.mid}else{s.at}
    }
    pub fn color(self,r:&Ramp,d:&Desk)->C{
        if self.mid{return C::from_gray(132);}
        match self.track{
            Track::Color=>{
                let stop=&r.colors[self.i];
                rgb(match stop.link{Some(Link::Fg)=>wide(d.color),Some(Link::Bg)=>wide(d.background),_=>stop.value()})
            }
            Track::Alpha=>C::from_gray((r.opacity[self.i].opacity*255.).round()as u8),
        }
    }
    pub fn remove(&mut self,r:&mut Ramp){
        if self.mid{self.stop_mut(r).mid=0.5;self.mid=false;return;}
        if self.track.len(r)>1{
            match self.track{
                Track::Color=>{r.colors.remove(self.i);}
                Track::Alpha=>{r.opacity.remove(self.i);}
            }
            self.valid(r);
        }
    }
    pub fn move_to(&mut self,r:&mut Ramp,at:f64){
        let x=at.clamp(0.,1.);
        if self.mid{
            if let Some(b)=self.next(r){
                let a=self.stop_mut(r);let gap=b-a.at;
                if gap>1e-14{a.mid=((x-a.at)/gap).clamp(0.01,0.99);}
            }
            return;
        }
        if self.stop(r).at==x{return;}
        self.stop_mut(r).at=x;
        while self.i>0&&self.track.node(self.i-1).stop(r).at>x{
            let i=self.i;
            match self.track{Track::Color=>r.colors.swap(i,i-1),Track::Alpha=>r.opacity.swap(i,i-1)}
            self.i-=1;
        }
        while self.next(r).is_some_and(|t|t<x){
            let i=self.i;
            match self.track{Track::Color=>r.colors.swap(i,i+1),Track::Alpha=>r.opacity.swap(i,i+1)}
            self.i+=1;
        }
    }
}
pub(super)fn invert(r:&mut Ramp){
    for track in [Track::Color,Track::Alpha]{
        let count=track.len(r);
        let prior=(0..count).map(|i|track.node(i).stop(r).clone()).collect::<Vec<_>>();
        match track{Track::Color=>r.colors.reverse(),Track::Alpha=>r.opacity.reverse()}
        for i in 0..count{
            let a=track.node(i).stop_mut(r);
            a.at=1.-a.at;
            if i+1<count{
                let source=&prior[count-i-2];
                a.mid=1.-source.mid;
                a.curve=source.curve.iter().rev().map(|p|Point{x:1.-p.x,y:1.-p.y}).collect();
            }else{a.mid=0.5;a.curve.clear();}
        }
    }
}
