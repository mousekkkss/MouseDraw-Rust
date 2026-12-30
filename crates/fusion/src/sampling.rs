//! Rational one-dimensional reconstruction filters. Reduction integrates
//! the exact area of overlap; enlargement uses a centre-aligned linear pair.
//! Two-dimensional products fit u32, and RGBA16 premultiplied sums fit u64.
use super::*;

#[derive(Clone,Copy,Debug)]
pub(crate) struct Kernel {
    pub first:i32,
    pub last:i32,
    a:u32,b:u32,mid:u32,
    pub total:u32,
}
impl Kernel {
    fn single(at:i32)->Self{Self{first:at,last:at,a:1,b:1,mid:1,total:1}}
    pub fn new(origin:i32,n:u32,m:u32,i:u32)->Self{
        if n==m{return Self::single(origin+i as i32);}
        if n>m{
            let left=i*n;
            let right=left+n;
            let first=origin+(left/m)as i32;
            let last=origin+((right-1)/m)as i32;
            return Self{first,last,a:m-left%m,b:1+(right-1)%m,mid:m,total:n};
        }
        let p=((i*2+1)*n).saturating_sub(m);
        let d=m*2;
        let first=origin+(p/d)as i32;
        let t=p%d;
        if t==0||first>=origin+n as i32-1{return Self::single(first);}
        Self{first,last:first+1,a:d-t,b:t,mid:d,total:d}
    }
    #[inline]
    pub fn weight(self,k:i32)->u32{
        if k==self.first{self.a}else if k==self.last{self.b}else{self.mid}
    }
    #[inline]
    pub fn edge(self,e:blend::Edge,k:usize)->u32{
        if self.first==self.last{return e.word(k,self.first);}
        let mut alpha=0u32;
        let mut strength=0u64;
        for x in self.first..=self.last{
            let word=e.word(k,x);
            let t=self.weight(x);
            let contribution=t*(word&65535);
            alpha+=contribution;
            strength+=u64::from(contribution)*u64::from(word>>16);
        }
        let tone=if alpha==0{0}else{((strength+u64::from(alpha/2))/u64::from(alpha))as u32};
        ((alpha+self.total/2)/self.total)|(tone<<16)
    }
}

impl View {
    #[inline]
    pub(crate) fn scaled(self)->bool{
        self.area[2]as u32!=self.size[0]||self.area[3]as u32!=self.size[1]
    }
    #[inline]
    pub(crate) fn axis(self,k:usize,i:u32)->Kernel{
        Kernel::new(self.area[k],self.area[k+2]as u32,self.size[k],i)
    }
}

/// A single weighted sample retains the straight colour including invisible
/// RGB. Multiple taps are associated before summing, to avoid colour fringes.
#[derive(Clone,Copy,Default)]
pub(crate) struct Sum {
    pub alpha:u64,
    rgb:[u64;3],
}
impl Sum {
    #[inline]
    pub fn add(&mut self,c:Color,a:u64){
        self.alpha+=a;
        for (out,v) in self.rgb.iter_mut().zip(c){*out+=a*u64::from(v);}
    }
    #[inline]
    pub fn add_row(&mut self,other:&Self,weight:u32){
        let t=u64::from(weight);
        self.alpha+=other.alpha*t;
        for (out,v) in self.rgb.iter_mut().zip(other.rgb){*out+=t*v;}
    }
    pub fn color(&self,total:u64)->Color{
        if self.alpha==0||total==0{return CLEAR;}
        let a=((self.alpha+total/2)/total).min(65535)as u16;
        let [r,g,b]=self.rgb.map(|u|((u+self.alpha/2)/self.alpha)as u16);
        [r,g,b,a]
    }
}

impl Plane {
    pub(crate) fn read_row(&self,view:View,y:u32,ctx:&Context,
        mut put:impl FnMut(usize,Color))->Result<()>{
        let ky=view.axis(1,y);
        if !view.scaled(){
            self.each(view.area[0],ky.first,view.size[0],put);
        }else{
            let mut work=0;
            for x in 0..view.size[0]{
                put(x as usize,self.gather(view.axis(0,x),ky,ctx,&mut work)?);
            }
        }
        Ok(())
    }
    /// Most rows cross many tile boundaries. Extract contiguous spans once
    /// when gathering a window instead of looking up every covered pixel.
    fn gather(&self,kx:Kernel,ky:Kernel,ctx:&Context,work:&mut u32)->Result<Color>{
        if kx.total==1 && ky.total==1{return Ok(self.sample(kx.first,ky.first));}
        let [x0,y0,w,h]=self.area;
        let end=(kx.last+1).min(x0+w);
        let mut sum=Sum::default();
        for y in ky.first.max(y0)..=(ky.last.min(y0+h-1)){
            if ky.last-ky.first>=8{
                account(work,kx,ctx)?;
            }
            let wy=ky.weight(y);
            let mut x=kx.first.max(x0);
            while x<end{
                let slice=self.pixels.row((x-x0)as u32,(y-y0)as u32,w as u32);
                for &p in slice.iter().take((end-x)as usize){
                    let weight=u64::from(kx.weight(x)*wy);
                    sum.add(p,weight*u64::from(p[3]));
                    x+=1;
                }
            }
        }
        Ok(sum.color(u64::from(kx.total*ky.total)))
    }
    pub(crate) fn each(&self,x:i32,y:i32,width:u32,mut put:impl FnMut(usize,Color)){
        let dx=x-self.area[0];
        let dy=y-self.area[1];
        if dy<0||dy>=self.area[3]||dx>=self.area[2]||dx+width as i32<=0{
            for i in 0..width{put(i as usize,CLEAR);}
            return;
        }
        let mut p=(-dx).max(0)as u32;
        let end=width.min((self.area[2]-dx)as u32);
        for i in 0..p{put(i as usize,CLEAR);}
        while p<end{
            let src=self.pixels.row((dx+p as i32)as u32,dy as u32,self.area[2]as u32);
            for &c in src.iter().take((end-p)as usize){
                put(p as usize,c);
                p+=1;
            }
        }
        for i in end..width{put(i as usize,CLEAR);}
    }
}

/// A tiny preview may cover millions of source pixels per output row.
/// Yield per block of work, never per tap or per destination pixel.
#[inline]
pub(crate) fn account(work:&mut u32,kx:Kernel,ctx:&Context)->Result<()>{
    *work+=(kx.last-kx.first+1)as u32;
    if *work>=131072{*work=0;ctx.checkpoint()?;}
    Ok(())
}
