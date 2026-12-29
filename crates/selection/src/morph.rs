use super::*;
use std::collections::VecDeque;

#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub enum Corner{#[default] Sharp, Round}
#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Modify{Border,Smooth,Expand,Contract,Feather}

struct Kernel{r:usize,edge:f64,taps:Vec<f64>,passes:usize}
impl Kernel{
    fn new(s:f64,gauss:bool)->Self {
        if !gauss{return Self{r:(s.round() as usize).max(1),edge:0.,taps:vec![],passes:1};}
        if s<=4. {
            let r=(s*4.).ceil() as usize;
            let mut taps:Vec<f64>=(0..=r).map(|i|(-0.5*(i as f64/s).powi(2)).exp()).collect();
            let sum=2.*taps.iter().sum::<f64>()-1.;
            for v in &mut taps{*v/=sum;}
            return Self{r,edge:0.,taps,passes:1};
        }
        // Three equal-variance continuous box passes. Solve the remaining
        // variance at the last two taps, avoiding steps at integer sigma.
        let n=(s.hypot(0.5)-0.5).floor();
        let variance=s*s/3.;
        let edge=((2.*n+1.)*(variance-n*(n+1.)/3.)/(2.*((n+1.).powi(2)-variance))).clamp(0.,1.);
        Self{r:n as usize,edge,taps:vec![],passes:3}
    }
    fn halo(&self)->usize{self.passes*(self.r+usize::from(self.edge>0.))}
    fn apply(&self, values:&mut [f64], [w,h]:[usize;2], keep:bool,work:Work<'_>)->Result<()> {
        let r=self.r;
        let pad=r+1;
        let mut temp=vec![0.;w.max(h)+pad*2];
        let divisor=(2*r+1) as f64+2.*self.edge;
        for (count,len,step,pitch) in [(h,w,1,w),(w,h,w,1)]{
            for _ in 0..self.passes{
                for j in 0..count{
                    if j%32==0{work.check()?;}
                    let start=j*pitch;
                    for i in 0..len{temp[pad+i]=values[start+i*step];}
                    if keep{
                        temp[..pad].fill(values[start]);
                        temp[pad+len..pad*2+len].fill(values[start+step*(len-1)]);
                    }else{
                        temp[..pad].fill(0.);
                        temp[pad+len..pad*2+len].fill(0.);
                    }
                    if self.taps.is_empty(){
                        let mut total=temp[1..2*pad].iter().sum::<f64>();
                        for i in 0..len{
                            let enter=temp[i+2*pad];
                            values[start+i*step]=(total+(temp[i]+enter)*self.edge)/divisor;
                            total+=enter-temp[i+1];
                        }
                    }else{
                        for i in 0..len{
                            let k=i+pad;
                            let mut sum=temp[k]*self.taps[0];
                            for d in 1..=r {sum+=self.taps[d]*(temp[k-d]+temp[k+d]);}
                            values[start+i*step]=sum;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn sharp(data:&mut [u16],[w,h]:[usize;2],r:usize,grow:bool,keep:bool,work:Work<'_>)->Result<()> {
    if r==0{return Ok(());}
    let mut q=VecDeque::<(usize,u16)>::with_capacity(2*r+1);
    for (count,len,step,pitch) in [(h,w,1,w),(w,h,w,1)]{
        for j in 0..count{
            if j%64==0{work.check()?;}
            let start=j*pitch;
            q.clear();
            let mut add=0;
            for i in 0..len{
                while q.front().is_some_and(|&(x,_)|x+r<i){q.pop_front();}
                while add<len && add<=i+r{
                    let v=data[start+step*add];
                    while q.back().is_some_and(|&(_,old)|if grow{old<=v}else{old>=v}){q.pop_back();}
                    q.push_back((add,v));
                    add+=1;
                }
                data[start+step*i]=if !keep && !grow && (i<r||i+r>=len){0}else{q[0].1};
            }
        }
    }
    Ok(())
}

struct Pyramid{
    levels:Vec<(usize,usize,Vec<u16>)>,grow:bool
}
impl Pyramid{
    fn build(data:Vec<u16>,[mut w,mut h]:[usize;2],grow:bool,work:Work<'_>)->Result<Self>{
        let mut levels=vec![(w,h,data)];
        while w>1||h>1 {
            work.check()?;
            let source=&levels.last().unwrap().2;
            let mut dst=Vec::with_capacity(w.div_ceil(2)*h.div_ceil(2));
            for y in (0..h).step_by(2){
                let y2=(y+1).min(h-1);
                for x in (0..w).step_by(2){
                    let x2=(x+1).min(w-1);
                    let join=|a:u16,b:u16|if grow{a.max(b)}else{a.min(b)};
                    dst.push(join(join(source[y*w+x],source[y*w+x2]),join(source[y2*w+x],source[y2*w+x2])));
                }
            }
            w=w.div_ceil(2); h=h.div_ceil(2);
            levels.push((w,h,dst));
        }
        Ok(Self{levels,grow})
    }
    fn query(&self,level:usize,[i,j]:[usize;2],p:[usize;2],r2:usize,best:&mut u16){
        let (w,h,items)=&self.levels[level];
        if i>=*w||j>=*h{return;}
        let v=items[j*w+i];
        if if self.grow{v<=*best}else{v>=*best}{return;}
        let (x0,y0)=(i<<level,j<<level);
        let x1=(((i+1)<<level)-1).min(self.levels[0].0-1);
        let y1=(((j+1)<<level)-1).min(self.levels[0].1-1);
        let [x,y]=p;
        let dx=x.abs_diff(x.clamp(x0,x1));
        let dy=y.abs_diff(y.clamp(y0,y1));
        if dx*dx+dy*dy>r2{return;}
        let dx=x.abs_diff(x0).max(x.abs_diff(x1));
        let dy=y.abs_diff(y0).max(y.abs_diff(y1));
        if level==0||dx*dx+dy*dy<=r2 {*best=v;return;}
        for child in [[2*i,2*j],[2*i+1,2*j],[2*i,2*j+1],[2*i+1,2*j+1]]{
            self.query(level-1,child,p,r2,best);
            if *best==v{return;}
        }
    }
}

struct Window{
    x0:usize,y0:usize,w:usize,h:usize,
    // Crop excludes all work-only halo pixels.
    left:usize,top:usize,right:usize,bottom:usize,
}
impl Window{
    fn read<T:From<u16>+Clone>(&self,mask:&Selection)->Vec<T>{
        let mut v=Vec::with_capacity(self.w*self.h);
        for y in self.y0..self.y0+self.h{
            let mut x=self.x0;
            while x<self.x0+self.w{
                let row=mask.row(x as u32,y as u32);
                let n=row.len().min(self.x0+self.w-x);
                v.extend(row[..n].iter().copied().map(T::from));
                x+=n;
            }
        }
        v
    }
    fn extreme(&self,src:&Selection,r:usize,grow:bool,corner:Corner,keep:bool,work:Work<'_>)->Result<Vec<u16>> {
        let mut pixels=self.read::<u16>(src);
        if r==0{return Ok(pixels);}
        let dims=[self.w,self.h];
        if corner==Corner::Sharp{
            sharp(&mut pixels,dims,r,grow,keep,work)?;
            return Ok(pixels);
        }
        let pyramid=Pyramid::build(pixels,dims,grow,work)?;
        let mut out=vec![0;self.w*self.h];
        for y in self.top..self.bottom{
            work.check()?;
            for x in self.left..self.right{
                if !keep&&!grow&&(x<r||y<r||x+r>=self.w||y+r>=self.h){continue;}
                let pos=y*self.w+x;
                let mut value=pyramid.levels[0].2[pos];
                pyramid.query(pyramid.levels.len()-1,[0,0],[x,y],r*r,&mut value);
                out[pos]=value;
            }
        }
        Ok(out)
    }
}

fn peak(mask:&Selection,work:Work<'_>)->Result<f64>{
    let mut value=mask.base();
    for (_,page) in mask.iter(){
        if value>=32768{return Ok(65535.);}
        work.check()?;
        value=value.max(page.iter().copied().max().unwrap_or_default());
    }
    Ok(if value>=32768{65535.}else{f64::from(value)})
}

pub fn modify(mask:&Selection, mode:Modify, amount:f32, keep:bool, corner:Corner, work:Work<'_>)->Result<Selection>{
    valid_size(mask.size())?;
    work.check()?;
    if !amount.is_finite()||!(0.0..=512.0).contains(&amount){return Err(INVALID.into());}
    if amount==0.{return Ok(mask.clone());}
    let k=Kernel::new((amount as f64).max(0.1),mode==Modify::Feather);
    let halo=if mode==Modify::Border{k.r.div_ceil(2)}else{k.halo()};
    let peak=if mode==Modify::Smooth{peak(mask,work)?}else{0.};
    let smooth=|v:f64|word(((v-0.5*peak)*(2*k.r+1) as f64+0.5*peak).clamp(0.,peak));
    let base=match mode{Modify::Border=>0,Modify::Smooth=>smooth(mask.base().into()),_=>mask.base()};
    let mut out=Selection::new(mask.size(),base);
    let [width,height]=mask.size().map(|n|n as usize);
    let block=SIDE*4;
    for y in (0..height).step_by(block){
        for x in (0..width).step_by(block){
            work.check()?;
            let x0=x.saturating_sub(halo);
            let y0=y.saturating_sub(halo);
            let x1=(width.min(x+block)+halo).min(width);
            let y1=(height.min(y+block)+halo).min(height);
            let edge=!keep&&mask.base()!=0&&mode!=Modify::Expand&&
                (x<halo||y<halo||x+block+halo>width||y+block+halo>height);
            if !edge && !(y0/SIDE..y1.div_ceil(SIDE)).any(|cy|
                (x0/SIDE..x1.div_ceil(SIDE)).any(|cx|mask.page([cx as u32,cy as u32]).is_some())){continue;}
            let win=Window{x0,y0,w:x1-x0,h:y1-y0,left:x-x0,top:y-y0,right:width.min(x+block)-x0,bottom:height.min(y+block)-y0};
            let [w,h]=[win.w,win.h];
            let local=work.reserve(w*h*8+(w.max(h)+2*halo+16)*32)?;
            local.reserve(out.bytes())?;
            let result=match mode {
                Modify::Feather|Modify::Smooth=>{
                    let mut data=win.read::<f64>(mask);
                    k.apply(&mut data,[w,h],keep,work)?;
                    let mut row=vec![0u16;win.right-win.left];
                    for j in win.top..win.bottom{
                        for (o,&v) in row.iter_mut().zip(&data[j*w+win.left..j*w+win.right]){
                            *o=if mode==Modify::Smooth{smooth(v)}else{word(v)};
                        }
                        put_row(&mut out,x as u32,(j+y0) as u32,&row,local)?;
                    }
                    continue;
                }
                Modify::Border=>{
                    let mut outer=win.extreme(mask,k.r/2,true,corner,keep,work)?;
                    let inner=win.extreme(mask,k.r.div_ceil(2),false,corner,keep,work)?;
                    for (v,u) in outer.iter_mut().zip(inner){*v=v.saturating_sub(u);}
                    outer
                }
                Modify::Expand|Modify::Contract=>win.extreme(mask,k.r,mode==Modify::Expand,corner,keep,work)?,
            };
            for j in win.top..win.bottom{
                put_row(&mut out,x as u32,(j+y0) as u32,&result[j*w+win.left..j*w+win.right],local)?;
            }
        }
    }
    Ok(out)
}
