//! Deterministic, tile-local interpretation of a historical image. The
//! sampling grid lives in image coordinates, independent of event batches.
use super::*;
use std::f32::consts::{FRAC_PI_2,TAU};

#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub enum ArtStyle{Short,#[default]Medium,Long,Loose,Sweep,Dab,Curl,Ribbon,Whirl}
impl ArtStyle{
    pub const ALL:[Self;9]=[Self::Short,Self::Medium,Self::Long,Self::Loose,Self::Sweep,Self::Dab,Self::Curl,Self::Ribbon,Self::Whirl];
    pub fn label(self)->&'static str{
        match self{Self::Short=>"紧绷短笔",Self::Medium=>"紧绷中笔",Self::Long=>"紧绷长笔",
            Self::Loose=>"松散中笔",Self::Sweep=>"松散长笔",Self::Dab=>"点状",Self::Curl=>"短卷曲",
            Self::Ribbon=>"长卷曲",Self::Whirl=>"松散卷曲"}
    }
    fn settings(self)->[f32;4]{
        match self{
            Self::Short=>[0.46,0.14,0.,0.10],Self::Medium=>[0.77,0.17,0.,0.23],
            Self::Long=>[1.38,0.18,0.,0.27],Self::Loose=>[0.9,0.22,0.,0.78],
            Self::Sweep=>[1.7,0.24,0.,1.12],Self::Dab=>[0.,0.56,0.,0.],
            Self::Curl=>[0.7,0.15,0.9,0.54],Self::Ribbon=>[1.02,0.14,1.4,0.36],
            Self::Whirl=>[1.06,0.19,2.25,1.4],
        }
    }
}
pub(super) struct Cache{
    seed:u64,scale:f32,
    clock:u64,pages:BTreeMap<Coord,(u64,Vec<Color>)>,
}
fn jitter(i:i32,j:i32,channel:u64)->f32{
    let mut v=channel^(i as u64).wrapping_mul(0x9e3779b97f4a7c15)^(j as u64).rotate_left(29);
    v=(v^(v>>30)).wrapping_mul(0xbf58476d1ce4e5b9);
    v=(v^(v>>27)).wrapping_mul(0x94d049bb133111eb);
    ((v^(v>>31))>>40) as f32*(1./16777216.)
}
fn segment(page:&mut [Color],a:[f32;2],b:[f32;2],radius:f32,color:Color){
    let start=[0,1].map(|i|(a[i].min(b[i])-radius-1.).floor().clamp(0.,SIDE as f32) as usize);
    let end=[0,1].map(|i|(a[i].max(b[i])+radius+1.).ceil().clamp(0.,SIDE as f32) as usize);
    let dx=b[0]-a[0];let dy=b[1]-a[1];
    let inv=1./(dx*dx+dy*dy).max(0.000001);
    for y in start[1]..end[1]{
        let v=y as f32+0.5-a[1];
        for x in start[0]..end[0]{
            let u=x as f32+0.5-a[0];
            let z=((u*dx+v*dy)*inv).clamp(0.,1.);
            let distance=((u-z*dx).powi(2)+(v-z*dy).powi(2)).sqrt();
            let coverage=((radius+0.5-distance).clamp(0.,1.)*65535.).round() as u16;
            if coverage>0{
                let dst=&mut page[y*SIDE+x];
                *dst=crate::blend(*dst,color,coverage,Blend::Normal);
            }
        }
    }
}
impl Cache{
    pub(super) fn new(seed:u64,diameter:f32)->Self{
        Self{seed,scale:if diameter.is_finite(){(diameter*0.21).clamp(3.5,44.)}else{5.},
            clock:0,pages:BTreeMap::new()}
    }
    pub(super) fn get(&mut self,key:Coord,base:&Tiles,ink:&HistoryInk,style:ArtStyle)->&[Color]{
        self.clock=self.clock.wrapping_add(1);
        if !self.pages.contains_key(&key){
            if self.pages.len()>=24&&let Some(&old)=self.pages.iter().min_by_key(|(_,v)|v.0).map(|(k,_)|k){
                self.pages.remove(&old);
            }
            let tile=self.build(key,base,ink,style);
            self.pages.insert(key,(self.clock,tile));
        }
        let e=self.pages.get_mut(&key).expect("current history tile is present");
        e.0=self.clock;&e.1
    }
    fn build(&self,key:Coord,prior:&Tiles,ink:&HistoryInk,kind:ArtStyle)->Vec<Color>{
        let mut page=vec![CLEAR;PIXELS];
        let [w,h]=ink.size;
        let [lx,ly]=key.map(|n|(n*EDGE) as f32);
        let [length,thick,curl,spread]=kind.settings();
        let space=(self.scale*(0.74-0.0049*f32::from(ink.area.min(100)))).max(2.);
        let margin=(length+thick+1.1)*self.scale*1.4;
        let low=[lx,ly].map(|v|((v-margin).max(0.)/space).floor() as i32);
        let high=[lx,ly].map(|v|((v+EDGE as f32+margin)/space).ceil() as i32);
        let tolerance=(u32::from(ink.tolerance.min(100))*65535/100) as u16;
        let gray=|x:u32,y:u32|{
            let c=ink.pixels.pixel(x.min(w-1),y.min(h-1));
            (0.30*f32::from(c[0])+0.59*f32::from(c[1])+0.11*f32::from(c[2]))*f32::from(c[3])
        };
        for j in low[1]..high[1]{for i in low[0]..high[0]{
            let random=|c:u64|jitter(i,j,self.seed.wrapping_add(c));
            let x=((i as f32+random(1))*space) as u32;
            let y=((j as f32+random(2))*space) as u32;
            if x>=w||y>=h{continue;}
            let color=ink.pixels.pixel(x,y);
            if color[3]==0{continue;}
            if tolerance>0{
                let old=prior.pixel(x,y);
                if old.into_iter().zip(color).all(|(a,b)|a.abs_diff(b)<tolerance){continue;}
            }
            let dx=gray(x+2,y)-gray(x.saturating_sub(2),y);
            let dy=gray(x,y+2)-gray(x,y.saturating_sub(2));
            let normal=if dx==0.&&dy==0.{-0.68}else{dy.atan2(dx)+FRAC_PI_2};
            let angle=normal+spread*(2.*random(3)-1.);
            let size=self.scale*(0.68+0.62*random(4));
            let r=(thick*size).max(0.62);
            let radius=length*size;
            let origin=[x as f32+0.5-lx,y as f32+0.5-ly];
            if curl<=0.{
                let (v,u)=angle.sin_cos();
                let a=[origin[0]-radius*u,origin[1]-radius*v];
                let b=[origin[0]+radius*u,origin[1]+radius*v];
                segment(&mut page,a,b,r,color);
            }else{
                let steps=(curl*10.).ceil() as usize;
                let mut last=origin;
                for z in 0..=steps{
                    let t=z as f32/steps as f32;
                    let (v,u)=(angle+TAU*t*curl).sin_cos();
                    let strength=radius*(0.20+t*0.71);
                    let p=[origin[0]+u*strength,origin[1]+v*strength];
                    if z!=0{segment(&mut page,last,p,r,color);}
                    last=p;
                }
            }
        }}
        page
    }
}
