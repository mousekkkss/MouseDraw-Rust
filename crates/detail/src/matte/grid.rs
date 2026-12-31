use super::*;
use mousedraw_canvas::Tile;

/// A compact table of native sparse page references. No full-size input
/// copy, even when a mask and a separate reference have different sizes.
struct Grid<'a>{
    tiles:Vec<Option<&'a Tile>>,
    cols:usize,
    size:[u32;2],
    step:[f64;2],
    direct:bool,
}
impl<'a> Grid<'a>{
    fn new(p:&'a Plane,size:[u32;2],remaining:&mut usize)->Result<Self>{
        let [width,height]=input(p)?;
        let cols=width.div_ceil(EDGE)as usize;
        let count=cols*height.div_ceil(EDGE)as usize;
        *remaining=left(*remaining,count*size_of::<Option<&Tile>>())?;
        let mut tiles=buffer(count,None)?;
        for ([x,y],tile) in p.pixels.iter(){tiles[y as usize*cols+x as usize]=Some(tile.as_ref());}
        Ok(Self{tiles,cols,size:[width,height],step:[width as f64/size[0]as f64,height as f64/size[1]as f64],
            direct:[width,height]==size})
    }
    #[inline]
    fn get(&self,x:u32,y:u32)->Rgba{
        let [col,row]=tiles::coord(x,y);
        self.tiles[row as usize*self.cols+col as usize].map_or([0.;4],|data|linear(data.pixel(tiles::offset(x,y))))
    }
    #[inline]
    fn sample(&self,x:u32,y:u32)->Rgba{
        if self.direct{return self.get(x,y);}
        let coord=|i:u32,k:usize|{
            let last=self.size[k]-1;
            let u=((i as f64+0.5)*self.step[k]-0.5).clamp(0.,last as f64);
            let a=u.floor()as u32;
            (a,(a+1).min(last),(u-a as f64)as f32)
        };
        let (a,b,u)=coord(x,0);let (c,d,v)=coord(y,1);
        let mut p=[0.;4];
        for (i,j,weight) in [(a,c,(1.-u)*(1.-v)),(b,c,u*(1.-v)),(a,d,(1.-u)*v),(b,d,u*v)]{
            let q=self.get(i,j);
            let k=weight*q[3];p[3]+=k;
            for ch in 0..3{p[ch]+=k*q[ch];}
        }
        let mass=p[3];
        if mass>0.{for c in &mut p[..3]{*c/=mass;}}
        p[3]=unit(mass);
        p
    }
}

pub(super) struct Inputs<'a>{
    pub ctx:&'a Context,
    pub size:[u32;2],
    pub area:[i32;4],
    pub config:Options,
    pub budget:usize,
    pub reach:u32,
    pub direct:bool,
    reference:Grid<'a>,
    image:Grid<'a>,
    mask:Option<Grid<'a>>,
}
impl<'a> Inputs<'a>{
    pub fn new(
        original:&'a Plane,result:&'a Plane,refs:References<'a>,config:Options,mut budget:usize,ctx:&'a Context,
    )->Result<Self>{
        let size=input(result)?;
        let kind=match config.source{
            Source::Auto if refs.cutout.is_some()=>Source::Cutout,
            Source::Auto if refs.mask.is_some()=>Source::Mask,
            Source::Auto=>Source::Alpha,
            other=>other,
        };
        let mask=match kind{
            Source::Subject=>Some(refs.subject.ok_or("未提供离线主体蒙版，请先识别主体或使用手绘选区")?),
            Source::Mask=>Some(refs.mask.ok_or("请先提供选区或图层蒙版")?),
            _=>None,
        };
        let guide=if kind==Source::Cutout{refs.cutout.ok_or("请先提供已有的抠图")?}else{original};
        let direct=guide.size()==size&&guide.pixels.token().matches(&result.pixels);
        let original=input(guide)?;
        let ratio=(size[0]as f32/original[0]as f32).max(size[1]as f32/original[1]as f32);
        let reach=((2.+1.5*ratio.min(24.))*config.reach).round().clamp(2.,24.)as u32;
        let reference=Grid::new(guide,size,&mut budget)?;
        let image=Grid::new(result,size,&mut budget)?;
        let mask=mask.map(|p|Grid::new(p,size,&mut budget)).transpose()?;
        Ok(Self{ctx,size,area:result.area,config,budget,reach,direct,reference,image,mask})
    }
    pub fn no_change(&self)->bool{self.direct&&self.mask.is_none()&&!self.config.colour_only}
    #[inline]
    pub fn sample(&self,x:u32,y:u32)->(Rgba,Rgba){
        let p=self.image.get(x,y);
        let mut q=if self.direct{p}else{self.reference.sample(x,y)};
        if let Some(mask)=&self.mask{
            let strength=mask.sample(x,y)[3];
            q[3]=if self.direct{strength}else{q[3]*strength};
        }
        (p,q)
    }
}
