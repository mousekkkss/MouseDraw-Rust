use super::*;

#[derive(Clone)]
pub struct Patch{pub size:Coord,pub pixels:Tiles}

#[derive(Clone,Copy)]
pub(crate) struct Lattice{
    pub clip:Rect,
    pub origin:[i32;2],
    width:i32,height:i32,
    step:[i32;2],
    flip:[bool;2],skew:[bool;2],tile:bool,
}
fn axis(x:i32,len:i32,reflect:bool)->i32{if reflect{len-1-x}else{x}}
impl Lattice{
    pub fn new(src:&Source,s:&Spec)->Result<Self>{
        s.check()?;
        let tile=s.kind==Kind::Tile;
        if !tile&&s.kind!=Kind::Stitch{return Err(INVALID.into());}
        let frame=intersect(s.rectangle.ok_or(INVALID)?,src.page()).ok_or("矩形需要与画布相交")?;
        let [x,y,r,b]=if tile{frame}else{src.bounds};
        let (width,height)=(r-x,b-y);
        let clip=if tile{src.page()}else{frame};
        let step=if tile{[width,height]}else{s.spacing.map(|n|n as i32)};
        Ok(Self{clip,origin:[x,y],width,height,step,flip:s.mirror,skew:if tile{s.skew}else{[false;2]},tile})
    }
    pub fn cost(self)->u64{
        (self.width as u64).div_ceil(self.step[0]as u64)*(self.height as u64).div_ceil(self.step[1]as u64)
    }
    pub fn period(self)->Coord{
        let [dx,dy]=self.step;
        [(if self.flip[0]||self.skew[1]{2}else{1})*dx as u32,
            (if self.flip[1]||self.skew[0]{2}else{1})*dy as u32]
    }
    /// Compose two reversible half-drop coordinate shifts. This covers
    /// every output pixel even when both stagger switches are enabled.
    pub fn motif(self,x:i32,y:i32)->[i32;2]{
        let [ox,oy]=self.origin;
        let (mut x,mut y)=(x-ox,y-oy);
        if self.skew[0]&&y.div_euclid(self.height)&1!=0{x-=self.width/2;}
        let col=x.div_euclid(self.width);
        if self.skew[1]&&col&1!=0{y-=self.height/2;}
        let row=y.div_euclid(self.height);
        let u=axis(x.rem_euclid(self.width),self.width,self.flip[0]&&col&1!=0);
        let v=axis(y.rem_euclid(self.height),self.height,self.flip[1]&&row&1!=0);
        [u+ox,v+oy]
    }
    /// Loop over contributing origins instead of building one transform
    /// per cell. This also handles a one-pixel repeat on a large canvas.
    pub fn sample(self,x:i32,y:i32,get:impl Fn(i32,i32)->Color)->Color{
        if self.tile{
            let [u,v]=self.motif(x,y);
            return if u==x&&v==y{CLEAR}else{get(u,v)};
        }
        let [ox,oy]=self.origin;
        let (dx,dy)=(x-ox,y-oy);
        let [sx,sy]=self.step;
        let mut value=CLEAR;
        let lo=(dx-self.width).div_euclid(sx)+1;
        let hi=dx.div_euclid(sx);
        for j in (dy-self.height).div_euclid(sy)+1..=dy.div_euclid(sy){
            let v=axis(dy-j*sy,self.height,self.flip[1]&&j&1!=0)+oy;
            for i in lo..=hi{
                if i==0&&j==0{continue;}
                let u=axis(dx-i*sx,self.width,self.flip[0]&&i&1!=0)+ox;
                let pixel=get(u,v);
                if pixel[3]==0{continue;}
                value=if value[3]==0||pixel[3]==FULL{pixel}else{blend(value,pixel,FULL,Blend::Normal)};
            }
        }
        value
    }
}

pub fn period(source:&Source,s:&Spec)->Result<Coord>{Ok(Lattice::new(source,s)?.period())}

/// Export the repeating tile, including flips and stagger. The original
/// document and the application library are both untouched here.
pub fn unit(doc:&Document,source:&Source,s:&Spec,budget:usize,ctx:&Context)->Result<Patch>{
    ctx.checkpoint()?;
    source.validate(doc,s)?;
    if s.kind!=Kind::Tile{return Err("请选择拼贴取样区".into());}
    let grid=Lattice::new(source,s)?;
    let [w,h]=grid.period();
    if w.max(h)>16384||u64::from(w)*u64::from(h)>16_777_216{
        return Err("拼贴单元过大，请将单边限制为 16384 且总面积不超过 16777216 像素".into());
    }
    let mut cap=Budget{remaining:budget,work:MAX_WORK};
    cap.take(w.div_ceil(EDGE)as usize*h.div_ceil(EDGE)as usize*(tiles::BYTES+512)+8*w as usize)?;
    let reader=draw::Reader::new(doc,&mut cap)?;
    let mut pixels=Tiles::default();
    let mut line=vec![CLEAR;w as usize];
    let mut visible=false;
    for y in 0..h{
        ctx.checkpoint()?;
        for (x,p) in line.iter_mut().enumerate(){
            let [u,v]=grid.motif(grid.origin[0]+x as i32,grid.origin[1]+y as i32);
            *p=reader.get(u,v);
            visible|=p[3]!=0;
        }
        pixels.blit([0,y],[w,1],&line,w);
    }
    if !visible{return Err("拼贴取样区为空".into());}
    ctx.checkpoint()?;
    Ok(Patch{size:[w,h],pixels})
}
